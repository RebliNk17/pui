//! Explicit, idle-only navigation. Never auto-send the restored prompt.
use super::*;
use crate::transcript::MessageAction;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::Write,
    path::{Component, Path},
};
#[cfg(test)]
#[path = "rewind_tests.rs"]
mod tests;

const MAX_SESSION_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;
const MAX_FILE_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_FILE_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;
const MAX_SNAPSHOT_FILES: usize = 128;

#[derive(Clone)]
struct Request {
    path: String,
    point: protocol::HistoryPoint,
    message: Message,
    operation: MessageAction,
    mode: Mode,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Messages,
    Both,
    Code,
}
impl Mode {
    fn key(self) -> &'static str {
        match self {
            Self::Messages => "messages",
            Self::Both => "both",
            Self::Code => "code",
        }
    }
    fn rewound_banner_label(self) -> &'static str {
        match self {
            Self::Messages => "Rewound conversation",
            Self::Both => "Rewound conversation/files",
            Self::Code => "Rewound files",
        }
    }
}

#[derive(Clone)]
struct PreFileSnapshot {
    rel_path: String,
    existed: bool,
    bytes: Vec<u8>,
    mode: u32,
    pre_sha256: [u8; 32],
}

#[derive(Clone)]
pub(super) struct UndoFile {
    pub(super) rel_path: String,
    pub(super) existed: bool,
    pub(super) bytes: Vec<u8>,
    pub(super) mode: u32,
    pub(super) pre_sha256: [u8; 32],
    pub(super) post_existed: bool,
    pub(super) post_mode: u32,
    pub(super) post_sha256: [u8; 32],
}

#[derive(Clone)]
enum SessionSnapshot {
    File {
        bytes: Vec<u8>,
        pre_sha256: [u8; 32],
        post_sha256: Option<[u8; 32]>,
        messages: Vec<Message>,
        history_points: Vec<protocol::HistoryPoint>,
    },
    InMemory {
        messages: Vec<Message>,
        history_points: Vec<protocol::HistoryPoint>,
    },
}

#[derive(Clone)]
struct PendingUndo {
    session_path: PathBuf,
    cwd: PathBuf,
    mode: Mode,
    session: Option<SessionSnapshot>,
    session_valid: bool,
    files_valid: bool,
    pre_files: Vec<PreFileSnapshot>,
    draft: String,
    images: Vec<crate::media::Attachment>,
    quotes: Vec<context_capture::SavedCard>,
    history_drafts_len: usize,
}

#[derive(Clone)]
pub(super) struct UndoRewind {
    pub(super) session_path: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) mode: Mode,
    session: Option<SessionSnapshot>,
    pub(super) files: Vec<UndoFile>,
    pub(super) draft: String,
    pub(super) images: Vec<crate::media::Attachment>,
    quotes: Vec<context_capture::SavedCard>,
    history_drafts_len: usize,
    saved_draft_pushed: bool,
}

pub(super) struct Pending {
    id: String,
    rpc_id: String,
    started: std::time::Instant,
    timed_out: bool,
    request: Request,
    undo: PendingUndo,
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

fn file_mode(meta: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() {
            0o444
        } else {
            0o644
        }
    }
}

fn safe_workspace_rel_path(canonical_root: &Path, input: &str) -> Option<(String, PathBuf)> {
    let trimmed = input.trim();
    if trimmed.is_empty()
        || trimmed != input
        || trimmed.starts_with('~')
        || trimmed.starts_with('@')
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    let candidate = Path::new(trimmed);
    let rel = if candidate.is_absolute() {
        candidate.strip_prefix(canonical_root).ok()?
    } else {
        candidate
    };
    let mut normalized = PathBuf::new();
    for comp in rel.components() {
        let Component::Normal(seg) = comp else {
            return None;
        };
        let s = seg.to_str()?;
        if s.is_empty()
            || matches!(s, ".git" | ".pi" | ".ssh" | ".aws" | "node_modules")
            || s == ".env"
            || s.starts_with(".env.")
        {
            return None;
        }
        normalized.push(seg);
    }
    if normalized.as_os_str().is_empty() {
        return None;
    }
    let mut probe = canonical_root.to_path_buf();
    for comp in normalized.components() {
        probe.push(comp);
        if let Ok(meta) = std::fs::symlink_metadata(&probe)
            && meta.file_type().is_symlink()
        {
            return None;
        }
    }
    let rel_str = normalized.to_str()?.replace('\\', "/");
    Some((rel_str, probe))
}

type DiskFileState = Option<(Vec<u8>, u32, [u8; 32])>;
type SessionBytes = Option<(Vec<u8>, [u8; 32])>;
type FileRestoreTarget = (PathBuf, Option<(Vec<u8>, u32)>);

