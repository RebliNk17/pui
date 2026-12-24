//! Warp-inspired command block tracking and hover-only action cards.
//! Passively observes submitted commands and VT snapshots without interfering
//! with interactive PTY applications (vim, htop, REPLs).
use super::*;
use std::time::{Duration, Instant};

const MAX_BLOCKS: usize = 40;
const MAX_BLOCK_LINES: usize = 120;
const MAX_BLOCK_BYTES: usize = 16 * 1024;
const PREVIEW_LINES: usize = 6;
const MAX_CMD_DISPLAY: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BlockSource {
    User,
    Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BlockStatus {
    Running,
    Completed { exit_code: Option<i32> },
}

#[derive(Clone, Debug)]
pub(super) struct CommandBlock {
    pub id: u64,
    pub command: String,
    pub started_at: String,
    pub started_instant: Instant,
    pub duration: Option<Duration>,
    pub output: Vec<String>,
    pub status: BlockStatus,
    pub source: BlockSource,
    pub start_line: usize,
    pub last_output_seq: u64,
    pub last_osc_seq: u64,
    pub last_output_change: Instant,
    pub expanded: bool,
    pub copied_until: Option<f64>,
}

pub(super) enum BlockAction {
    Copy(String),
    SendToChat { label: String, text: String },
    Rerun(String),
}

fn next_block_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Strip common shell prompt prefixes from a cursor row to recover commands
/// recalled via shell history (ArrowUp / Ctrl+R).
pub(super) fn extract_command_from_prompt_line(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    for marker in ["$ ", "% ", "# ", "❯ ", "➜ ", "> "] {
        if let Some(pos) = trimmed.rfind(marker) {
            let after = trimmed[pos + marker.len()..].trim();
            if !after.is_empty() {
                return after.to_owned();
            }
        }
    }
    trimmed.to_owned()
}

/// Heuristic fallback when a shell does not emit OSC 133;D markers.
pub(super) fn looks_like_prompt(line: &str) -> bool {
    let trimmed = line.trim_end();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.ends_with('$')
        || trimmed.ends_with('%')
        || trimmed.ends_with('#')
        || trimmed.ends_with('❯')
        || trimmed.ends_with('➜')
}

/// Track printable keystrokes while the shell is on the normal screen (not alt-screen TUIs).
pub(super) fn observe_user_input(
    buf: &mut String,
    screen: &vt100::Screen,
    bytes: &[u8],
) -> Option<String> {
    if screen.alternate_screen() {
        buf.clear();
        return None;
    }
    let mut submitted = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' | b'\n' => {
                let candidate = if !buf.trim().is_empty() {
                    buf.trim().to_owned()
                } else {
                    let (row, _) = screen.cursor_position();
                    let cols = screen.size().1.get();
                    let cursor_line = screen.contents_between(row, 0, row, cols);
                    extract_command_from_prompt_line(&cursor_line)
                };
                if !candidate.is_empty() {
                    submitted = Some(candidate);
                }
                buf.clear();
                i += 1;
            }
            // Ctrl+C, Ctrl+D, Ctrl+U, Ctrl+W, Tab
            3 | 4 | 21 | 23 | b'\t' => {
                buf.clear();
                i += 1;
            }
            // Backspace / DEL
            8 | 127 => {
                buf.pop();
                i += 1;
            }
            // Escape sequence (arrows, bracketed paste, etc.)
            0x1b => {
                if bytes[i..].starts_with(b"\x1b[200~") {
                    i += 6;
                    if let Some(end_rel) = bytes[i..].windows(6).position(|w| w == b"\x1b[201~") {
                        if let Ok(pasted) = std::str::from_utf8(&bytes[i..i + end_rel]) {
                            if let Some(first_line) = pasted.lines().next() {
                                push_capped(buf, first_line);
                            }
                            if pasted.contains('\n') || pasted.contains('\r') {
                                let cmd = buf.trim().to_owned();
                                if !cmd.is_empty() {
                                    submitted = Some(cmd);
                                }
                                buf.clear();
                            }
                        }
                        i += end_rel + 6;
                        continue;
                    }
                }
                // Any arrow / escape navigation invalidates our local mirror.
                buf.clear();
                break;
            }
            b if b >= 0x20 => {
                let start = i;
                while i < bytes.len() && bytes[i] >= 0x20 && bytes[i] != 127 {
                    i += 1;
                }
                if let Ok(text) = std::str::from_utf8(&bytes[start..i]) {
                    push_capped(buf, text);
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    submitted
}

fn push_capped(buf: &mut String, text: &str) {
    const MAX_BUF: usize = 1024;
    for ch in text.chars() {
        if buf.len() + ch.len_utf8() > MAX_BUF {
            break;
        }
        buf.push(ch);
    }
}

pub(super) fn record_block(tab: &mut Tab, command: &str, source: BlockSource) {
    let command = command.trim();
    if command.is_empty() {
        return;
    }
    let now = Instant::now();
    // Finalize any still-running prior block before opening a new one.
    if let Some(prev) = tab.blocks.last_mut()
        && matches!(prev.status, BlockStatus::Running)
    {
        prev.status = BlockStatus::Completed { exit_code: None };
        prev.duration = Some(now.saturating_duration_since(prev.started_instant));
    }
    let (start_line, last_output_seq, last_osc_seq) = if let Some(session) = &tab.session {
        let state = session.state.lock().unwrap();
        let line = crate::terminal::total_line_count(state.parser.screen());
        let osc_seq = state
            .osc133_done
            .lock()
            .ok()
            .and_then(|guard| guard.map(|(seq, _)| seq))
            .unwrap_or(0);
        (line, state.output_seq, osc_seq)
    } else if let Some(parser) = &tab.demo {
        (
            crate::terminal::total_line_count(parser.screen()),
            tab.demo_seq,
            0,
        )
    } else {
        (0, 0, 0)
    };
    let block = CommandBlock {
        id: next_block_id(),
        command: command.to_owned(),
        started_at: chrono::Local::now().format("%H:%M:%S").to_string(),
        started_instant: now,
        duration: None,
        output: Vec::new(),
        status: BlockStatus::Running,
        source,
        start_line,
        last_output_seq,
        last_osc_seq,
        last_output_change: now,
        expanded: false,
        copied_until: None,
    };
    tab.blocks.push(block);
    if tab.blocks.len() > MAX_BLOCKS {
        let excess = tab.blocks.len() - MAX_BLOCKS;
        tab.blocks.drain(..excess);
    }
}

fn clean_captured_output(
    mut lines: Vec<String>,
    command: &str,
    strip_trailing_prompt: bool,
) -> Vec<String> {
    if let Some(first) = lines.first() {
        let first_cmd = extract_command_from_prompt_line(first);
        if first_cmd == command || first.trim() == command {
            lines.remove(0);
        }
    }
    if strip_trailing_prompt {
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        if lines.last().is_some_and(|line| looks_like_prompt(line)) {
            lines.pop();
        }
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines
}

pub(super) fn sync_running_block(tab: &mut Tab) {
    let Some(block) = tab.blocks.last_mut() else {
        return;
    };
    if !matches!(block.status, BlockStatus::Running) {
        return;
    }
    if let Some(session) = &tab.session {
        let mut state = session.state.lock().unwrap();
        let osc = state.osc133_done.lock().ok().and_then(|guard| *guard);
        let osc_finished = osc.filter(|(seq, _)| *seq > block.last_osc_seq);
        let exited = state.exited.is_some();
        let seq_changed = state.output_seq != block.last_output_seq;
        let alt = state.parser.screen().alternate_screen();

        if seq_changed || osc_finished.is_some() || exited {
            let raw = crate::terminal::lines_since(
                &mut state.parser,
                block.start_line,
                MAX_BLOCK_LINES,
                MAX_BLOCK_BYTES,
            );
            block.output =
                clean_captured_output(raw, &block.command, osc_finished.is_some() || exited);
            block.last_output_seq = state.output_seq;
            if seq_changed {
                block.last_output_change = Instant::now();
            }
        }
        if let Some((seq, exit_code)) = osc_finished {
            block.last_osc_seq = seq;
            block.status = BlockStatus::Completed { exit_code };
            block.duration = Some(block.started_instant.elapsed());
        } else if exited {
            block.status = BlockStatus::Completed { exit_code: None };
            block.duration = Some(block.started_instant.elapsed());
        } else if !alt
            && block.last_output_change.elapsed() > Duration::from_millis(450)
            && block.started_instant.elapsed() > Duration::from_millis(300)
        {
            let screen = state.parser.screen();
            let (row, _) = screen.cursor_position();
            let cols = screen.size().1.get();
            let cursor_line = screen.contents_between(row, 0, row, cols);
            if looks_like_prompt(&cursor_line) {
                let raw = crate::terminal::lines_since(
                    &mut state.parser,
                    block.start_line,
                    MAX_BLOCK_LINES,
                    MAX_BLOCK_BYTES,
                );
                block.output = clean_captured_output(raw, &block.command, true);
                block.status = BlockStatus::Completed { exit_code: None };
                block.duration = Some(block.started_instant.elapsed());
            }
        }
    } else if let Some(parser) = &mut tab.demo {
        let raw = crate::terminal::lines_since(
            parser,
            block.start_line,
            MAX_BLOCK_LINES,
            MAX_BLOCK_BYTES,
        );
        block.output = clean_captured_output(raw, &block.command, true);
        block.status = BlockStatus::Completed { exit_code: None };
        block.duration = Some(block.started_instant.elapsed());
    }
}

fn format_duration(duration: Duration) -> String {
    let ms = duration.as_millis();
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", duration.as_secs_f32())
    } else {
        let secs = duration.as_secs();
        format!("{}m{}s", secs / 60, secs % 60)
    }
}

fn truncate_command(cmd: &str) -> String {
    let single = cmd.lines().next().unwrap_or(cmd).trim();
    if single.chars().count() <= MAX_CMD_DISPLAY {
        single.to_owned()
    } else {
        let mut out: String = single.chars().take(MAX_CMD_DISPLAY - 1).collect();
        out.push('…');
        out
    }
}

fn block_icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tip: &str,
    active: bool,
    enabled: bool,
    controls: &mut Vec<egui::Id>,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let response = ui
        .add_enabled(enabled, |ui: &mut egui::Ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
            let hot = ui.is_enabled() && (response.hovered() || response.has_focus());
            if hot {
                ui.painter().rect_filled(rect, 5, colors.hover);
            }
            let color = if active {
                colors.green
            } else if hot {
                colors.text
            } else if ui.is_enabled() {
                colors.muted
            } else {
                colors.dim.gamma_multiply(0.5)
            };
            icons::draw(
                ui,
                egui::Rect::from_center_size(rect.center(), Vec2::splat(13.0)),
                icon,
                color,
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip)
            });
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        })
        .on_hover_text(tip);
    controls.push(response.id);
    response
}

