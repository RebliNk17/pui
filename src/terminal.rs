//! A real PTY shell, with bounded VT screen/scrollback and blocking worker I/O.
//! Output is local UI state only: it is never added to the Pi conversation.
use eframe::egui;
use portable_pty::{CommandBuilder, PtySize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
};

pub const SCROLLBACK: usize = 2_000;
const MAX_INPUT: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub line_from_top: usize,
    pub col_start: usize,
    pub col_end: usize,
}

pub type Osc133Done = Arc<Mutex<Option<(u64, Option<i32>)>>>;

pub struct State {
    pub parser: vt100::Parser<Replies>,
    pub exited: Option<String>,
    pub error: Option<String>,
    pub output_seq: u64,
    pub osc133_done: Osc133Done,
    pub live_cwd: Arc<Mutex<Option<PathBuf>>>,
}
impl State {
    fn new(size: PtySize, input: SyncSender<Input>) -> Self {
        let osc133_done = Arc::new(Mutex::new(None));
        let live_cwd = Arc::new(Mutex::new(None));
        Self {
            parser: vt100::Parser::new_with_callbacks(
                size.rows.max(1).try_into().unwrap(),
                size.cols.max(1).try_into().unwrap(),
                SCROLLBACK,
                Replies {
                    input,
                    osc133_done: osc133_done.clone(),
                    live_cwd: live_cwd.clone(),
                },
            ),
            exited: None,
            error: None,
            output_seq: 0,
            osc133_done,
            live_cwd,
        }
    }
}

enum Input {
    Write(Vec<u8>),
    Resize(PtySize),
    Shutdown,
}

pub struct Replies {
    input: SyncSender<Input>,
    osc133_done: Osc133Done,
    live_cwd: Arc<Mutex<Option<PathBuf>>>,
}
impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        if i1.is_some() || i2.is_some() {
            return;
        }
        let param = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        let reply = match (c, param) {
            ('n', 5) => b"\x1b[0n".to_vec(),
            ('n', 6) => {
                let (row, col) = screen.cursor_position();
                format!("\x1b[{};{}R", row + 1, col + 1).into_bytes()
            }
            ('c', 0) => b"\x1b[?1;2c".to_vec(),
            _ => return,
        };
        let _ = self.input.try_send(Input::Write(reply));
    }

    fn unhandled_osc(&mut self, _screen: &mut vt100::Screen, params: &[&[u8]]) {
        if params.first() == Some(&b"133".as_slice()) && params.get(1) == Some(&b"D".as_slice()) {
            let code = params
                .get(2)
                .and_then(|raw| std::str::from_utf8(raw).ok())
                .and_then(|text| text.trim().parse::<i32>().ok());
            if let Ok(mut done) = self.osc133_done.lock() {
                let seq = done.map_or(1, |(seq, _)| seq.saturating_add(1));
                *done = Some((seq, code));
            }
            return;
        }
        if params.first() == Some(&b"7".as_slice())
            && let Some(raw) = params
                .get(1)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
            && let Ok(parsed) = url::Url::parse(raw.trim())
            && parsed.scheme() == "file"
            && let Ok(path) = parsed.to_file_path()
            && path.is_absolute()
            && let Ok(mut cwd) = self.live_cwd.lock()
        {
            *cwd = Some(path);
        }
    }
}

