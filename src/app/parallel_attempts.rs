//! Best-of-N parallel isolated Git worktree attempts (`1× / 2× / 3×`), live comparison
//! card, and reviewed safe net-change apply-back ("Keep Version N" / "Discard unkept").
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

pub const SELECTOR_TOOLTIP: &str =
    "Run N isolated worktree versions in parallel. Your folder doesn't change until you keep one.";

const STAT_POLL_INTERVAL: Duration = Duration::from_millis(2500);
const GIT_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_APPLY_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_GIT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_DIFF_PREVIEW_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffShortStat {
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
}

impl DiffShortStat {
    pub fn is_empty(&self) -> bool {
        self.files_changed == 0 && self.insertions == 0 && self.deletions == 0
    }

    pub fn summary_label(&self) -> String {
        if self.files_changed == 0 {
            "No file changes".to_owned()
        } else {
            let noun = if self.files_changed == 1 {
                "file"
            } else {
                "files"
            };
            format!(
                "{} {noun} · +{} −{}",
                self.files_changed, self.insertions, self.deletions
            )
        }
    }

    pub fn compact_badge(&self) -> String {
        if self.files_changed == 0 {
            "0 files".to_owned()
        } else {
            format!("+{} −{}", self.insertions, self.deletions)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplySummary {
    pub files_applied: usize,
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
}

#[derive(Clone, Debug)]
pub struct AttemptVersion {
    pub version: usize,
    pub agent_id: String,
    pub worktree: Option<PathBuf>,
    pub base_head: Option<String>,
    pub stat: DiffShortStat,
    pub last_polled: Option<Instant>,
    pub settled_polled: bool,
}

#[derive(Clone, Debug)]
pub struct ParallelAttemptGroup {
    pub parent_cwd: PathBuf,
    pub prompt: String,
    pub base_head: Option<String>,
    pub selected_tab: usize,
    pub attempts: Vec<AttemptVersion>,
    pub kept_version: Option<usize>,
    pub discarded_unkept: bool,
    pub last_notice: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) enum PendingAttemptConfirm {
    Keep {
        parent_id: String,
        version: usize,
        agent_id: String,
        parent_cwd: PathBuf,
        worktree: PathBuf,
        base_head: String,
        stat: DiffShortStat,
    },
    DiscardUnkept {
        parent_id: String,
        kept_version: Option<usize>,
        targets: Vec<(usize, String, Option<PathBuf>)>,
        parent_cwd: PathBuf,
    },
}

enum CardAction {
    None,
    SelectTab(usize),
    OpenSession(String),
    OpenSplit(String),
    InspectDiff {
        version: usize,
        worktree: PathBuf,
        base_head: Option<String>,
    },
    RequestKeep(usize),
    RequestDiscardUnkept,
    DismissCard,
}

type ApplyInFlight = (String, usize, Receiver<Result<ApplySummary, String>>);

pub(super) struct ParallelAttempts {
    pub(super) selected_count: usize,
    pub(super) groups: BTreeMap<String, ParallelAttemptGroup>,
    pub(super) confirm: Option<PendingAttemptConfirm>,
    stat_in_flight: BTreeMap<String, Receiver<(Option<String>, DiffShortStat)>>,
    diff_in_flight: Option<Receiver<Result<(String, String), String>>>,
    apply_in_flight: Option<ApplyInFlight>,
    discard_in_flight: Option<(String, Receiver<Result<usize, String>>)>,
    confirm_rendered_pass: Option<u64>,
    #[cfg(test)]
    pub(super) test_worktree_home: Option<PathBuf>,
}

impl Default for ParallelAttempts {
    fn default() -> Self {
        Self {
            selected_count: 1,
            groups: BTreeMap::new(),
            confirm: None,
            stat_in_flight: BTreeMap::new(),
            diff_in_flight: None,
            apply_in_flight: None,
            discard_in_flight: None,
            confirm_rendered_pass: None,
            #[cfg(test)]
            test_worktree_home: None,
        }
    }
}

impl ParallelAttempts {
    pub(super) fn confirming(&self) -> bool {
        self.confirm.is_some()
    }

    pub(super) fn owns_child(&self, child_id: &str) -> bool {
        self.groups
            .values()
            .any(|g| g.attempts.iter().any(|a| a.agent_id == child_id))
    }

    pub(super) fn forget_agents(&mut self, ids: &BTreeSet<String>) {
        self.groups.retain(|parent_id, group| {
            if ids.contains(parent_id) {
                return false;
            }
            group.attempts.retain(|a| !ids.contains(&a.agent_id));
            if group.selected_tab >= group.attempts.len() && !group.attempts.is_empty() {
                group.selected_tab = 0;
            }
            !group.attempts.is_empty()
        });
        self.stat_in_flight.retain(|id, _| !ids.contains(id));
        if self.confirm.as_ref().is_some_and(|c| match c {
            PendingAttemptConfirm::Keep {
                parent_id,
                agent_id,
                ..
            } => ids.contains(parent_id) || ids.contains(agent_id),
            PendingAttemptConfirm::DiscardUnkept { parent_id, .. } => ids.contains(parent_id),
        }) {
            self.confirm = None;
        }
    }
}

/// Parses `git diff --shortstat` output such as:
/// `" 3 files changed, 42 insertions(+), 11 deletions(-)"`.
pub fn parse_git_shortstat(output: &str) -> DiffShortStat {
    let mut stat = DiffShortStat::default();
    for segment in output.split(',') {
        let seg = segment.trim();
        let Some(num_str) = seg.split_whitespace().next() else {
            continue;
        };
        let Ok(n) = num_str.parse::<usize>() else {
            continue;
        };
        if seg.contains("file") {
            stat.files_changed = n;
        } else if seg.contains("insertion") {
            stat.insertions = n;
        } else if seg.contains("deletion") {
            stat.deletions = n;
        }
    }
    stat
}

fn run_git_bytes(cwd: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("git");
    cmd.arg("--no-replace-objects")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.quotepath=false",
        ])
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1");
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        cmd.env_remove(var);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start git: {e}"))?;
    let stdout = child.stdout.take().ok_or("Missing git stdout")?;
    let stderr = child.stderr.take().ok_or("Missing git stderr")?;

    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(MAX_GIT_BYTES + 1).read_to_end(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.take(64 * 1024).read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let (ok, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.success(), false),
            Ok(None) => {
                if start.elapsed() > GIT_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    break (false, true);
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => return Err(format!("Failed waiting for git: {e}")),
        }
    };

    let out = out_reader.join().unwrap_or_default();
    let err = err_reader.join().unwrap_or_default();
    if timed_out {
        return Err("Git inspection timed out.".into());
    }
    if out.len() as u64 > MAX_GIT_BYTES {
        return Err("Git output exceeded 8 MiB safety limit.".into());
    }
    if !ok {
        let msg = String::from_utf8_lossy(&err);
        let first = msg.lines().map(str::trim).find(|l| !l.is_empty());
        return Err(first.unwrap_or("Git command failed.").to_owned());
    }
    Ok(out)
}

fn resolve_head(cwd: &Path) -> Option<String> {
    let out = run_git_bytes(cwd, &["rev-parse", "--verify", "HEAD"]).ok()?;
    let head = String::from_utf8(out).ok()?.trim().to_owned();
    (matches!(head.len(), 40 | 64) && head.bytes().all(|b| b.is_ascii_hexdigit())).then_some(head)
}

/// Computes `DiffShortStat` off-thread using `git diff <base> --shortstat` plus any
/// newly created untracked files in the worktree.
pub fn compute_worktree_diff_stat(
    worktree: &Path,
    base_head: Option<&str>,
) -> (Option<String>, DiffShortStat) {
    if !worktree.is_dir() {
        return (base_head.map(str::to_owned), DiffShortStat::default());
    }
    let resolved_base = base_head
        .map(str::to_owned)
        .or_else(|| resolve_head(worktree));
    let target_ref = resolved_base.as_deref().unwrap_or("HEAD");

    let mut stat = match run_git_bytes(worktree, &["diff", target_ref, "--shortstat"]) {
        Ok(bytes) => parse_git_shortstat(&String::from_utf8_lossy(&bytes)),
        Err(_) => DiffShortStat::default(),
    };

    // Include non-ignored untracked files created in the isolated worktree.
    if let Ok(untracked) = run_git_bytes(
        worktree,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    ) {
        for raw_rel in untracked.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let Ok(rel) = std::str::from_utf8(raw_rel) else {
                continue;
            };
            let full = worktree.join(rel);
            let Ok(meta) = fs::symlink_metadata(&full) else {
                continue;
            };
            if meta.is_file() && meta.len() <= MAX_APPLY_FILE_BYTES {
                stat.files_changed += 1;
                if let Ok(bytes) = fs::read(&full) {
                    let lines = if bytes.is_empty() {
                        0
                    } else {
                        bytes.iter().filter(|&&b| b == b'\n').count().max(1)
                    };
                    stat.insertions += lines;
                }
            }
        }
    }