pub(super) fn show_blocks_panel(
    ui: &mut egui::Ui,
    tab: &mut Tab,
    root: &Path,
    can_rerun: bool,
    narrow_overlay: bool,
    controls: &mut Vec<egui::Id>,
) -> (Option<BlockAction>, bool) {
    let colors = theme::palette(ui.ctx());
    let mut action = None;
    let mut close_overlay = false;
    let now_secs = ui.input(|i| i.time);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        icons::inline(ui, Icon::Command, colors.muted);
        ui.label(
            RichText::new("Command blocks")
                .size(11.5)
                .strong()
                .color(colors.text),
        );
        if !tab.blocks.is_empty() {
            theme::badge(ui, &tab.blocks.len().to_string(), colors.muted);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if narrow_overlay {
                let back = block_icon_button(
                    ui,
                    Icon::Close,
                    "Back to live terminal",
                    false,
                    true,
                    controls,
                );
                if back.clicked() {
                    close_overlay = true;
                }
            }
            if !tab.blocks.is_empty() {
                let clear = block_icon_button(
                    ui,
                    Icon::Trash,
                    "Clear captured command blocks",
                    false,
                    true,
                    controls,
                );
                if clear.clicked() {
                    tab.blocks.clear();
                }
            }
        });
    });
    ui.add_space(4.0);
    let divider_y = ui.cursor().top();
    ui.painter().hline(
        ui.max_rect().x_range(),
        divider_y,
        Stroke::new(1.0, colors.border.gamma_multiply(0.55)),
    );
    ui.add_space(6.0);

    if tab.blocks.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(18.0);
            ui.label(
                RichText::new("No command blocks yet")
                    .size(12.0)
                    .color(colors.muted),
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Submitted commands appear here with hover actions to copy, quote to chat, or re-run.",
                    )
                    .size(11.0)
                    .color(colors.dim),
                )
                .wrap(),
            );
        });
        return (None, close_overlay);
    }

    let tab_label = tab.label;
    let tab_id = tab.tab_id.clone();

    egui::ScrollArea::vertical()
        .id_salt(("terminal-blocks-list", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for block in tab.blocks.iter_mut().rev() {
                let rect_key = ui.id().with(("term-block-card-rect", block.id));
                let card_hovered = ui
                    .ctx()
                    .data(|data| data.get_temp::<egui::Rect>(rect_key))
                    .is_some_and(|rect| ui.rect_contains_pointer(rect));

                let frame_resp = egui::Frame::new()
                    .fill(colors.surface)
                    .stroke(Stroke::new(
                        1.0,
                        if card_hovered {
                            colors.border
                        } else {
                            colors.border.gamma_multiply(0.65)
                        },
                    ))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        // Header row: command left, status badge + hover-only icons right.
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let icon_color = match block.source {
                                BlockSource::Agent => colors.accent,
                                BlockSource::User => colors.muted,
                            };
                            let (icon_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                            icons::draw(ui, icon_rect, Icon::Command, icon_color);

                            // Reserve exact right slot width so hover never causes horizontal jitter.
                            let right_reserve = if card_hovered { 118.0 } else { 96.0 };
                            let cmd_width = (ui.available_width() - right_reserve).max(40.0);
                            let cmd_display = truncate_command(&block.command);
                            ui.allocate_ui_with_layout(
                                Vec2::new(cmd_width, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&cmd_display)
                                                .font(FontId::monospace(11.5))
                                                .color(colors.text),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&block.command);
                                },
                            );

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                if card_hovered {
                                    let rerun = block_icon_button(
                                        ui,
                                        Icon::Play,
                                        "Re-run command in this shell",
                                        false,
                                        can_rerun,
                                        controls,
                                    );
                                    if rerun.clicked() {
                                        action = Some(BlockAction::Rerun(block.command.clone()));
                                    }

                                    let quote = block_icon_button(
                                        ui,
                                        Icon::Quote,
                                        "Send command block to chat",
                                        false,
                                        true,
                                        controls,
                                    );
                                    if quote.clicked() {
                                        let label = format!(
                                            "Terminal block · {} · tab {} · shell {} · project {}",
                                            truncate_command(&block.command),
                                            tab_id,
                                            tab_label,
                                            root.display()
                                        );
                                        let body = if block.output.is_empty() {
                                            format!("$ {}", block.command)
                                        } else {
                                            format!(
                                                "$ {}\n{}",
                                                block.command,
                                                block.output.join("\n")
                                            )
                                        };
                                        action =
                                            Some(BlockAction::SendToChat { label, text: body });
                                    }

                                    let copied =
                                        block.copied_until.is_some_and(|until| now_secs < until);
                                    let copy = block_icon_button(
                                        ui,
                                        if copied { Icon::Check } else { Icon::Copy },
                                        if copied {
                                            "Copied to clipboard"
                                        } else {
                                            "Copy command output"
                                        },
                                        copied,
                                        true,
                                        controls,
                                    );
                                    if copy.clicked() {
                                        block.copied_until = Some(now_secs + 1.5);
                                        let payload = if block.output.is_empty() {
                                            block.command.clone()
                                        } else {
                                            block.output.join("\n")
                                        };
                                        action = Some(BlockAction::Copy(payload));
                                    }
                                } else {
                                    match block.status {
                                        BlockStatus::Running => {
                                            theme::badge(ui, "Running", colors.accent);
                                        }
                                        BlockStatus::Completed { exit_code: Some(0) } => {
                                            theme::badge(ui, "0", colors.green);
                                        }
                                        BlockStatus::Completed {
                                            exit_code: Some(code),
                                        } => {
                                            theme::badge(ui, &format!("Exit {code}"), colors.red);
                                        }
                                        BlockStatus::Completed { exit_code: None } => {
                                            let meta = block
                                                .duration
                                                .map(format_duration)
                                                .unwrap_or_else(|| block.started_at.clone());
                                            ui.label(
                                                RichText::new(meta).size(10.0).color(colors.dim),
                                            );
                                            theme::badge(ui, "Done", colors.muted);
                                        }
                                    }
                                    if block.source == BlockSource::Agent {
                                        theme::badge(ui, "Agent", colors.accent);
                                    }
                                }
                            });
                        });

                        if !block.output.is_empty() {
                            ui.add_space(4.0);
                            let total = block.output.len();
                            let shown = if block.expanded {
                                total
                            } else {
                                total.min(PREVIEW_LINES)
                            };
                            let preview = block.output[..shown].join("\n");
                            let out_frame = egui::Frame::new()
                                .fill(colors.code_bg)
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(7, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(preview)
                                                .font(FontId::monospace(10.5))
                                                .color(colors.code_text),
                                        )
                                        .wrap(),
                                    );
                                    if total > PREVIEW_LINES {
                                        ui.add_space(2.0);
                                        let hint = if block.expanded {
                                            "Click to collapse".to_owned()
                                        } else {
                                            format!(
                                                "{} more lines · click to expand",
                                                total - PREVIEW_LINES
                                            )
                                        };
                                        ui.label(RichText::new(hint).size(10.0).color(colors.dim));
                                    }
                                });
                            if total > PREVIEW_LINES
                                && ui
                                    .interact(
                                        out_frame.response.rect,
                                        ui.id().with(("term-block-toggle", block.id)),
                                        Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                            {
                                block.expanded = !block.expanded;
                            }
                        }
                    });
                ui.ctx()
                    .data_mut(|data| data.insert_temp(rect_key, frame_resp.response.rect));
            }
        });

    (action, close_overlay)
}

pub(super) fn block_to_json(block: &CommandBlock) -> serde_json::Value {
    let (status, exit_code) = match block.status {
        BlockStatus::Running => ("running", None),
        BlockStatus::Completed { exit_code } => ("completed", exit_code),
    };
    let preview: Vec<&str> = block.output.iter().take(20).map(String::as_str).collect();
    json!({
        "id": block.id,
        "command": block.command,
        "started_at": block.started_at,
        "source": match block.source {
            BlockSource::User => "user",
            BlockSource::Agent => "agent",
        },
        "status": status,
        "exit_code": exit_code,
        "output_lines": block.output.len(),
        "output_preview": preview.join("\n"),
    })
}