fn read_disk_file_state(path: &Path) -> Result<DiskFileState, ()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink()
                || !meta.file_type().is_file()
                || meta.len() > MAX_FILE_SNAPSHOT_BYTES as u64
            {
                return Err(());
            }
            let bytes = std::fs::read(path).map_err(|_| ())?;
            if bytes.len() > MAX_FILE_SNAPSHOT_BYTES {
                return Err(());
            }
            let digest = sha256_bytes(&bytes);
            Ok(Some((bytes, file_mode(&meta), digest)))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

fn read_session_bytes_bounded(path: &Path) -> Result<SessionBytes, ()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink()
                || !meta.file_type().is_file()
                || meta.len() > MAX_SESSION_SNAPSHOT_BYTES as u64
            {
                return Err(());
            }
            let bytes = std::fs::read(path).map_err(|_| ())?;
            if bytes.len() > MAX_SESSION_SNAPSHOT_BYTES {
                return Err(());
            }
            let digest = sha256_bytes(&bytes);
            Ok(Some((bytes, digest)))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

fn atomic_write_bytes(dest: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| "Invalid destination path".to_owned())?;
    std::fs::create_dir_all(parent).map_err(|e| format!("Could not prepare directory: {e}"))?;
    let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let temp = parent.join(format!(".{name}.pui-undo-{}", uuid::Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, dest)
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&temp);
        return Err(format!(
            "Could not atomically restore {}: {err}",
            dest.display()
        ));
    }
    Ok(())
}