    (resolved_base, stat)
}

fn compute_worktree_unified_diff(
    version: usize,
    worktree: &Path,
    base_head: Option<&str>,
) -> Result<(String, String), String> {
    let base = base_head
        .map(str::to_owned)
        .or_else(|| resolve_head(worktree))
        .unwrap_or_else(|| "HEAD".into());
    let mut diff_text =
        String::from_utf8_lossy(&run_git_bytes(worktree, &["diff", &base])?).into_owned();

    if let Ok(untracked) = run_git_bytes(
        worktree,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    ) {
        for raw_rel in untracked.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let Ok(rel) = std::str::from_utf8(raw_rel) else {
                continue;
            };
            let full = worktree.join(rel);
            if let Ok(content) = fs::read_to_string(&full) {
                if diff_text.len() >= MAX_DIFF_PREVIEW_BYTES {
                    break;
                }
                let line_cnt = content.lines().count();
                diff_text.push_str(&format!(
                    "\ndiff --git a/{rel} b/{rel}\nnew file mode 100644\n--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,{line_cnt} @@\n"
                ));
                for line in content.lines() {
                    diff_text.push('+');
                    diff_text.push_str(line);
                    diff_text.push('\n');
                }
            }
        }
    }

    if diff_text.trim().is_empty() {
        diff_text = format!("Version {version} has no file modifications relative to {base}.");
    } else if diff_text.len() > MAX_DIFF_PREVIEW_BYTES {
        diff_text.truncate(MAX_DIFF_PREVIEW_BYTES);
        diff_text.push_str("\n… [diff truncated at 256 KiB]\n");
    }
    Ok((format!("Version {version} · worktree diff"), diff_text))
}

fn validate_safe_rel_path(rel: &str) -> Result<(), String> {
    if rel.is_empty()
        || rel.len() > 4096
        || rel.contains(['\\', '\0'])
        || rel.chars().any(char::is_control)
    {
        return Err(format!("Unsupported apply path: {rel}"));
    }
    for comp in Path::new(rel).components() {
        let Component::Normal(part) = comp else {
            return Err(format!(
                "Path traversal or non-normal component rejected: {rel}"
            ));
        };
        let lower = part.to_string_lossy().to_lowercase();
        if matches!(
            lower.as_str(),
            ".git" | ".hg" | ".svn" | ".ssh" | ".aws" | ".gnupg" | "id_rsa" | "id_ed25519"
        ) || lower.starts_with(".env")
            || lower.ends_with(".pem")
            || lower.ends_with(".key")
        {
            return Err(format!(
                "Protected path cannot be applied automatically: {rel}"
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileEntryState {
    bytes: Vec<u8>,
    executable: bool,
}

fn read_checkout_file(root: &Path, rel: &str) -> Result<Option<FileEntryState>, String> {
    let full = root.join(rel);
    let meta = match fs::symlink_metadata(&full) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot inspect {rel}: {e}")),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "Symlink paths are unsupported for apply-back: {rel}"
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "Directory/file type mismatch is unsupported for apply-back: {rel}"
        ));
    }
    if meta.len() > MAX_APPLY_FILE_BYTES {
        return Err(format!("{rel} exceeds the 8 MiB per-file apply limit."));
    }
    let bytes = fs::read(&full).map_err(|e| format!("Cannot read {rel}: {e}"))?;
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    Ok(Some(FileEntryState { bytes, executable }))
}

fn write_checkout_file_atomic(
    root: &Path,
    rel: &str,
    state: Option<&FileEntryState>,
) -> Result<(), String> {
    let target = root.join(rel);
    match state {
        None => {
            match fs::symlink_metadata(&target) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(format!("Refusing to delete symlink {rel}"));
                }
                Ok(meta) if meta.is_file() => {
                    fs::remove_file(&target).map_err(|e| format!("Failed removing {rel}: {e}"))?;
                }
                Ok(_) => {
                    return Err(format!("Refusing to remove non-regular file {rel}"));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Cannot inspect {rel}: {e}")),
            }
            Ok(())
        }
        Some(file_state) => {
            let parent = target
                .parent()
                .ok_or_else(|| format!("Invalid parent directory for {rel}"))?;
            // Ensure no ancestor directory is a symlink before creating missing parents.
            let mut cursor = root.to_path_buf();
            for comp in Path::new(rel)
                .parent()
                .into_iter()
                .flat_map(Path::components)
            {
                cursor.push(comp);
                match fs::symlink_metadata(&cursor) {
                    Ok(m) if m.file_type().is_symlink() => {
                        return Err(format!(
                            "Refusing to traverse symlink parent directory for {rel}"
                        ));
                    }
                    Ok(m) if !m.is_dir() => {
                        return Err(format!("Parent path for {rel} is not a directory"));
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        fs::create_dir(&cursor).map_err(|e| {
                            format!("Cannot create parent directory for {rel}: {e}")
                        })?;
                    }
                    Err(e) => return Err(format!("Cannot inspect parent for {rel}: {e}")),
                }
            }

            if let Ok(existing_meta) = fs::symlink_metadata(&target)
                && existing_meta.file_type().is_symlink()
            {
                return Err(format!("Refusing to overwrite symlink at {rel}"));
            }

            let temp_name = format!(".pui-keep-{}.tmp", uuid::Uuid::new_v4());
            let temp_path = parent.join(temp_name);
            let write_res = (|| -> Result<(), String> {
                let mut f = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temp_path)
                    .map_err(|e| format!("Cannot stage {rel}: {e}"))?;
                f.write_all(&file_state.bytes)
                    .map_err(|e| format!("Cannot write {rel}: {e}"))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = if file_state.executable { 0o755 } else { 0o644 };
                    f.set_permissions(fs::Permissions::from_mode(mode))
                        .map_err(|e| format!("Cannot set mode on {rel}: {e}"))?;
                }
                f.sync_all()
                    .map_err(|e| format!("Cannot flush {rel}: {e}"))?;
                fs::rename(&temp_path, &target).map_err(|e| format!("Cannot publish {rel}: {e}"))
            })();
            if write_res.is_err() {
                let _ = fs::remove_file(&temp_path);
            }
            write_res
        }
    }
}