pub struct Session {
    pub state: Arc<Mutex<State>>,
    input: SyncSender<Input>,
    killer: Option<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
    finished: Arc<AtomicBool>,
    size: PtySize,
}
impl Session {
    /// Call on a worker: opening a PTY and spawning a shell can block.
    pub fn start(ctx: &egui::Context, root: &Path, size: PtySize) -> Result<Self, String> {
        if !root.is_dir() {
            return Err("The project folder is no longer available.".into());
        }
        let mut command = CommandBuilder::new_default_prog();
        #[cfg(unix)]
        {
            command = CommandBuilder::new(command.get_shell());
            command.arg("-l");
        }
        command.cwd(root);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "Pui");
        // The PTY's actual size, not inherited dimensions, is authoritative.
        command.env_remove("LINES");
        command.env_remove("COLUMNS");
        for (k, v) in crate::git_env::env_for_path_blocking(root) {
            if k != "PUI_GIT_SSH_KEY_PATH" {
                command.env(k, v);
            }
        }
        Self::spawn(ctx, command, size)
    }

    #[cfg(test)]
    pub(crate) fn fixture(ctx: &egui::Context, root: &Path) -> Result<Self, String> {
        let mut command = CommandBuilder::new("/bin/sh");
        command.arg("-s");
        command.cwd(root);
        Self::spawn(ctx, command, PtySize::default())
    }

    fn spawn(ctx: &egui::Context, command: CommandBuilder, size: PtySize) -> Result<Self, String> {
        let pair = portable_pty::native_pty_system()
            .openpty(size)
            .map_err(|e| format!("Cannot open terminal: {e}"))?;
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let (input, rx) = mpsc::sync_channel(64);
        let state = Arc::new(Mutex::new(State::new(size, input.clone())));
        let finished = Arc::new(AtomicBool::new(false));

        let output = state.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let mut buffer = [0; 16 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut guard = output.lock().unwrap();
                        guard.parser.process(&buffer[..n]);
                        guard.output_seq = guard.output_seq.wrapping_add(1);
                        drop(guard);
                        repaint.request_repaint();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    // Unix PTYs can report EIO instead of EOF after shell exit.
                    Err(_) => break,
                }
            }
        });

        let output = state.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            while let Ok(input) = rx.recv() {
                let result = match input {
                    Input::Write(bytes) => writer.write_all(&bytes).and_then(|()| writer.flush()),
                    Input::Resize(size) => {
                        let result = pair.master.resize(size).map_err(std::io::Error::other);
                        if result.is_ok() {
                            output.lock().unwrap().parser.set_size(
                                size.rows.max(1).try_into().unwrap(),
                                size.cols.max(1).try_into().unwrap(),
                            );
                            repaint.request_repaint();
                        }
                        result
                    }
                    Input::Shutdown => break,
                };
                if let Err(e) = result {
                    output.lock().unwrap().error = Some(format!("Terminal I/O failed: {e}"));
                    repaint.request_repaint();
                    break;
                }
            }
        });

        let output = state.clone();
        let repaint = ctx.clone();
        let done = finished.clone();
        std::thread::spawn(move || {
            let status = child.wait();
            done.store(true, Ordering::Release);
            output.lock().unwrap().exited = Some(match status {
                Ok(status) => format!("Shell exited · {status}"),
                Err(e) => format!("Could not wait for shell: {e}"),
            });
            repaint.request_repaint();
        });
        Ok(Self {
            state,
            input,
            killer: Some(killer),
            finished,
            size,
        })
    }

    pub fn send(&self, bytes: Vec<u8>) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        if bytes.len() > MAX_INPUT {
            return Err("Paste is too large (maximum 1 MiB).".into());
        }
        if self.finished.load(Ordering::Acquire) {
            return Err("The shell has exited. Start a new terminal to continue.".into());
        }
        self.input
            .try_send(Input::Write(bytes))
            .map_err(|_| "Terminal input is busy or disconnected. Try again.".into())
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let size = PtySize {
            rows: rows.clamp(1, 200),
            cols: cols.clamp(1, 400),
            ..Default::default()
        };
        if size != self.size && self.input.try_send(Input::Resize(size)).is_ok() {
            self.size = size;
        }
    }

    pub fn running(&self) -> bool {
        !self.finished.load(Ordering::Acquire)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // Shutdown and reap off the UI thread. The waiter owns/reaps the child.
        let killer = self.killer.take();
        let finished = self.finished.clone();
        let input = self.input.clone();
        std::thread::spawn(move || {
            if !finished.load(Ordering::Acquire)
                && let Some(mut killer) = killer
            {
                let _ = killer.kill();
            }
            let _ = input.send(Input::Shutdown);
        });
    }
}