fn checkpoint_paths_from_session(session_bytes: &[u8], entry_id: &str) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(session_bytes) else {
        return Vec::new();
    };
    let dir = std::env::var_os("PUI_CHECKPOINT_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::data_local_dir().map(|d| d.join("pui/checkpoints-v1")));
    let Some(dir) = dir else {
        return Vec::new();
    };
    let mut seen_entry = false;
    let mut paths = Vec::new();
    for line in text.lines() {
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if val["id"].as_str() == Some(entry_id) {
            seen_entry = true;
        }
        if seen_entry
            && val["type"].as_str() == Some("custom")
            && val["customType"].as_str() == Some("pui-checkpoint")
            && let Some(key) = val["data"]["key"].as_str()
            && key.len() == 64
            && key.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(raw) = std::fs::read_to_string(dir.join(format!("{key}.json")))
            && let Ok(cp) = serde_json::from_str::<Value>(&raw)
            && let Some(changes) = cp["changes"].as_array()
        {
            for ch in changes {
                if let Some(p) = ch["path"].as_str() {
                    paths.push(p.to_owned());
                }
            }
        }
    }
    paths
}
#[derive(Default)]
pub(super) struct View {
    request: Option<Request>,
    error: Option<String>,
}
impl View {
    pub(super) fn is_open(&self) -> bool {
        self.request.is_some()
    }
}
fn point_for<'a>(
    message: &Message,
    points: &'a [protocol::HistoryPoint],
) -> Option<&'a protocol::HistoryPoint> {
    // Exact timestamp + raw text. Never use text-only/index
    // guesses: duplicate prompts and partial previews must not rewind another turn.
    let mut matches = points.iter().filter(|p| {
        p.timestamp == message.timestamp && p.text == message.text && p.role == message.role
    });
    let point = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(point)
    }
}
impl Pui {
    pub(super) fn history_ready(&self) -> bool {
        !self.demo
            && !self.is_mirror()
            && self.connected
            && self.client.is_some()
            && self.ultracode_ready
            && self.state.ready()
            && !self.loading_chat
            && !self.resource_reload.pending()
            && !self.resource_reload.confirming()
            && self.state.dialogs.is_empty()
            && self.deliveries.is_empty()
            && self.interrupt.is_none()
            && self.state.pending_messages.is_empty()
            && self.history_pending.is_none()
            && !self.restoring_code()
            && self.history_drafts.len() < 8
            && self.state.session_file.is_some()
            && self.state.session_file.as_ref().is_none_or(|p| {
                self.waiting
                    .get(&PathBuf::from(p))
                    .is_none_or(Vec::is_empty)
            })
    }
    pub(super) fn history_action(&mut self) {
        let Some((index, operation)) = self.transcript.message_action.take() else {
            return;
        };
        if !self.history_ready() {
            return;
        }
        let Some(message) = self.state.messages.get(index) else {
            return;
        };
        if operation == MessageAction::Fork
            && self
                .agents
                .nodes
                .get(&self.agents.active)
                .is_some_and(|n| n.access == "read-only")
        {
            self.state.error = Some("Fork from the writable parent chat; read-only worker restrictions cannot be removed by forking.".into());
            return;
        }
        if operation != MessageAction::Fork && message.role != "user" {
            return;
        }
        if operation == MessageAction::Fork && message.role != "assistant" && message.role != "user"
        {
            return;
        }
        let Some(point) = point_for(message, &self.state.history_points) else {
            self.state.error = Some("No unambiguous Pi entry for this message yet. Wait for the chat to finish loading or reconnect with the current adapter.".into());
            return;
        };
        let request = Request {
            path: self.state.session_file.clone().unwrap(),
            point: point.clone(),
            message: message.clone(),
            operation,
            mode: Mode::Messages,
        };
        // Returning a prompt to the composer is reversible and never sends it.
        // Ask only when there is a real file-restore choice (or a new fork).
        if operation != MessageAction::Fork
            && (request.point.file_changes == Some(0)
                || request.point.code_reason.is_some()
                || !self.workspace_restore_idle())
        {
            self.begin_history(request);
        } else {
            self.history_view = View {
                request: Some(request),
                error: None,
            };
        }
    }
    pub(super) fn history_confirmation(&mut self, ctx: &egui::Context) {
        let Some(mut request) = self.history_view.request.clone() else {
            return;
        };
        if self.state.session_file.as_deref() != Some(&request.path) {
            self.history_view = Default::default();
            return;
        }
        let fork = request.operation == MessageAction::Fork;
        let choice = confirmations::Dialog::new(
            "history-restore-confirmation",
            match request.operation {
                MessageAction::Edit => "Edit message",
                MessageAction::Fork if request.message.role == "user" => "Fork from this message?",
                MessageAction::Fork => "Fork after this response?",
                MessageAction::Rewind => "Rewind conversation",
            },
            if fork {
                if request.message.role == "user" {
                    "Start a separate conversation branched from this message. Nothing will be rerun."
                } else {
                    "Start a separate conversation including this response. Nothing will be rerun."
                }
            } else {
                "Bring this prompt back to the composer. Choose what happens to files; nothing is sent until you send it."
            },
            "Cancel",
            match (request.operation, request.mode) { (MessageAction::Fork, _) => "Create fork", (_, Mode::Code) => "Restore files", (MessageAction::Edit, Mode::Messages) => "Edit message", (MessageAction::Edit, Mode::Both) => "Restore files and edit", (_, Mode::Messages) => "Rewind messages", (_, Mode::Both) => "Restore files and rewind" },
        ).width(440.0).destructive(!fork && request.mode != Mode::Messages).enabled(self.history_ready() && (request.mode == Mode::Messages || self.workspace_restore_idle())).show(ctx, |ui| {
                egui::Frame::new().fill(theme::palette(ctx).sidebar).corner_radius(8).inner_margin(12).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(48.0).show(ui, |ui| {
                        ui.add(egui::Label::new(crate::transcript::user_display_text(&request.message)).wrap().selectable(true));
                        if request.operation != MessageAction::Fork && !request.message.images.is_empty() {ui.label(theme::small(ui,format!("{} attached file(s) will return to the draft",request.message.images.len())));}
                    });
                });
                ui.add_space(8.0);
                if request.operation == MessageAction::Fork {
                    ui.add(egui::Label::new("Creates a separate chat. The original chat and all files remain unchanged; both chats still use the same workspace.").wrap());
                } else {
                    ui.add(egui::Label::new(theme::small(ui, match request.point.file_changes {
                        Some(count) => format!("{count} captured file change(s) since this message"),
                        None => "File changes may exist since this message".into(),
                    })).wrap());
                    for (mode,title,description) in [(Mode::Messages,"Keep current files","Edit the conversation only. Your files stay exactly as they are."),(Mode::Both,"Restore files and conversation","Undo captured file changes and return this prompt to the composer."),(Mode::Code,"Restore files only","Undo captured file changes. Keep the conversation and draft unchanged.")] {
                        let available = mode == Mode::Messages || (request.point.code_reason.is_none() && self.workspace_restore_idle());
                        ui.add_enabled_ui(available, |ui| {
                            if prompt_ui::option(ui, title, description, request.mode == mode).clicked() { request.mode = mode; }
                        });
                    }
                    if let Some(reason)=&request.point.code_reason {ui.add(egui::Label::new(theme::small(ui,reason)).wrap());}
                    if !self.workspace_restore_idle() {ui.add(egui::Label::new(theme::small(ui,"File restore requires other agents in this window to finish or stop. Other windows and external writers cannot be locked by Pui; conflicts are checked before restoring.")).wrap());}
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(theme::small(ui,"Later messages remain in history. File restore cannot undo commits, deployments or other external actions.")).wrap());
                }
                if self.history_drafts.len() >= 8 {ui.add(egui::Label::new(theme::small(ui,"Restore or send saved drafts before another rewind; eight are already retained.")).wrap());}
                if request.operation != MessageAction::Fork && (!self.draft.is_empty() || !self.draft_images.is_empty()) {ui.add(egui::Label::new(theme::small(ui,"Your current unsent draft will be saved for manual recovery before replacing it.")).wrap());}
                if let Some(error)=&self.history_view.error {ui.colored_label(theme::palette(ctx).red,error);}
            });
        self.history_view.request = Some(request.clone());
        match choice {
            Some(confirmations::Choice::Cancel) => self.history_view = Default::default(),
            Some(confirmations::Choice::Confirm) => self.begin_history(request),
            None => {}
        }
    }
    pub(super) fn restoring_code(&self) -> bool {
        self.history_pending
            .as_ref()
            .is_some_and(|p| p.request.mode != Mode::Messages)
            || self.agents.parked.values().any(|chat| {
                chat.history_pending
                    .as_ref()
                    .is_some_and(|p| p.request.mode != Mode::Messages)
            })
    }
    fn workspace_restore_idle(&self) -> bool {
        self.agents.parked.values().all(|chat| {
            chat.client.is_none() || (chat.state.ready() && chat.history_pending.is_none())
        }) && self
            .agents
            .nodes
            .values()
            .all(|node| node.stopped || node.path.is_some() || node.id == self.agents.active)
    }
    fn begin_history(&mut self, request: Request) {
        if !self.history_ready() || self.state.session_file.as_deref() != Some(&request.path) {
            return;
        }
        // Resolve the entry again: a dialog must never apply stale restore metadata.
        let Some(point) = point_for(&request.message, &self.state.history_points) else {
            return;
        };
        if point.entry_id != request.point.entry_id {
            return;
        }
        if request.mode != Mode::Messages
            && (point.code_reason.is_some() || !self.workspace_restore_idle())
        {
            return;
        }
        let undo = self.capture_pending_undo(&request);
        let id = uuid::Uuid::new_v4().to_string();
        let payload = json!({"id":id,"entryId":request.point.entry_id,"operation":match request.operation {MessageAction::Edit=>"edit",MessageAction::Fork=>"fork",MessageAction::Rewind=>"rewind"},"mode":request.mode.key()});
        let record = json!({"type":"prompt","message":format!("/pui-history {payload}")});
        if let Some(client) = self.client.as_mut() {
            match client.enqueue(record) {
                Ok(rpc_id) => {
                    self.history_pending = Some(Pending {
                        id,
                        rpc_id,
                        started: std::time::Instant::now(),
                        timed_out: false,
                        request,
                        undo,
                    });
                    self.history_view = Default::default();
                }
                Err(error) => {
                    self.state.error = Some(error.clone());
                    self.history_view.error = Some(error);
                }
            }
        }
    }
    fn capture_pending_undo(&self, request: &Request) -> PendingUndo {
        let session_path = PathBuf::from(&request.path);
        let canonical_cwd =
            std::fs::canonicalize(&self.prefs.cwd).unwrap_or_else(|_| self.prefs.cwd.clone());
        let mut raw_session_bytes: Option<Vec<u8>> = None;
        let (session, session_valid) = if request.operation == MessageAction::Fork {
            (None, false)
        } else if request.mode == Mode::Code {
            (None, true)
        } else {
            match read_session_bytes_bounded(&session_path) {
                Ok(Some((bytes, pre_sha256))) => {
                    raw_session_bytes = Some(bytes.clone());
                    (
                        Some(SessionSnapshot::File {
                            bytes,
                            pre_sha256,
                            post_sha256: None,
                            messages: self.state.messages.clone(),
                            history_points: self.state.history_points.clone(),
                        }),
                        true,
                    )
                }
                Ok(None) => {
                    let approx_bytes: usize =
                        self.state.messages.iter().map(|m| m.text.len() + 128).sum();
                    if approx_bytes <= MAX_SESSION_SNAPSHOT_BYTES {
                        (
                            Some(SessionSnapshot::InMemory {
                                messages: self.state.messages.clone(),
                                history_points: self.state.history_points.clone(),
                            }),
                            true,
                        )
                    } else {
                        (None, false)
                    }
                }
                Err(()) => (None, false),
            }
        };

        let mut pre_files = Vec::new();
        let mut files_valid = request.operation != MessageAction::Fork;
        if files_valid && request.mode != Mode::Messages {
            if !canonical_cwd.is_dir() {
                files_valid = false;
            } else {
                let mut candidates = BTreeSet::new();
                if let Some(ref bytes) = raw_session_bytes {
                    for p in checkpoint_paths_from_session(bytes, &request.point.entry_id) {
                        candidates.insert(p);
                    }
                }
                let start_idx = self
                    .state
                    .messages
                    .iter()
                    .position(|m| {
                        m.timestamp == request.message.timestamp
                            && m.role == request.message.role
                            && m.text == request.message.text
                    })
                    .unwrap_or(0);
                for msg in &self.state.messages[start_idx..] {
                    for tool in &msg.tools {
                        if !tool.path.is_empty() {
                            candidates.insert(tool.path.clone());
                        }
                    }
                }
                for rec in activity::recorded_files(&self.state.messages[start_idx..]) {
                    if !rec.path.is_empty() {
                        candidates.insert(rec.path);
                    }
                }
                for wf in &self.workspace.files {
                    if !wf.path.is_empty() {
                        candidates.insert(wf.path.clone());
                    }
                }

                let mut total_bytes = 0_usize;
                for raw in candidates {
                    let Some((rel_path, abs_path)) = safe_workspace_rel_path(&canonical_cwd, &raw)
                    else {
                        continue;
                    };
                    if pre_files
                        .iter()
                        .any(|f: &PreFileSnapshot| f.rel_path == rel_path)
                    {
                        continue;
                    }
                    if pre_files.len() >= MAX_SNAPSHOT_FILES {
                        files_valid = false;
                        break;
                    }
                    match read_disk_file_state(&abs_path) {
                        Ok(Some((bytes, mode, pre_sha256))) => {
                            total_bytes = total_bytes.saturating_add(bytes.len());
                            if total_bytes > MAX_TOTAL_FILE_SNAPSHOT_BYTES {
                                files_valid = false;
                                break;
                            }
                            pre_files.push(PreFileSnapshot {
                                rel_path,
                                existed: true,
                                bytes,
                                mode,
                                pre_sha256,
                            });
                        }
                        Ok(None) => {
                            pre_files.push(PreFileSnapshot {
                                rel_path,
                                existed: false,
                                bytes: Vec::new(),
                                mode: 0o644,
                                pre_sha256: sha256_bytes(b""),
                            });
                        }
                        Err(()) => {
                            files_valid = false;
                            break;
                        }
                    }
                }
            }
        }

        PendingUndo {
            session_path,
            cwd: canonical_cwd,
            mode: request.mode,
            session,
            session_valid,
            files_valid,
            pre_files,
            draft: self.draft.clone(),
            images: self.draft_images.images(),
            quotes: self.context_chips.saved_cards(),
            history_drafts_len: self.history_drafts.len(),
        }
    }
    fn finalize_undo_rewind(
        &mut self,
        mut pending_undo: PendingUndo,
        result_value: &Value,
        saved_draft_pushed: bool,
    ) {
        if !pending_undo.session_valid || !pending_undo.files_valid {
            self.undo_rewind = None;
            return;
        }
        if let Some(SessionSnapshot::File {
            ref mut post_sha256,
            ..
        }) = pending_undo.session
        {
            match read_session_bytes_bounded(&pending_undo.session_path) {
                Ok(Some((_, digest))) => *post_sha256 = Some(digest),
                Ok(None) => *post_sha256 = None,
                Err(()) => {
                    self.undo_rewind = None;
                    return;
                }
            }
        }
        let mut undo_files = Vec::new();
        if pending_undo.mode != Mode::Messages {
            if let Some(recovery_path) = result_value["recovery"].as_str()
                && let Ok(raw) = std::fs::read_to_string(recovery_path)
                && let Ok(manifest) = serde_json::from_str::<Value>(&raw)
                && let Some(items) = manifest["files"].as_array()
            {
                for item in items {
                    let Some(p) = item["path"].as_str() else {
                        continue;
                    };
                    let Some((rel, _)) = safe_workspace_rel_path(&pending_undo.cwd, p) else {
                        self.undo_rewind = None;
                        return;
                    };
                    if !pending_undo.pre_files.iter().any(|f| f.rel_path == rel) {
                        self.undo_rewind = None;
                        return;
                    }
                }
            }
            for pre in pending_undo.pre_files {
                let Some((_, abs_path)) = safe_workspace_rel_path(&pending_undo.cwd, &pre.rel_path)
                else {
                    self.undo_rewind = None;
                    return;
                };
                match read_disk_file_state(&abs_path) {
                    Ok(Some((_, post_mode, post_sha256))) => {
                        undo_files.push(UndoFile {
                            rel_path: pre.rel_path,
                            existed: pre.existed,
                            bytes: pre.bytes,
                            mode: pre.mode,
                            pre_sha256: pre.pre_sha256,
                            post_existed: true,
                            post_mode,
                            post_sha256,
                        });
                    }
                    Ok(None) => {
                        undo_files.push(UndoFile {
                            rel_path: pre.rel_path,
                            existed: pre.existed,
                            bytes: pre.bytes,
                            mode: pre.mode,
                            pre_sha256: pre.pre_sha256,
                            post_existed: false,
                            post_mode: 0o644,
                            post_sha256: sha256_bytes(b""),
                        });
                    }
                    Err(()) => {
                        self.undo_rewind = None;
                        return;
                    }
                }
            }
        }
        self.undo_rewind = Some(UndoRewind {
            session_path: pending_undo.session_path,
            cwd: pending_undo.cwd,
            mode: pending_undo.mode,
            session: pending_undo.session,
            files: undo_files,
            draft: pending_undo.draft,
            images: pending_undo.images,
            quotes: pending_undo.quotes,
            history_drafts_len: pending_undo.history_drafts_len,
            saved_draft_pushed,
        });
    }
    pub(super) fn history_event(&mut self, record: &Value) -> bool {
        if record["type"] == "response"
            && self
                .history_pending
                .as_ref()
                .is_some_and(|p| record["id"].as_str() == Some(p.rpc_id.as_str()))
        {
            if record["success"] == false {
                self.history_pending = None;
                self.state.error = Some("Pi rejected history navigation. No prompt was resent. Reconnect with the updated Pui adapter.".into());
            }
            return true;
        }
        if record["type"] != "extension_ui_request"
            || record["method"] != "setStatus"
            || record["statusKey"] != "pui-history-result"
        {
            return false;
        }
        let Ok(value) = serde_json::from_str::<Value>(protocol::string(record, "statusText"))
        else {
            return true;
        };
        if self
            .history_pending
            .as_ref()
            .is_none_or(|p| Some(p.id.as_str()) != value["id"].as_str())
        {
            return true;
        }
        let pending = self.history_pending.take().unwrap();
        if value["success"] != true {
            self.state.error = Some(
                value["error"]
                    .as_str()
                    .unwrap_or("History operation failed. Nothing was rerun.")
                    .into(),
            );
            return true;
        }
        let pending_undo = pending.undo;
        let request = pending.request;
        let saved_draft = if request.operation != MessageAction::Fork
            && request.mode != Mode::Code
            && (!self.draft.is_empty()
                || !self.draft_images.is_empty()
                || self.context_chips.has_quotes())
        {
            Some(run_status::WaitingMessage {
                text: self.outgoing_text(),
                images: self.draft_images.images(),
                mode: self.prefs.settings.delivery,
            })
        } else {
            None
        };
        let saved_draft_pushed = saved_draft.is_some();
        if request.operation == MessageAction::Fork {
            let Some(path) = value["path"].as_str() else {
                self.state.error =
                    Some("Fork did not return a session path. No prompt was sent.".into());
                return true;
            };
            let fork_path = PathBuf::from(path);
            let parent_path = PathBuf::from(&request.path);
            if fork_path != parent_path {
                self.prefs
                    .chats
                    .entry(fork_path.clone())
                    .or_default()
                    .parent_session = Some(parent_path);
            }
            if !self.agents.background {
                self.ensure_agent();
                self.update_session_title();
                self.publish_live();
                self.park_tree();
                self.connect(&self.ctx.clone(), Some(fork_path));
                self.ensure_agent();
            } else {
                self.state.notice = Some(format!(
                    "Fork created at {path}. Open it from the sidebar; nothing was sent."
                ));
                self.refresh_sessions();
                return true;
            }
        } else {
            if request.mode != Mode::Code {
                self.loading_chat = true;
                self.preview_rx = None;
                self.preview_partial = false;
            }
            self.send(protocol::command("get_state"));
            self.send(protocol::command("get_entries"));
            self.send(protocol::command("get_session_stats"));
            self.refresh_workspace();
        }
        if request.operation != MessageAction::Fork && request.mode != Mode::Code {
            if let Some(saved) = saved_draft {
                self.history_drafts.push(saved);
            }
            let text = crate::transcript::user_display_text(&request.message).to_owned();
            self.restore_draft_text(&text);
            self.draft_images.set_images(request.message.images);
            self.recall = Default::default();
            self.focus_composer = true;
        }
        if request.operation != MessageAction::Fork {
            self.finalize_undo_rewind(pending_undo, &value, saved_draft_pushed);
        }
        self.state.error = None;
        self.state.notice = match (request.operation, request.mode) {
            (MessageAction::Fork, _) => Some("Fork created including the selected response. The original chat is unchanged. Send a new message when ready."),
            (_, Mode::Code) => Some("Captured files restored. Conversation and draft kept; nothing was rerun."),
            (_, Mode::Both) => Some("Captured files restored and prompt ready to edit. Review the draft, then send when ready."),
            // The prompt is already in the focused composer; a toast would only repeat that.
            (_, Mode::Messages) => None,
        }
        .map(Into::into);
        self.refresh_sessions();
        true
    }
    pub(super) fn poll_history(&mut self) {
        let Some(pending) = &mut self.history_pending else {
            return;
        };
        if pending.timed_out {
            return;
        }
        let deadline = Duration::from_secs(30);
        if pending.started.elapsed() >= deadline {
            pending.timed_out = true;
            self.state.error = Some("History navigation timed out; outcome unknown. Sending remains paused until Pi acknowledges or you explicitly reconnect. Check the chat/files before retrying. No automatic replay.".into());
        } else {
            self.ctx
                .request_repaint_after(deadline.saturating_sub(pending.started.elapsed()));
        }
    }
    pub(super) fn apply_undo_rewind(&mut self) -> bool {
        let Some(undo) = self.undo_rewind.clone() else {
            return false;
        };
        if self.demo
            || self.is_mirror()
            || !self.state.ready()
            || self.loading_chat
            || self.history_pending.is_some()
            || self.restoring_code()
            || !self.deliveries.is_empty()
            || !self.state.pending_messages.is_empty()
        {
            self.state.error =
                Some("Wait for the current operation to finish before undoing rewind.".into());
            return false;
        }
        if self.state.session_file.as_deref().map(Path::new) != Some(undo.session_path.as_path()) {
            self.undo_rewind = None;
            return false;
        }
        if undo.mode != Mode::Messages && !self.workspace_restore_idle() {
            self.state.error = Some(
                "Finish or stop other agents in this workspace before undoing file rewind.".into(),
            );
            return false;
        }

        // Preflight 1: verify workspace files have not been modified externally since rewind!
        let mut file_targets: Vec<FileRestoreTarget> = Vec::with_capacity(undo.files.len());
        for file in &undo.files {
            if sha256_bytes(&file.bytes) != file.pre_sha256 {
                self.state.error = Some("Undo rewind snapshot failed SHA-256 verification.".into());
                return false;
            }
            let Some((_, abs_path)) = safe_workspace_rel_path(&undo.cwd, &file.rel_path) else {
                self.state.error = Some(format!(
                    "Cannot undo rewind: {} is no longer a safe workspace path.",
                    file.rel_path
                ));
                return false;
            };
            let current = match read_disk_file_state(&abs_path) {
                Ok(state) => state,
                Err(()) => {
                    self.state.error = Some(format!(
                        "Cannot undo rewind: {} was modified externally since the rewind.",
                        file.rel_path
                    ));
                    return false;
                }
            };
            match (&current, file.post_existed) {
                (Some((bytes, mode, digest)), true)
                    if *mode == file.post_mode && *digest == file.post_sha256 =>
                {
                    file_targets.push((abs_path, Some((bytes.clone(), *mode))));
                }
                (None, false) => {
                    file_targets.push((abs_path, None));
                }
                _ => {
                    self.state.error = Some(format!(
                        "Cannot undo rewind: {} was modified externally since the rewind.",
                        file.rel_path
                    ));
                    return false;
                }
            }
        }

        // Preflight 2: verify session JSONL snapshot integrity & unchanged disk state.
        if undo.mode != Mode::Code
            && let Some(SessionSnapshot::File {
                ref bytes,
                pre_sha256,
                post_sha256,
                ..
            }) = undo.session
        {
            if sha256_bytes(bytes) != pre_sha256 {
                self.state.error =
                    Some("Undo rewind session snapshot failed SHA-256 verification.".into());
                return false;
            }
            match read_session_bytes_bounded(&undo.session_path) {
                Ok(Some((_, current_digest))) => {
                    if let Some(expected_post) = post_sha256
                        && current_digest != expected_post
                    {
                        self.state.error = Some(
                            "Cannot undo rewind: session file was modified after the rewind."
                                .into(),
                        );
                        return false;
                    }
                }
                Ok(None) if post_sha256.is_none() => {}
                _ => {
                    self.state.error =
                        Some("Cannot undo rewind: session file is unavailable or modified.".into());
                    return false;
                }
            }
        }

        // Apply 1: atomically restore pre-rewind workspace files, rolling back on any I/O failure.
        if undo.mode != Mode::Messages {
            let mut applied_count = 0_usize;
            let mut io_error = None;
            for (idx, file) in undo.files.iter().enumerate() {
                let (ref abs_path, _) = file_targets[idx];
                let res = if file.existed {
                    atomic_write_bytes(abs_path, &file.bytes, file.mode)
                } else {
                    match std::fs::remove_file(abs_path) {
                        Ok(()) => Ok(()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(format!("Could not remove {}: {e}", abs_path.display())),
                    }
                };
                match res {
                    Ok(()) => applied_count += 1,
                    Err(err) => {
                        io_error = Some(err);
                        break;
                    }
                }
            }
            if let Some(err) = io_error {
                for idx in (0..applied_count).rev() {
                    let (ref abs_path, ref prev) = file_targets[idx];
                    match prev {
                        Some((prev_bytes, prev_mode)) => {
                            let _ = atomic_write_bytes(abs_path, prev_bytes, *prev_mode);
                        }
                        None => {
                            let _ = std::fs::remove_file(abs_path);
                        }
                    }
                }
                self.state.error = Some(err);
                return false;
            }
        }

        // Apply 2: atomically restore pre-rewind session transcript & JSONL.
        if undo.mode != Mode::Code
            && let Some(session_snap) = undo.session
        {
            match session_snap {
                SessionSnapshot::File {
                    bytes,
                    messages,
                    history_points,
                    ..
                } => {
                    if let Err(err) = atomic_write_bytes(&undo.session_path, &bytes, 0o600) {
                        if undo.mode != Mode::Messages {
                            for (abs_path, prev) in &file_targets {
                                match prev {
                                    Some((prev_bytes, prev_mode)) => {
                                        let _ =
                                            atomic_write_bytes(abs_path, prev_bytes, *prev_mode);
                                    }
                                    None => {
                                        let _ = std::fs::remove_file(abs_path);
                                    }
                                }
                            }
                        }
                        self.state.error = Some(err);
                        return false;
                    }
                    self.transcript
                        .replace_history(&self.state.messages, &messages);
                    self.state.messages = messages;
                    self.state.history_points = history_points;
                    self.state.transcript_revision = self.state.transcript_revision.wrapping_add(1);
                    self.state.prose_revision = self.state.prose_revision.wrapping_add(1);
                    self.state.outputs_revision = self.state.outputs_revision.wrapping_add(1);
                    #[cfg(not(test))]
                    {
                        self.send(json!({
                            "type": "switch_session",
                            "sessionPath": undo.session_path
                        }));
                    }
                    #[cfg(test)]
                    {
                        self.send(protocol::command("get_state"));
                        self.send(protocol::command("get_entries"));
                    }
                }
                SessionSnapshot::InMemory {
                    messages,
                    history_points,
                } => {
                    self.transcript
                        .replace_history(&self.state.messages, &messages);
                    self.state.messages = messages;
                    self.state.history_points = history_points;
                    self.state.transcript_revision = self.state.transcript_revision.wrapping_add(1);
                    self.state.prose_revision = self.state.prose_revision.wrapping_add(1);
                    self.state.outputs_revision = self.state.outputs_revision.wrapping_add(1);
                }
            }
        }

        // Apply 3: restore previous composer draft, attachments, and context chips.
        if undo.mode != Mode::Code {
            if undo.saved_draft_pushed && self.history_drafts.len() > undo.history_drafts_len {
                self.history_drafts.pop();
            }
            self.restore_draft_text(&undo.draft);
            self.context_chips.restore_cards(&undo.quotes);
            self.draft_images.set_images(undo.images);
            self.recall = Default::default();
            self.focus_composer = true;
        }

        self.undo_rewind = None;
        self.state.error = None;
        self.state.notice = Some(
            match undo.mode {
                Mode::Messages => "Rewind undone. Previous conversation and draft restored.",
                Mode::Both => "Rewind undone. Previous conversation, files and draft restored.",
                Mode::Code => "Rewind undone. Previous workspace files restored.",
            }
            .into(),
        );
        self.refresh_workspace();
        self.refresh_sessions();
        true
    }
    pub(super) fn history_draft_recovery(&mut self, ui: &mut egui::Ui) {
        if self.history_pending.is_some() {
            ui.horizontal(|ui| {
                ui.label(theme::small(
                    ui,
                    "Returning to your message… · nothing will be sent",
                ));
                if self.history_pending.as_ref().is_some_and(|p| p.timed_out)
                    && ui.small_button("Reconnect to inspect").clicked()
                {
                    self.history_pending = None;
                    self.connect(
                        &self.ctx.clone(),
                        self.state.session_file.as_ref().map(PathBuf::from),
                    );
                }
            });
        }
        if let Some(ref undo) = self.undo_rewind
            && self.state.session_file.as_deref().map(Path::new)
                == Some(undo.session_path.as_path())
        {
            let banner_label = undo.mode.rewound_banner_label();
            let can_undo = !self.loading_chat
                && self.history_pending.is_none()
                && !self.restoring_code()
                && self.state.ready();
            let mut apply_undo = false;
            let mut dismiss_undo = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::small(ui, banner_label));
                ui.label(theme::small(ui, "·"));
                if ui
                    .add_enabled_ui(can_undo, |ui| ui.small_button("Undo rewind"))
                    .inner
                    .clicked()
                {
                    apply_undo = true;
                }
                ui.label(theme::small(ui, "·"));
                let dismiss_resp = icons::button(ui, Icon::Close, "Dismiss");
                #[cfg(test)]
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new("rewind-undo-dismiss-rect"), dismiss_resp.rect);
                });
                if dismiss_resp.clicked() {
                    dismiss_undo = true;
                }
            });
            if dismiss_undo {
                self.undo_rewind = None;
            } else if apply_undo {
                self.apply_undo_rewind();
            }
        }
        if self.history_drafts.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(theme::small(
                ui,
                format!("{} draft(s) saved before rewind", self.history_drafts.len()),
            ));
            if ui.small_button("Restore saved draft").clicked() {
                if self.draft.is_empty() && self.draft_images.is_empty() {
                    let draft = self.history_drafts.remove(0);
                    self.restore_draft_text(&draft.text);
                    self.draft_images.set_images(draft.images);
                    self.focus_composer = true;
                } else {
                    self.state.error = Some(
                        "Clear or send the current draft first; it will not be overwritten.".into(),
                    );
                }
            }
        });
    }
}