/// Safely applies net changes from `candidate` (relative to `base_head`) back to `original`.
///
/// Guarantees:
/// - Never force-overwrites dirty or staged conflicting files in `original`.
/// - Preserves unrelated dirty/untracked files in `original` untouched.
/// - Never mutates Git's index, commits, merges, or stashes.
/// - Rolls back any written files if an I/O error occurs mid-apply.
pub fn apply_worktree_net_changes(
    original: &Path,
    candidate: &Path,
    base_head: &str,
) -> Result<ApplySummary, String> {
    let orig_canon =
        fs::canonicalize(original).map_err(|e| format!("Invalid workspace path: {e}"))?;
    let cand_canon =
        fs::canonicalize(candidate).map_err(|e| format!("Invalid worktree path: {e}"))?;
    if orig_canon == cand_canon
        || orig_canon.starts_with(&cand_canon)
        || cand_canon.starts_with(&orig_canon)
    {
        return Err(
            "Workspace and candidate worktree must be distinct non-nested checkouts.".into(),
        );
    }
    let head = base_head.trim();
    if !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Missing valid baseline commit hash for worktree comparison.".into());
    }

    let orig_common = String::from_utf8_lossy(&run_git_bytes(
        &orig_canon,
        &["rev-parse", "--git-common-dir"],
    )?)
    .trim()
    .to_owned();
    let cand_common = String::from_utf8_lossy(&run_git_bytes(
        &cand_canon,
        &["rev-parse", "--git-common-dir"],
    )?)
    .trim()
    .to_owned();
    let orig_common_canon = fs::canonicalize(orig_canon.join(orig_common))
        .map_err(|e| format!("Cannot resolve workspace git dir: {e}"))?;
    let cand_common_canon = fs::canonicalize(cand_canon.join(cand_common))
        .map_err(|e| format!("Cannot resolve worktree git dir: {e}"))?;
    if orig_common_canon != cand_common_canon {
        return Err("Candidate worktree does not belong to this Git repository.".into());
    }

    // 1. Collect baseline tree entries at `base_head` (`mode` + `oid` per path).
    let mut base_entries: BTreeMap<String, (bool, String)> = BTreeMap::new();
    let ls_tree = run_git_bytes(&cand_canon, &["ls-tree", "-r", "-z", head])?;
    for row in ls_tree.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let Some(tab) = row.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let header = std::str::from_utf8(&row[..tab]).map_err(|_| "Invalid git tree header")?;
        let rel = std::str::from_utf8(&row[tab + 1..]).map_err(|_| "Non-UTF-8 path in git tree")?;
        validate_safe_rel_path(rel)?;
        let mut parts = header.split_whitespace();
        let mode = parts.next().unwrap_or("100644");
        let _kind = parts.next();
        let oid = parts.next().unwrap_or_default().to_owned();
        if !matches!(mode, "100644" | "100755") {
            continue;
        }
        base_entries.insert(rel.to_owned(), (mode == "100755", oid));
    }

    // 2. Collect all candidate paths (baseline + tracked + untracked non-ignored).
    let mut candidate_paths: BTreeSet<String> = base_entries.keys().cloned().collect();
    for args in [
        &["ls-files", "-z"][..],
        &["ls-files", "--others", "--exclude-standard", "-z"][..],
    ] {
        let raw = run_git_bytes(&cand_canon, args)?;
        for item in raw.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let rel = std::str::from_utf8(item).map_err(|_| "Non-UTF-8 candidate path")?;
            validate_safe_rel_path(rel)?;
            candidate_paths.insert(rel.to_owned());
        }
    }

    // Also collect paths staged in `original`'s index so staged edits are never clobbered.
    let staged_orig_raw = run_git_bytes(&orig_canon, &["diff", "--cached", "--name-only", "-z"])?;
    let staged_in_orig: BTreeSet<String> = staged_orig_raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| std::str::from_utf8(s).ok().map(str::to_owned))
        .collect();

    // 3. Compute exact net operations and verify ZERO conflicts in `original` first!
    struct PlannedOp {
        rel: String,
        before_in_orig: Option<FileEntryState>,
        after_from_cand: Option<FileEntryState>,
        kind: &'static str, // "add" | "modify" | "delete"
    }

    let mut ops: Vec<PlannedOp> = Vec::new();
    let mut conflicts: Vec<String> = Vec::new();

    for rel in &candidate_paths {
        let cand_state = read_checkout_file(&cand_canon, rel)?;
        let base_state: Option<FileEntryState> = if let Some((exec, oid)) = base_entries.get(rel) {
            let bytes = run_git_bytes(&cand_canon, &["cat-file", "-p", oid])?;
            Some(FileEntryState {
                bytes,
                executable: *exec,
            })
        } else {
            None
        };

        if cand_state == base_state {
            // Candidate did not touch `rel`; leave `original` completely alone!
            continue;
        }

        let orig_state = read_checkout_file(&orig_canon, rel)?;
        if staged_in_orig.contains(rel) {
            conflicts.push(format!("{rel} (staged in index)"));
            continue;
        }

        // If `original` already matches `cand_state`, no conflict; otherwise `original`
        // MUST still match `base_state` so we never overwrite local dirty work!
        if orig_state != cand_state && orig_state != base_state {
            conflicts.push(rel.clone());
            continue;
        }

        let kind = match (&base_state, &cand_state) {
            (None, Some(_)) => "add",
            (Some(_), None) => "delete",
            _ => "modify",
        };
        ops.push(PlannedOp {
            rel: rel.clone(),
            before_in_orig: orig_state,
            after_from_cand: cand_state,
            kind,
        });
    }

    if !conflicts.is_empty() {
        let preview: Vec<_> = conflicts.iter().take(5).cloned().collect();
        let extra = if conflicts.len() > 5 {
            format!(" (+{} more)", conflicts.len() - 5)
        } else {
            String::new()
        };
        return Err(format!(
            "Refused to overwrite conflicting local changes in {}: {}{extra}. Commit, stash, or revert those files first — your workspace was not modified.",
            orig_canon.display(),
            preview.join(", ")
        ));
    }

    if ops.is_empty() {
        return Err("Selected version has no net file changes to apply.".into());
    }

    // 4. Execute writes with rollback journal in memory.
    let mut applied: Vec<(String, Option<FileEntryState>)> = Vec::with_capacity(ops.len());
    let mut summary = ApplySummary {
        files_applied: 0,
        added: 0,
        modified: 0,
        deleted: 0,
    };

    for op in ops {
        if let Err(err) =
            write_checkout_file_atomic(&orig_canon, &op.rel, op.after_from_cand.as_ref())
        {
            for (prev_rel, prev_state) in applied.into_iter().rev() {
                let _ = write_checkout_file_atomic(&orig_canon, &prev_rel, prev_state.as_ref());
            }
            return Err(format!(
                "Apply failed on {} ({err}); rolled back previous file writes.",
                op.rel
            ));
        }
        match op.kind {
            "add" => summary.added += 1,
            "delete" => summary.deleted += 1,
            _ => summary.modified += 1,
        }
        summary.files_applied += 1;
        applied.push((op.rel, op.before_in_orig));
    }

    Ok(summary)
}

fn create_attempt_worktree_in(
    cwd: &Path,
    custom_home: Option<&Path>,
    label: &str,
) -> Result<PathBuf, String> {
    let root_bytes = run_git_bytes(cwd, &["rev-parse", "--show-toplevel"]).map_err(|_| {
        "Parallel attempts require a Git repository with a committed HEAD.".to_owned()
    })?;
    let root = PathBuf::from(String::from_utf8_lossy(&root_bytes).trim());
    let home = match custom_home {
        Some(dir) => dir.to_path_buf(),
        None => dirs::data_local_dir()
            .ok_or("Cannot locate local app data")?
            .join("pui/worktrees"),
    };
    fs::create_dir_all(&home).map_err(|_| "Cannot create worktree directory")?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let wt_path = home.join(format!("{label}-{stamp}"));
    let wt_str = wt_path
        .to_str()
        .ok_or("Worktree path must be valid UTF-8")?;
    run_git_bytes(&root, &["worktree", "add", "--detach", wt_str, "HEAD"]).map_err(|_| {
        "Git could not create isolated worktree; original files were not changed".to_owned()
    })?;
    Ok(wt_path)
}

fn remove_unkept_worktrees(parent_cwd: &Path, worktrees: &[PathBuf]) -> Result<usize, String> {
    let mut removed = 0_usize;
    for wt in worktrees {
        if !wt.exists() {
            continue;
        }
        // Only remove linked worktrees (`.git` file, never a primary `.git/` repo directory!).
        let dot_git = wt.join(".git");
        let is_linked = fs::symlink_metadata(&dot_git).is_ok_and(|m| m.is_file());
        if !is_linked {
            continue;
        }
        if let Some(wt_str) = wt.to_str()
            && run_git_bytes(parent_cwd, &["worktree", "remove", "--force", wt_str]).is_ok()
        {
            removed += 1;
        }
    }
    let _ = run_git_bytes(parent_cwd, &["worktree", "prune"]);
    Ok(removed)
}

impl Pui {
    pub(in crate::app) fn parallel_attempts_eligible(&self) -> bool {
        if self.side_chat.rendering
            || !(self.workspace.is_git || self.pending_branch().is_some())
            || self.active_cloud_host().is_some()
        {
            return false;
        }
        let is_root_workspace = self
            .agents
            .nodes
            .get(&self.agents.active)
            .is_none_or(|n| n.parent.is_none() && n.access == "workspace");
        is_root_workspace && (self.new_chat || self.state.ready())
    }