#[cfg(test)]
mod tests;

pub fn total_line_count(screen: &vt100::Screen) -> usize {
    screen.scrollback_len() + usize::from(screen.cursor_position().0)
}

pub fn clear_display<CB: vt100::Callbacks>(parser: &mut vt100::Parser<CB>) {
    parser.process(b"\x1b[2J\x1b[H");
    parser.screen_mut().clear_scrollback();
}

/// Read lines in `[start_line .. end_line)` across scrollback + live screen,
/// restoring the caller's scrollback position afterward.
fn collect_line_range<CB: vt100::Callbacks>(
    parser: &mut vt100::Parser<CB>,
    start_line: usize,
    end_line: usize,
) -> Vec<String> {
    let screen = parser.screen_mut();
    let saved = screen.scrollback();
    let sb_len = screen.scrollback_len();
    let (rows_nz, cols_nz) = screen.size();
    let rows = usize::from(rows_nz.get());
    let cols = cols_nz.get();
    let total = sb_len + rows;
    let first = start_line.min(total);
    let end = end_line.min(total);
    let mut lines = Vec::with_capacity(end.saturating_sub(first));
    let mut cur = first;
    while cur < end {
        if cur < sb_len {
            let offset = sb_len - cur;
            screen.set_scrollback(offset);
            let take = rows.min(end - cur);
            lines.extend(screen.rows(0, cols).take(take));
            cur += take;
        } else {
            screen.set_scrollback(0);
            let skip = cur - sb_len;
            let take = end - cur;
            lines.extend(screen.rows(0, cols).skip(skip).take(take));
            cur += take;
        }
    }
    screen.set_scrollback(saved);
    lines
}

fn trim_trailing_empty(lines: &mut Vec<String>) {
    while lines.last().is_some_and(|line| line.trim_end().is_empty()) {
        lines.pop();
    }
}

fn bound_tail_bytes(lines: Vec<String>, max_bytes: usize) -> (Vec<String>, bool) {
    if max_bytes == 0 {
        return (Vec::new(), !lines.is_empty());
    }
    let mut total = 0usize;
    let mut kept_rev = Vec::new();
    let mut truncated = false;
    for line in lines.into_iter().rev() {
        let extra = line.len() + usize::from(!kept_rev.is_empty());
        if total + extra <= max_bytes {
            total += extra;
            kept_rev.push(line);
        } else {
            truncated = true;
            if kept_rev.is_empty() {
                let mut end = max_bytes.min(line.len());
                while end > 0 && !line.is_char_boundary(end) {
                    end -= 1;
                }
                kept_rev.push(line[..end].to_owned());
            }
            break;
        }
    }
    kept_rev.reverse();
    (kept_rev, truncated)
}

/// Extract up to `max_lines` most recent lines across scrollback + live screen,
/// bounded to at most `max_bytes` UTF-8 bytes (preserving the most recent tail).
pub fn extract_recent_lines<CB: vt100::Callbacks>(
    parser: &mut vt100::Parser<CB>,
    max_lines: usize,
    max_bytes: usize,
) -> (Vec<String>, bool) {
    let max_lines = max_lines.max(1);
    let (sb_len, rows, cursor_row) = {
        let screen = parser.screen();
        let (rows_nz, _) = screen.size();
        (
            screen.scrollback_len(),
            usize::from(rows_nz.get()),
            usize::from(screen.cursor_position().0),
        )
    };
    let end = sb_len + rows;
    let start = end.saturating_sub(max_lines.saturating_add(rows));
    let mut lines = collect_line_range(parser, start, end);
    // Keep at least through cursor row, trimming empty bottom padding below it.
    let min_keep = (sb_len + cursor_row + 1).saturating_sub(start);
    while lines.len() > min_keep && lines.last().is_some_and(|l| l.trim_end().is_empty()) {
        lines.pop();
    }
    let mut truncated = start > 0;
    if lines.len() > max_lines {
        let drop_count = lines.len() - max_lines;
        lines.drain(..drop_count);
        truncated = true;
    }
    let (bounded, byte_truncated) = bound_tail_bytes(lines, max_bytes);
    (bounded, truncated || byte_truncated)
}