    /// Renders a compact single-pill `1×` / `2×` / `3×` parallel worktree attempts switcher
    /// (clicking cycles 1× → 2× → 3× → 1×; right-click picks a count directly).
    pub(in crate::app) fn parallel_attempts_selector(&mut self, ui: &mut egui::Ui) {
        if !self.parallel_attempts_eligible() {
            return;
        }
        let colors = theme::palette(ui.ctx());
        let selected = self.parallel_attempts.selected_count.clamp(1, 3);
        let enabled = !self.demo && !self.loading_chat;
        let is_multi = selected > 1;
        let label = format!("{selected}×");
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 22.0), Sense::click());
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            for count in [1_usize, 2, 3] {
                d.insert_temp(egui::Id::new(("parallel-attempts-choice", count)), rect);
            }
        });
        if is_multi {
            ui.painter()
                .rect_filled(rect, 6, colors.accent.gamma_multiply(0.18));
            ui.painter().rect_stroke(
                rect,
                6,
                Stroke::new(1.0, colors.accent.gamma_multiply(0.45)),
                egui::StrokeKind::Inside,
            );
        } else if resp.hovered() && enabled {
            ui.painter().rect_filled(rect, 6, colors.hover);
        }
        let fg = if is_multi {
            colors.accent
        } else if enabled {
            if resp.hovered() {
                colors.text
            } else {
                colors.muted
            }
        } else {
            colors.dim
        };
        let font = if is_multi {
            FontId::new(11.5, egui::FontFamily::Name("body-bold".into()))
        } else {
            FontId::proportional(11.5)
        };
        let width = ui
            .painter()
            .layout_no_wrap(label.clone(), font.clone(), fg)
            .size()
            .x;
        composer_toolbar::row_text(
            ui,
            &label,
            egui::Rect::from_center_size(rect.center(), Vec2::new(width + 1.0, rect.height())),
            font,
            fg,
        );
        resp.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                enabled,
                is_multi,
                format!("{selected}x parallel worktree attempts"),
            )
        });
        let resp = if enabled {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            resp
        };
        let resp = resp.on_hover_text(format!(
            "{SELECTOR_TOOLTIP}\nCurrently {selected}× · click to cycle (1× / 2× / 3×)"
        ));
        if resp.clicked() && enabled {
            self.parallel_attempts.selected_count = match selected {
                1 => 2,
                2 => 3,
                _ => 1,
            };
        }
        if enabled {
            resp.context_menu(|ui| {
                theme::menu_controls(ui);
                for count in [1_usize, 2, 3] {
                    let item = if count == 1 {
                        "1× · Single chat".to_owned()
                    } else {
                        format!("{count}× · {count} parallel worktrees")
                    };
                    if ui.selectable_label(selected == count, item).clicked() {
                        self.parallel_attempts.selected_count = count;
                        ui.close();
                    }
                }
            });
        }
    }

    /// Intercepts composer submit when `selected_count > 1` (`2` or `3`) to launch
    /// `N` isolated worktree child sessions bound to the parent chat.
    /// Returns `true` if handled (either launched or blocked with a user-visible message).
    pub(in crate::app) fn try_submit_parallel_attempts(&mut self) -> bool {
        let count = self.parallel_attempts.selected_count.clamp(1, 3);
        if count <= 1 || !self.parallel_attempts_eligible() {
            return false;
        }
        let prompt = self.outgoing_text().trim().to_owned();
        let has_images = !self.draft_images.is_empty();
        if (prompt.is_empty() && !has_images) || prompt.starts_with('/') {
            return false;
        }
        if has_images && !self.draft_images.ready() {
            self.state.error = Some(
                "Wait for attached images to finish preparing before launching parallel worktree attempts. Your draft was kept.".into(),
            );
            return true;
        }
        let attachments = self.draft_images.images();
        let prompt = if prompt.is_empty() {
            "Review the attached image(s) and implement the requested changes.".to_owned()
        } else {
            prompt
        };
        let parent_perm = self.active_permission();
        if parent_perm == settings::PermissionMode::Plan {
            self.state.error = Some(
                "Switch permission mode from Plan (e.g. Manual, Accept edits, or Auto) to run writable worktree attempts. Your draft was kept.".into(),
            );
            return true;
        }

        let parent_id = self.ensure_agent();
        let parent_cwd = self.prefs.cwd.clone();
        if self.prefs.agent_concurrency < count {
            self.prefs.agent_concurrency = count;
        }

        let base_head = resolve_head(&parent_cwd);
        let mut attempts = Vec::with_capacity(count);

        for idx in 0..count {
            let version = idx + 1;
            self.agents.next += 1;
            let child_id = format!("agent-{}", self.agents.next);
            let name = format!("Version {version}");

            let (tx, rx) = mpsc::channel();
            let cwd_for_wt = parent_cwd.clone();
            let label = format!("{child_id}-v{version}");
            let ctx = self.ctx.clone();
            #[cfg(test)]
            let custom_home = self.parallel_attempts.test_worktree_home.clone();
            #[cfg(not(test))]
            let custom_home: Option<PathBuf> = None;

            #[cfg(test)]
            if let Some(ref home) = custom_home {
                let _ = tx.send(create_attempt_worktree_in(&cwd_for_wt, Some(home), &label));
            } else {
                std::thread::spawn(move || {
                    let _ = tx.send(create_attempt_worktree_in(&cwd_for_wt, None, &label));
                    ctx.request_repaint();
                });
            }
            #[cfg(not(test))]
            {
                let _ = custom_home;
                std::thread::spawn(move || {
                    let _ = tx.send(create_attempt_worktree_in(&cwd_for_wt, None, &label));
                    ctx.request_repaint();
                });
            }

            let node = agents::Node {
                factory_owner: None,
                id: child_id.clone(),
                parent: Some(parent_id.clone()),
                name: name.clone(),
                cwd: parent_cwd.clone(),
                path: None,
                access: "worktree".into(),
                permission: Some(parent_perm),
                status: "Preparing worktree".into(),
                last_activity: Some(std::time::SystemTime::now()),
                created: Some(std::time::SystemTime::now()),
                children: Vec::new(),
                stopped: false,
                reported: false,
                needs_report: true,
                settled: false,
                launch: None,
                failure: None,
                result: None,
                report_summary: None,
                task: prompt.clone(),
                depends: Vec::new(),
                setup: Some(rx),
                worktree: None,
                cloud_host: None,
                cloud_repo: None,
                background: false,
                workflow_id: None,
                model: None,
                finished_at: None,
            };

            let mut chat = agents::Chat::default();
            chat.state.session_name = name;
            self.agents.nodes.insert(child_id.clone(), node);
            if !attachments.is_empty() {
                self.agents
                    .task_images
                    .insert(child_id.clone(), attachments.clone());
            }
            if let Some(parent_node) = self.agents.nodes.get_mut(&parent_id) {
                parent_node.children.push(child_id.clone());
            }
            self.agents.parked.insert(child_id.clone(), chat);

            attempts.push(AttemptVersion {
                version,
                agent_id: child_id,
                worktree: None,
                base_head: base_head.clone(),
                stat: DiffShortStat::default(),
                last_polled: None,
                settled_polled: false,
            });
        }

        if self.state.session_name.trim().is_empty() {
            let short: String = prompt
                .lines()
                .next()
                .unwrap_or(&prompt)
                .chars()
                .take(54)
                .collect();
            self.state.session_name = format!("{short} ({count}×)");
            if let Some(node) = self.agents.nodes.get_mut(&parent_id) {
                node.name = self.state.session_name.clone();
            }
        }

        self.parallel_attempts.groups.insert(
            parent_id,
            ParallelAttemptGroup {
                parent_cwd,
                prompt,
                base_head,
                selected_tab: 0,
                attempts,
                kept_version: None,
                discarded_unkept: false,
                last_notice: None,
                last_error: None,
            },
        );

        self.parallel_attempts.selected_count = 1;
        self.new_chat = false;
        self.state.error = None;
        self.draft.clear();
        self.context_chips.clear();
        self.context_chips.clear_quotes();
        self.draft_images.clear();
        self.recall = Default::default();
        self.start_waiting_agents();
        self.ctx.request_repaint();
        true
    }

    pub(in crate::app) fn has_active_parallel_group(&self) -> bool {
        !self.agents.active.is_empty()
            && self
                .parallel_attempts
                .groups
                .contains_key(&self.agents.active)
    }

    pub(in crate::app) fn poll_parallel_attempts(&mut self) {
        // 1. Sync worktree paths from `agents.nodes` and drain completed diff-stat polls.
        let stat_keys: Vec<String> = self
            .parallel_attempts
            .stat_in_flight
            .keys()
            .cloned()
            .collect();
        let mut finished_stats = Vec::new();
        for child_id in stat_keys {
            if let Some(res) = self
                .parallel_attempts
                .stat_in_flight
                .get(&child_id)
                .and_then(|rx| rx.try_recv().ok())
            {
                self.parallel_attempts.stat_in_flight.remove(&child_id);
                finished_stats.push((child_id, res));
            }
        }
        for (child_id, (resolved_base, stat)) in finished_stats {
            for group in self.parallel_attempts.groups.values_mut() {
                if group.base_head.is_none() && resolved_base.is_some() {
                    group.base_head = resolved_base.clone();
                }
                if let Some(attempt) = group.attempts.iter_mut().find(|a| a.agent_id == child_id) {
                    if attempt.base_head.is_none() {
                        attempt.base_head = resolved_base.clone();
                    }
                    attempt.stat = stat.clone();
                    attempt.last_polled = Some(Instant::now());
                }
            }
        }

        // 2. Schedule off-thread `git diff --shortstat` refreshes for active/newly-settled attempts.
        let mut to_poll: Vec<(String, PathBuf, Option<String>, bool)> = Vec::new();
        for group in self.parallel_attempts.groups.values_mut() {
            for attempt in &mut group.attempts {
                if attempt.worktree.is_none()
                    && let Some(wt) = self
                        .agents
                        .nodes
                        .get(&attempt.agent_id)
                        .and_then(|n| n.worktree.clone())
                {
                    attempt.worktree = Some(wt);
                }
                let Some(wt) = attempt.worktree.clone() else {
                    continue;
                };
                if self
                    .parallel_attempts
                    .stat_in_flight
                    .contains_key(&attempt.agent_id)
                {
                    continue;
                }
                let is_settled = self
                    .agents
                    .nodes
                    .get(&attempt.agent_id)
                    .is_some_and(|n| n.settled || n.stopped || n.failure.is_some());
                let due = if is_settled {
                    !attempt.settled_polled
                } else {
                    attempt
                        .last_polled
                        .is_none_or(|t| t.elapsed() >= STAT_POLL_INTERVAL)
                };
                if due && !self.demo {
                    if is_settled {
                        attempt.settled_polled = true;
                    }
                    to_poll.push((
                        attempt.agent_id.clone(),
                        wt,
                        attempt
                            .base_head
                            .clone()
                            .or_else(|| group.base_head.clone()),
                        is_settled,
                    ));
                }
            }
        }

        for (child_id, wt, base_head, _settled) in to_poll.into_iter().take(3) {
            if cfg!(test) {
                let (resolved, stat) = compute_worktree_diff_stat(&wt, base_head.as_deref());
                for group in self.parallel_attempts.groups.values_mut() {
                    if let Some(a) = group.attempts.iter_mut().find(|a| a.agent_id == child_id) {
                        if a.base_head.is_none() {
                            a.base_head = resolved.clone();
                        }
                        a.stat = stat.clone();
                        a.last_polled = Some(Instant::now());
                    }
                }
            } else {
                let (tx, rx) = mpsc::channel();
                let ctx = self.ctx.clone();
                self.parallel_attempts.stat_in_flight.insert(child_id, rx);
                std::thread::spawn(move || {
                    let _ = tx.send(compute_worktree_diff_stat(&wt, base_head.as_deref()));
                    ctx.request_repaint();
                });
            }
        }

        // 3. Drain completed "Inspect diff" read.
        if let Some(diff_res) = self
            .parallel_attempts
            .diff_in_flight
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        {
            self.parallel_attempts.diff_in_flight = None;
            match diff_res {
                Ok((title, text)) => {
                    self.open_diff_review((title, text).into(), false);
                }
                Err(err) => {
                    self.state.notice = Some(err);
                }
            }
        }

        // 4. Drain completed "Keep Version N" apply-back.
        let apply_done = self
            .parallel_attempts
            .apply_in_flight
            .as_ref()
            .and_then(|(_, _, rx)| match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Apply worker ended unexpectedly.".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(outcome) = apply_done
            && let Some((parent_id, version, _)) = self.parallel_attempts.apply_in_flight.take()
        {
            self.finish_keep_version(&parent_id, version, outcome);
        }

        // 5. Drain completed "Discard unkept" cleanup.
        let discard_done = self
            .parallel_attempts
            .discard_in_flight
            .as_ref()
            .and_then(|(_, rx)| match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Worktree cleanup worker ended unexpectedly.".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(outcome) = discard_done
            && let Some((parent_id, _)) = self.parallel_attempts.discard_in_flight.take()
            && let Some(group) = self.parallel_attempts.groups.get_mut(&parent_id)
        {
            match outcome {
                Ok(removed) => {
                    group.discarded_unkept = true;
                    group.last_error = None;
                    group.last_notice =
                        Some(format!("Discarded {removed} unkept attempt worktree(s)."));
                }
                Err(err) => {
                    group.last_error = Some(err);
                }
            }
        }
    }

    fn finish_keep_version(
        &mut self,
        parent_id: &str,
        version: usize,
        outcome: Result<ApplySummary, String>,
    ) {
        if let Some(group) = self.parallel_attempts.groups.get_mut(parent_id) {
            match outcome {
                Ok(summary) => {
                    group.kept_version = Some(version);
                    group.last_error = None;
                    let msg = format!(
                        "Kept Version {version} — applied {} file(s) ({} added, {} modified, {} deleted) to {}.",
                        summary.files_applied,
                        summary.added,
                        summary.modified,
                        summary.deleted,
                        group.parent_cwd.display()
                    );
                    group.last_notice = Some(msg.clone());
                    if self.agents.active == parent_id {
                        self.state.notice = Some(msg);
                    }
                    self.changes.invalidate();
                    self.refresh_workspace();
                }
                Err(err) => {
                    group.last_error = Some(err);
                }
            }
        }
    }

    pub(in crate::app) fn parallel_attempts_confirmation(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.parallel_attempts.confirm.clone() else {
            self.parallel_attempts.confirm_rendered_pass = None;
            return;
        };
        let pass = ctx.cumulative_pass_nr();
        if self.parallel_attempts.confirm_rendered_pass == Some(pass) {
            return;
        }
        self.parallel_attempts.confirm_rendered_pass = Some(pass);

        match pending {
            PendingAttemptConfirm::Keep {
                parent_id,
                version,
                agent_id: _,
                parent_cwd,
                worktree,
                base_head,
                stat,
            } => {
                let title = format!("Keep Version {version}?");
                let confirm_btn = format!("Keep Version {version}");
                let note_text = format!(
                    "Changes: {}\nSource worktree: {}\nTarget workspace: {}\n\nApplies Version {version}'s net file changes directly to your workspace without staging, committing, or merging. Any dirty conflicting file in your workspace aborts safely before modifying files.",
                    stat.summary_label(),
                    worktree.display(),
                    parent_cwd.display(),
                );
                let choice = confirmations::Dialog::new(
                    "parallel-attempts-keep-confirm",
                    &title,
                    "Apply this isolated worktree version's net changes to your project folder.",
                    "Cancel",
                    &confirm_btn,
                )
                .destructive(false)
                .width(430.0)
                .show(ctx, |ui| {
                    confirmations::note(ui, &note_text);
                });

                match choice {
                    Some(confirmations::Choice::Confirm) => {
                        self.parallel_attempts.confirm = None;
                        if cfg!(test) {
                            let res =
                                apply_worktree_net_changes(&parent_cwd, &worktree, &base_head);
                            self.finish_keep_version(&parent_id, version, res);
                        } else {
                            let (tx, rx) = mpsc::channel();
                            let ctx = self.ctx.clone();
                            self.parallel_attempts.apply_in_flight = Some((parent_id, version, rx));
                            std::thread::spawn(move || {
                                let _ = tx.send(apply_worktree_net_changes(
                                    &parent_cwd,
                                    &worktree,
                                    &base_head,
                                ));
                                ctx.request_repaint();
                            });
                        }
                    }
                    Some(confirmations::Choice::Cancel) => {
                        self.parallel_attempts.confirm = None;
                    }
                    None => {}
                }
            }
            PendingAttemptConfirm::DiscardUnkept {
                parent_id,
                kept_version,
                targets,
                parent_cwd,
            } => {
                let count = targets.len();
                let confirm_btn = format!(
                    "Discard {count} worktree{}",
                    if count == 1 { "" } else { "s" }
                );
                let list: Vec<String> = targets
                    .iter()
                    .map(|(v, _, wt)| {
                        let path_label = wt
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "(no worktree)".into());
                        format!("• Version {v} · {path_label}")
                    })
                    .collect();
                let kept_note = match kept_version {
                    Some(k) => format!(
                        "Version {k} and your main workspace ({}) remain intact.",
                        parent_cwd.display()
                    ),
                    None => format!(
                        "No version has been applied; your main workspace ({}) remains untouched.",
                        parent_cwd.display()
                    ),
                };
                let note_text = format!("{}\n\n{kept_note}", list.join("\n"));

                let choice = confirmations::Dialog::new(
                    "parallel-attempts-discard-confirm",
                    "Discard unkept attempt worktrees?",
                    "Stop these unkept attempt sessions and permanently remove their isolated worktree checkouts.",
                    "Cancel",
                    &confirm_btn,
                )
                .destructive(true)
                .width(440.0)
                .show(ctx, |ui| {
                    confirmations::note(ui, &note_text);
                });

                match choice {
                    Some(confirmations::Choice::Confirm) => {
                        self.parallel_attempts.confirm = None;
                        let mut wt_paths = Vec::new();
                        for (_, agent_id, wt) in &targets {
                            self.stop_agent_tree(agent_id);
                            if let Some(p) = wt {
                                wt_paths.push(p.clone());
                            }
                        }
                        if cfg!(test) {
                            let res = remove_unkept_worktrees(&parent_cwd, &wt_paths);
                            if let Some(group) = self.parallel_attempts.groups.get_mut(&parent_id) {
                                match res {
                                    Ok(removed) => {
                                        group.discarded_unkept = true;
                                        group.last_error = None;
                                        group.last_notice = Some(format!(
                                            "Discarded {removed} unkept attempt worktree(s)."
                                        ));
                                    }
                                    Err(err) => group.last_error = Some(err),
                                }
                            }
                        } else {
                            let (tx, rx) = mpsc::channel();
                            let ctx = self.ctx.clone();
                            self.parallel_attempts.discard_in_flight = Some((parent_id, rx));
                            std::thread::spawn(move || {
                                let _ = tx.send(remove_unkept_worktrees(&parent_cwd, &wt_paths));
                                ctx.request_repaint();
                            });
                        }
                    }
                    Some(confirmations::Choice::Cancel) => {
                        self.parallel_attempts.confirm = None;
                    }
                    None => {}
                }
            }
        }
    }

    /// Renders the Best-of-N Parallel Attempts comparison card in the parent chat.
    pub(in crate::app) fn parallel_attempts_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
        if self.side_chat.rendering || self.agents.active.is_empty() {
            return;
        }
        let active_id = self.agents.active.clone();
        let Some(group) = self.parallel_attempts.groups.get(&active_id).cloned() else {
            return;
        };
        if group.attempts.is_empty() {
            return;
        }

        let colors = theme::palette(ctx);
        let mut action = CardAction::None;
        let apply_busy = self.parallel_attempts.apply_in_flight.is_some();
        let discard_busy = self.parallel_attempts.discard_in_flight.is_some();

        let running_count = group
            .attempts
            .iter()
            .filter(|a| {
                self.agents
                    .nodes
                    .get(&a.agent_id)
                    .is_some_and(|n| !n.stopped && !n.settled && n.failure.is_none())
            })
            .count();

        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0, colors.border))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;

                // Header row: Parallel attempts badge + prompt + overall status / dismiss
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    icons::inline(ui, Icon::Branch, colors.accent);
                    ui.label(
                        RichText::new(format!(
                            "Parallel worktree attempts · {}×",
                            group.attempts.len()
                        ))
                        .size(12.0)
                        .strong()
                        .color(colors.text),
                    );
                    let (badge_txt, badge_fg, badge_bg) = if let Some(k) = group.kept_version {
                        (
                            format!("Kept Version {k}"),
                            colors.green,
                            colors.green.gamma_multiply(0.14),
                        )
                    } else if running_count > 0 {
                        (
                            format!("{running_count} running"),
                            colors.accent,
                            colors.accent_bg,
                        )
                    } else {
                        ("Ready to compare".to_owned(), colors.muted, colors.hover)
                    };
                    let _ = theme::badge_custom(
                        ui,
                        &badge_txt,
                        badge_fg,
                        badge_bg,
                        badge_fg.gamma_multiply(0.22),
                    );

                    if running_count == 0
                        && (group.kept_version.is_some() || group.discarded_unkept)
                    {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icons::button(ui, Icon::Close, "Hide comparison card").clicked() {
                                action = CardAction::DismissCard;
                            }
                        });
                    }
                });

                let prompt_preview: String = group
                    .prompt
                    .lines()
                    .next()
                    .unwrap_or(&group.prompt)
                    .chars()
                    .take(120)
                    .collect();
                ui.add(
                    egui::Label::new(RichText::new(prompt_preview).size(11.5).color(colors.muted))
                        .wrap(),
                );

                // Version 1 | Version 2 | Version 3 tabs
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (idx, attempt) in group.attempts.iter().enumerate() {
                        let is_selected = group.selected_tab == idx;
                        let is_kept = group.kept_version == Some(attempt.version);
                        let (status_color, _status_txt) =
                            self.attempt_live_status(&attempt.agent_id, colors);
                        let tab_label = if is_kept {
                            format!(
                                "✓ Version {}  ({})",
                                attempt.version,
                                attempt.stat.compact_badge()
                            )
                        } else {
                            format!(
                                "Version {}  ({})",
                                attempt.version,
                                attempt.stat.compact_badge()
                            )
                        };
                        let tab_fill = if is_selected {
                            colors.accent_bg
                        } else {
                            colors.bg
                        };
                        let tab_stroke = if is_selected {
                            colors.accent
                        } else {
                            colors.border
                        };
                        let resp = egui::Frame::new()
                            .fill(tab_fill)
                            .stroke(Stroke::new(1.0, tab_stroke))
                            .corner_radius(7)
                            .inner_margin(egui::Margin::symmetric(9, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let (dot_r, _) =
                                        ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                                    ui.painter()
                                        .circle_filled(dot_r.center(), 3.0, status_color);
                                    ui.label(RichText::new(&tab_label).size(11.5).color(
                                        if is_selected {
                                            colors.text
                                        } else {
                                            colors.muted
                                        },
                                    ));
                                });
                            })
                            .response;
                        let click_resp = ui
                            .interact(
                                resp.rect,
                                ui.id().with(("attempt-tab", attempt.version)),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        click_resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::Button,
                                true,
                                is_selected,
                                format!("Version {}", attempt.version),
                            )
                        });
                        if click_resp.clicked() {
                            action = CardAction::SelectTab(idx);
                        }
                    }
                });

                // Selected Version detail panel
                let sel_idx = group.selected_tab.min(group.attempts.len() - 1);
                let attempt = &group.attempts[sel_idx];
                let (_, status_text) = self.attempt_live_status(&attempt.agent_id, colors);
                let snippet = self.attempt_output_snippet(&attempt.agent_id);
                let is_settled = self
                    .agents
                    .nodes
                    .get(&attempt.agent_id)
                    .is_some_and(|n| n.settled || n.stopped || n.failure.is_some());
                let wt_available = attempt.worktree.as_ref().is_some_and(|p| p.is_dir());

                egui::Frame::new()
                    .fill(colors.bg)
                    .stroke(Stroke::new(1.0, colors.border.gamma_multiply(0.7)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(
                                RichText::new(&status_text)
                                    .size(11.5)
                                    .strong()
                                    .color(colors.text),
                            );
                            ui.label(RichText::new("·").size(11.5).color(colors.dim));
                            ui.label(
                                RichText::new(attempt.stat.summary_label())
                                    .size(11.5)
                                    .color(if attempt.stat.files_changed > 0 {
                                        colors.green
                                    } else {
                                        colors.muted
                                    }),
                            );
                        });
                        if !snippet.is_empty() {
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(snippet).size(11.5).color(colors.muted),
                                )
                                .wrap(),
                            );
                        }

                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let keep_label = if group.kept_version == Some(attempt.version) {
                                format!("Kept Version {}", attempt.version)
                            } else if apply_busy {
                                "Applying…".to_owned()
                            } else {
                                format!("Keep Version {}", attempt.version)
                            };
                            let can_keep = !self.demo
                                && !apply_busy
                                && !discard_busy
                                && group.kept_version.is_none()
                                && is_settled
                                && wt_available
                                && !attempt.stat.is_empty();
                            if prompt_ui::button(
                                ui,
                                &keep_label,
                                prompt_ui::Button::Primary,
                                can_keep,
                            )
                            .clicked()
                            {
                                action = CardAction::RequestKeep(sel_idx);
                            }

                            if prompt_ui::button(
                                ui,
                                "Inspect diff",
                                prompt_ui::Button::Secondary,
                                wt_available && !self.demo,
                            )
                            .clicked()
                                && let Some(wt) = &attempt.worktree
                            {
                                action = CardAction::InspectDiff {
                                    version: attempt.version,
                                    worktree: wt.clone(),
                                    base_head: attempt
                                        .base_head
                                        .clone()
                                        .or_else(|| group.base_head.clone()),
                                };
                            }

                            if prompt_ui::button(
                                ui,
                                "Open session",
                                prompt_ui::Button::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                action = CardAction::OpenSession(attempt.agent_id.clone());
                            }

                            if split_view::split_view_supported(ctx)
                                && prompt_ui::button(
                                    ui,
                                    "Open in split",
                                    prompt_ui::Button::Secondary,
                                    true,
                                )
                                .clicked()
                            {
                                action = CardAction::OpenSplit(attempt.agent_id.clone());
                            }

                            if !group.discarded_unkept {
                                let has_unkept = group
                                    .attempts
                                    .iter()
                                    .any(|a| group.kept_version != Some(a.version));
                                if prompt_ui::button(
                                    ui,
                                    "Discard unkept",
                                    prompt_ui::Button::Secondary,
                                    !self.demo && !apply_busy && !discard_busy && has_unkept,
                                )
                                .clicked()
                                {
                                    action = CardAction::RequestDiscardUnkept;
                                }
                            }
                        });
                    });

                if let Some(notice) = &group.last_notice {
                    prompt_ui::note(ui, notice);
                }
                if let Some(err) = &group.last_error {
                    egui::Frame::new()
                        .fill(colors.error_bg)
                        .stroke(Stroke::new(1.0, colors.red.gamma_multiply(0.5)))
                        .corner_radius(7)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(err).size(11.0).color(colors.red))
                                    .wrap(),
                            );
                        });
                }
            });

        self.apply_parallel_card_action(&active_id, action);
        self.parallel_attempts_confirmation(ctx);
    }

    fn attempt_live_status(&self, agent_id: &str, colors: &theme::Palette) -> (Color32, String) {
        let Some(node) = self.agents.nodes.get(agent_id) else {
            return (colors.dim, "Unavailable".into());
        };
        if let Some(err) = &node.failure {
            return (colors.red, format!("Failed: {err}"));
        }
        if node.setup_pending() {
            return (colors.accent, "Preparing worktree…".into());
        }
        if let Some(chat) = self.agents.parked.get(agent_id) {
            if !chat.state.dialogs.is_empty() {
                return (colors.amber, "Waiting for approval".into());
            }
            if !chat.state.ready() {
                return (colors.accent, "Working…".into());
            }
        }
        if node.stopped {
            return (colors.dim, "Stopped".into());
        }
        if node.settled {
            return (colors.green, "Finished".into());
        }
        (node.color(colors), node.status.clone())
    }

    fn attempt_output_snippet(&self, agent_id: &str) -> String {
        if let Some(node) = self.agents.nodes.get(agent_id)
            && let Some(res) = &node.result
            && !res.trim().is_empty()
        {
            let flat: String = res.split_whitespace().collect::<Vec<_>>().join(" ");
            return truncate_preview(&flat, 180);
        }
        if let Some(chat) = self.agents.parked.get(agent_id)
            && let Some(msg) = chat
                .state
                .messages
                .iter()
                .rev()
                .find(|m| m.role == "assistant")
        {
            if !msg.text.trim().is_empty() {
                let flat: String = msg.text.split_whitespace().collect::<Vec<_>>().join(" ");
                return truncate_preview(&flat, 180);
            }
            if let Some(tool) = msg.tools.last() {
                return format!("Tool: {}", tool.name);
            }
        }
        String::new()
    }

    fn apply_parallel_card_action(&mut self, parent_id: &str, action: CardAction) {
        match action {
            CardAction::None => {}
            CardAction::SelectTab(idx) => {
                if let Some(group) = self.parallel_attempts.groups.get_mut(parent_id) {
                    group.selected_tab = idx.min(group.attempts.len().saturating_sub(1));
                }
            }
            CardAction::OpenSession(agent_id) => {
                self.view_agent(&agent_id);
            }
            CardAction::OpenSplit(agent_id) => {
                self.open_agent_in_split(&agent_id);
            }
            CardAction::InspectDiff {
                version,
                worktree,
                base_head,
            } => {
                if cfg!(test) {
                    if let Ok((title, diff)) =
                        compute_worktree_unified_diff(version, &worktree, base_head.as_deref())
                    {
                        self.open_diff_review((title, diff).into(), false);
                    }
                } else {
                    let (tx, rx) = mpsc::channel();
                    let ctx = self.ctx.clone();
                    self.parallel_attempts.diff_in_flight = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(compute_worktree_unified_diff(
                            version,
                            &worktree,
                            base_head.as_deref(),
                        ));
                        ctx.request_repaint();
                    });
                }
            }
            CardAction::RequestKeep(idx) => {
                let Some(group) = self.parallel_attempts.groups.get(parent_id) else {
                    return;
                };
                let Some(attempt) = group.attempts.get(idx) else {
                    return;
                };
                let Some(worktree) = attempt.worktree.clone() else {
                    return;
                };
                let base_head = attempt
                    .base_head
                    .clone()
                    .or_else(|| group.base_head.clone())
                    .or_else(|| resolve_head(&worktree));
                let Some(base_head) = base_head else {
                    if let Some(g) = self.parallel_attempts.groups.get_mut(parent_id) {
                        g.last_error =
                            Some("Cannot resolve baseline commit for this worktree.".into());
                    }
                    return;
                };
                self.parallel_attempts.confirm = Some(PendingAttemptConfirm::Keep {
                    parent_id: parent_id.to_owned(),
                    version: attempt.version,
                    agent_id: attempt.agent_id.clone(),
                    parent_cwd: group.parent_cwd.clone(),
                    worktree,
                    base_head,
                    stat: attempt.stat.clone(),
                });
            }
            CardAction::RequestDiscardUnkept => {
                let Some(group) = self.parallel_attempts.groups.get(parent_id) else {
                    return;
                };
                let targets: Vec<_> = group
                    .attempts
                    .iter()
                    .filter(|a| group.kept_version != Some(a.version))
                    .map(|a| (a.version, a.agent_id.clone(), a.worktree.clone()))
                    .collect();
                if targets.is_empty() {
                    return;
                }
                self.parallel_attempts.confirm = Some(PendingAttemptConfirm::DiscardUnkept {
                    parent_id: parent_id.to_owned(),
                    kept_version: group.kept_version,
                    targets,
                    parent_cwd: group.parent_cwd.clone(),
                });
            }
            CardAction::DismissCard => {
                self.parallel_attempts.groups.remove(parent_id);
            }
        }
    }
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_run(cwd: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git command");
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn parses_git_shortstat_variants_accurately() {
        assert_eq!(
            parse_git_shortstat(" 3 files changed, 42 insertions(+), 11 deletions(-)\n"),
            DiffShortStat {
                files_changed: 3,
                insertions: 42,
                deletions: 11
            }
        );
        assert_eq!(
            parse_git_shortstat(" 1 file changed, 7 insertions(+)"),
            DiffShortStat {
                files_changed: 1,
                insertions: 7,
                deletions: 0
            }
        );
        assert_eq!(
            parse_git_shortstat(" 2 files changed, 5 deletions(-)"),
            DiffShortStat {
                files_changed: 2,
                insertions: 0,
                deletions: 5
            }
        );
        assert_eq!(parse_git_shortstat(""), DiffShortStat::default());
    }

    #[test]
    fn parallel_attempts_spawns_isolated_worktrees_blocks_dirty_conflicts_and_applies_cleanly() {
        let base = std::env::temp_dir().join(format!("pui-best-of-n-{}", uuid::Uuid::new_v4()));
        let repo = base.join("project");
        let wt_home = base.join("worktrees");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&wt_home).unwrap();

        git_run(&repo, &["init", "-b", "main"]);
        fs::write(
            repo.join("src_main.rs"),
            "fn main() { println!(\"v0\"); }\n",
        )
        .unwrap();
        fs::write(repo.join("obsolete.txt"), "remove me\n").unwrap();
        fs::write(repo.join("unrelated.txt"), "keep local\n").unwrap();
        git_run(&repo, &["add", "."]);
        git_run(&repo, &["commit", "-m", "initial"]);

        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.connected = true;
        app.client = Some(rpc::Client::stub());
        app.ultracode_ready = true;
        app.prefs.cwd = repo.clone();
        app.workspace.root = repo.clone();
        app.workspace.is_git = true;
        app.prefs.settings.permission = settings::PermissionMode::Auto;
        app.parallel_attempts.test_worktree_home = Some(wt_home.clone());

        // Select 3× and submit a prompt -> spawns 3 isolated worktree child sessions.
        app.parallel_attempts.selected_count = 3;
        app.draft = "Optimize parser and remove obsolete.txt".into();
        assert!(app.try_submit_parallel_attempts());
        assert_eq!(app.parallel_attempts.selected_count, 1);
        assert!(app.draft.is_empty());

        let parent_id = app.agents.active.clone();
        app.poll_parallel_attempts();

        let group = app.parallel_attempts.groups[&parent_id].clone();
        assert_eq!(group.attempts.len(), 3);
        for attempt in &group.attempts {
            let node = &app.agents.nodes[&attempt.agent_id];
            assert_eq!(node.access, "worktree");
            assert!(node.worktree.as_ref().unwrap().exists());
        }

        // Simulate Version 2 modifying `src_main.rs`, deleting `obsolete.txt`, and adding `new_mod.rs`.
        let v2_id = group.attempts[1].agent_id.clone();
        let v2_wt = app.agents.nodes[&v2_id].worktree.clone().unwrap();
        fs::write(
            v2_wt.join("src_main.rs"),
            "fn main() {\n    println!(\"v2 fast\");\n}\n",
        )
        .unwrap();
        fs::remove_file(v2_wt.join("obsolete.txt")).unwrap();
        fs::write(v2_wt.join("new_mod.rs"), "pub const FAST: bool = true;\n").unwrap();
        if let Some(node) = app.agents.nodes.get_mut(&v2_id) {
            node.settled = true;
            node.status = "Idle".into();
            node.result = Some("Implemented zero-copy parser in v2.".into());
        }

        // Refresh stats: Version 2 should report 3 changed files!
        app.poll_parallel_attempts();
        let v2_stat = &app.parallel_attempts.groups[&parent_id].attempts[1].stat;
        assert_eq!(v2_stat.files_changed, 3);
        assert!(v2_stat.insertions >= 3);
        assert_eq!(v2_stat.deletions, 2);

        // Make an UNRELATED dirty edit AND a CONFLICTING dirty edit in the parent repo.
        fs::write(repo.join("unrelated.txt"), "user local unrelated edit\n").unwrap();
        fs::write(repo.join("src_main.rs"), "user conflicting dirty edit\n").unwrap();

        let base_head = app.parallel_attempts.groups[&parent_id]
            .base_head
            .clone()
            .unwrap();
        let conflict_err = apply_worktree_net_changes(&repo, &v2_wt, &base_head).unwrap_err();
        assert!(conflict_err.contains("src_main.rs"));
        assert_eq!(
            fs::read_to_string(repo.join("src_main.rs")).unwrap(),
            "user conflicting dirty edit\n",
            "dirty conflicting file must NEVER be overwritten"
        );
        assert!(repo.join("obsolete.txt").exists());
        assert!(!repo.join("new_mod.rs").exists());

        // Restore `src_main.rs` to clean baseline while keeping `unrelated.txt` dirty!
        fs::write(
            repo.join("src_main.rs"),
            "fn main() { println!(\"v0\"); }\n",
        )
        .unwrap();

        // Request Keep Version 2 -> opens confirmation dialog first, does not apply until confirmed.
        app.apply_parallel_card_action(&parent_id, CardAction::RequestKeep(1));
        assert!(app.parallel_attempts.confirming());
        assert_eq!(
            fs::read_to_string(repo.join("src_main.rs")).unwrap(),
            "fn main() { println!(\"v0\"); }\n"
        );

        // Confirm via apply_worktree_net_changes / finish_keep_version:
        let summary = apply_worktree_net_changes(&repo, &v2_wt, &base_head).unwrap();
        app.parallel_attempts.confirm = None;
        app.finish_keep_version(&parent_id, 2, Ok(summary));

        assert_eq!(
            app.parallel_attempts.groups[&parent_id].kept_version,
            Some(2)
        );
        assert_eq!(
            fs::read_to_string(repo.join("src_main.rs")).unwrap(),
            "fn main() {\n    println!(\"v2 fast\");\n}\n"
        );
        assert!(!repo.join("obsolete.txt").exists());
        assert_eq!(
            fs::read_to_string(repo.join("new_mod.rs")).unwrap(),
            "pub const FAST: bool = true;\n"
        );
        // Unrelated dirty file in parent was preserved!
        assert_eq!(
            fs::read_to_string(repo.join("unrelated.txt")).unwrap(),
            "user local unrelated edit\n"
        );

        // Discard unkept removes Version 1 and Version 3 worktrees while keeping Version 2 & parent.
        let v1_wt = app.agents.nodes[&group.attempts[0].agent_id]
            .worktree
            .clone()
            .unwrap();
        let v3_wt = app.agents.nodes[&group.attempts[2].agent_id]
            .worktree
            .clone()
            .unwrap();
        let removed = remove_unkept_worktrees(&repo, &[v1_wt.clone(), v3_wt.clone()]).unwrap();
        assert_eq!(removed, 2);
        assert!(!v1_wt.exists());
        assert!(!v3_wt.exists());
        assert!(v2_wt.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn selector_and_comparison_card_render_cleanly_in_light_dark_and_narrow_widths() {
        for mode in [theme::Theme::Dark, theme::Theme::Light] {
            for width in [420.0_f32, 1180.0_f32] {
                let ctx = egui::Context::default();
                theme::install(&ctx);
                mode.apply(&ctx);
                let mut app = Pui::new(
                    &eframe::CreationContext::_new_kittest(ctx.clone()),
                    Options {
                        demo: true,
                        theme: Some(mode),
                        ..Default::default()
                    },
                );
                app.demo = false;
                app.connected = true;
                app.client = Some(rpc::Client::stub());
                app.workspace.is_git = true;
                let parent_id = app.ensure_agent();

                app.parallel_attempts.groups.insert(
                    parent_id.clone(),
                    ParallelAttemptGroup {
                        parent_cwd: PathBuf::from("/tmp/fixture"),
                        prompt: "Build responsive layout".into(),
                        base_head: Some("a".repeat(40)),
                        selected_tab: 0,
                        attempts: vec![
                            AttemptVersion {
                                version: 1,
                                agent_id: parent_id.clone(),
                                worktree: None,
                                base_head: None,
                                stat: DiffShortStat {
                                    files_changed: 2,
                                    insertions: 18,
                                    deletions: 4,
                                },
                                last_polled: None,
                                settled_polled: true,
                            },
                            AttemptVersion {
                                version: 2,
                                agent_id: parent_id.clone(),
                                worktree: None,
                                base_head: None,
                                stat: DiffShortStat::default(),
                                last_polled: None,
                                settled_polled: false,
                            },
                        ],
                        kept_version: None,
                        discarded_unkept: false,
                        last_notice: None,
                        last_error: None,
                    },
                );

                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(width, 760.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            app.parallel_attempts_selector(ui);
                            app.parallel_attempts_card(ui, ctx);
                        });
                    },
                );
                assert!(!out.shapes.is_empty());
                for count in [1_usize, 2, 3] {
                    let rect = ctx
                        .data(|d| {
                            d.get_temp::<egui::Rect>(egui::Id::new((
                                "parallel-attempts-choice",
                                count,
                            )))
                        })
                        .expect("selector pill");
                    assert!(ctx.screen_rect().contains_rect(rect));
                }
            }
        }
    }

    #[test]
    fn plan_mode_and_demo_guard_parallel_attempts_and_dialog_escape_cancels_safely() {
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.connected = true;
        app.client = Some(rpc::Client::stub());
        app.workspace.is_git = true;
        app.prefs.settings.permission = settings::PermissionMode::Plan;
        app.parallel_attempts.selected_count = 2;
        app.draft = "Try two versions".into();

        // Plan mode refuses writable worktrees and preserves user draft!
        assert!(app.try_submit_parallel_attempts());
        assert_eq!(app.draft, "Try two versions");
        assert!(
            app.state
                .error
                .as_deref()
                .is_some_and(|e| e.contains("Plan"))
        );

        // Escape on Keep Version confirmation cancels cleanly without applying.
        let parent_id = app.ensure_agent();
        app.parallel_attempts.confirm = Some(PendingAttemptConfirm::Keep {
            parent_id,
            version: 2,
            agent_id: "agent-99".into(),
            parent_cwd: PathBuf::from("/tmp/orig"),
            worktree: PathBuf::from("/tmp/cand"),
            base_head: "a".repeat(40),
            stat: DiffShortStat {
                files_changed: 1,
                insertions: 5,
                deletions: 1,
            },
        });
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(900.0, 700.0),
                )),
                ..Default::default()
            },
            |ctx| app.parallel_attempts_confirmation(ctx),
        );
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(900.0, 700.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| app.parallel_attempts_confirmation(ctx),
        );
        assert!(!app.parallel_attempts.confirming());
    }
}