/// Extract visible lines from an immutable screen snapshot (e.g. demo parser).
pub fn extract_visible_lines(
    screen: &vt100::Screen,
    max_lines: usize,
    max_bytes: usize,
) -> (Vec<String>, bool) {
    let max_lines = max_lines.max(1);
    let (_, cols_nz) = screen.size();
    let cols = cols_nz.get();
    let mut lines: Vec<String> = screen.rows(0, cols).collect();
    trim_trailing_empty(&mut lines);
    let mut truncated = false;
    if lines.len() > max_lines {
        let drop_count = lines.len() - max_lines;
        lines.drain(..drop_count);
        truncated = true;
    }
    let (bounded, byte_truncated) = bound_tail_bytes(lines, max_bytes);
    (bounded, truncated || byte_truncated)
}

/// Extract lines produced since `start_line`, bounded to `max_lines` and `max_bytes`.
pub fn lines_since<CB: vt100::Callbacks>(
    parser: &mut vt100::Parser<CB>,
    start_line: usize,
    max_lines: usize,
    max_bytes: usize,
) -> Vec<String> {
    let (sb_len, rows) = {
        let screen = parser.screen();
        (screen.scrollback_len(), usize::from(screen.size().0.get()))
    };
    let end = sb_len + rows;
    let first = start_line.min(end);
    let mut lines = collect_line_range(parser, first, end);
    trim_trailing_empty(&mut lines);
    if lines.len() > max_lines {
        let drop_count = lines.len() - max_lines;
        lines.drain(..drop_count);
    }
    bound_tail_bytes(lines, max_bytes).0
}

fn find_matches_in_line(line: &str, needle_lower: &[char]) -> Vec<(usize, usize)> {
    if needle_lower.is_empty() {
        return Vec::new();
    }
    let hay: Vec<char> = line
        .chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect();
    let nlen = needle_lower.len();
    if hay.len() < nlen {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + nlen <= hay.len() {
        if hay[i..i + nlen] == *needle_lower {
            out.push((i, i + nlen));
            i += nlen;
        } else {
            i += 1;
        }
    }
    out
}

/// Case-insensitive search across scrollback + live screen, restoring scrollback afterward.
pub fn search_matches<CB: vt100::Callbacks>(
    parser: &mut vt100::Parser<CB>,
    query: &str,
    max_matches: usize,
) -> Vec<SearchMatch> {
    if query.is_empty() || max_matches == 0 {
        return Vec::new();
    }
    let needle: Vec<char> = query
        .chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect();
    let (sb_len, rows) = {
        let screen = parser.screen();
        (screen.scrollback_len(), usize::from(screen.size().0.get()))
    };
    let lines = collect_line_range(parser, 0, sb_len + rows);
    let mut matches = Vec::new();
    for (line_idx, line) in lines.iter().enumerate() {
        for (col_start, col_end) in find_matches_in_line(line, &needle) {
            matches.push(SearchMatch {
                line_from_top: line_idx,
                col_start,
                col_end,
            });
            if matches.len() >= max_matches {
                return matches;
            }
        }
    }
    matches
}

/// Scrollback offset that brings `line_from_top` near the vertical center of the viewport.
pub fn scrollback_for_line(screen: &vt100::Screen, line_from_top: usize) -> usize {
    let sb_len = screen.scrollback_len();
    let rows = usize::from(screen.size().0.get());
    let desired_top = line_from_top.saturating_sub(rows / 2);
    sb_len.saturating_sub(desired_top).min(sb_len)
}
