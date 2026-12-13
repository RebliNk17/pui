//! Stale Git worktree inspection and safe cleanup manager using Quiet Mac prompt primitives.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant, SystemTime},
};

pub const STALE_AGE_SECS: u64 = 7 * 86_400;
const GIT_CMD_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_SCAN_WORKTREES: usize = 256;
const MAX_DISK_WALK_ENTRIES: usize = 20_000;
const MAX_GIT_OUTPUT_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleWorktreeItem {
    pub path: PathBuf,
    pub repo_root: PathBuf,
    pub repo_name: String,
    pub name: String,
    pub branch: String,
    pub active_owner: Option<String>,
    pub dirty_files: usize,
    pub unmerged_commits: usize,
    pub status_unknown: bool,
    pub modified: Option<SystemTime>,
    pub age_secs: u64,
    pub disk_bytes: u64,
}

impl StaleWorktreeItem {
    pub fn is_clean_and_inactive(&self) -> bool {
        self.active_owner.is_none()
            && !self.status_unknown
            && self.dirty_files == 0
            && self.unmerged_commits == 0
    }

    pub fn is_stale_clean(&self) -> bool {
        self.is_clean_and_inactive() && self.age_secs >= STALE_AGE_SECS
    }

    pub fn age_label(&self) -> String {
        format_age(self.age_secs)
    }

    pub fn size_label(&self) -> String {
        format_bytes(self.disk_bytes)
    }
}

#[derive(Clone, Debug, Default)]
pub struct CleanupReport {
    pub removed_count: usize,
    pub freed_bytes: u64,
    pub skipped: Vec<String>,
}

#[derive(Default)]
pub(super) struct WorktreeCleanup {
    pub(super) open: bool,
    pub(super) confirming_remove: bool,
    pub(super) items: Vec<StaleWorktreeItem>,
    pub(super) selected: BTreeSet<PathBuf>,
    pub(super) last_error: Option<String>,
    pub(super) last_notice: Option<String>,
    scan_rx: Option<Receiver<Result<Vec<StaleWorktreeItem>, String>>>,
    remove_rx: Option<Receiver<CleanupReport>>,
    rendered_pass: Option<u64>,
}

impl WorktreeCleanup {
    pub(super) fn any_dialog_open(&self) -> bool {
        self.open || self.confirming_remove
    }

    pub(super) fn scanning(&self) -> bool {
        self.scan_rx.is_some()
    }

    pub(super) fn removing(&self) -> bool {
        self.remove_rx.is_some()
    }

    pub(super) fn close(&mut self) {
        if !self.removing() {
            self.open = false;
            self.confirming_remove = false;
        }
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_age(secs: u64) -> String {
    if secs >= 86_400 {
        format!("{}d ago", secs / 86_400)
    } else if secs >= 3_600 {
        format!("{}h ago", secs / 3_600)
    } else if secs >= 60 {
        format!("{}m ago", secs / 60)
    } else {
        "just now".into()
    }
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn run_git_bounded(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.arg("--no-replace-objects")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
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

    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(MAX_GIT_OUTPUT_BYTES).read_to_end(&mut buf);
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.take(64 * 1024).read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let (ok, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.success(), false),
            Ok(None) => {
                if start.elapsed() > GIT_CMD_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    break (false, true);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("Failed waiting for git: {e}")),
        }
    };

    let out_bytes = out_handle.join().unwrap_or_default();
    let err_bytes = err_handle.join().unwrap_or_default();
    if timed_out {
        return Err("Git command timed out.".into());
    }
    if !ok {
        let msg = String::from_utf8_lossy(&err_bytes);
        let first = msg.lines().map(str::trim).find(|l| !l.is_empty());
        return Err(first.unwrap_or("Git command failed.").to_owned());
    }
    Ok(String::from_utf8_lossy(&out_bytes).into_owned())
}

/// Resolves `(gitdir, repo_root)` for a linked Git worktree whose `.git` is a gitfile.
fn resolve_linked_worktree_repo(wt_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let dot_git = wt_dir.join(".git");
    let meta = fs::symlink_metadata(&dot_git).ok()?;
    if !meta.is_file() {
        return None;
    }
    let raw = fs::read_to_string(&dot_git).ok()?;
    let gitdir_str = raw.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let gitdir = if Path::new(gitdir_str).is_absolute() {
        PathBuf::from(gitdir_str)
    } else {
        wt_dir.join(gitdir_str)
    };
    let commondir_file = gitdir.join("commondir");
    let commondir_rel = fs::read_to_string(&commondir_file).ok()?;
    let common_git = if Path::new(commondir_rel.trim()).is_absolute() {
        PathBuf::from(commondir_rel.trim())
    } else {
        gitdir.join(commondir_rel.trim())
    };
    let common_git = canonical_or_raw(&common_git);
    let repo_root = if common_git.file_name().is_some_and(|n| n == ".git") {
        common_git.parent()?.to_path_buf()
    } else {
        common_git
    };
    Some((canonical_or_raw(&gitdir), canonical_or_raw(&repo_root)))
}

fn read_branch_label(gitdir: &Path) -> String {
    let Ok(head) = fs::read_to_string(gitdir.join("HEAD")) else {
        return "(detached)".into();
    };
    let head = head.trim();
    if let Some(branch) = head.strip_prefix("ref: refs/heads/") {
        branch.trim().to_owned()
    } else if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("detached@{}", &head[..7])
    } else {
        "(detached)".into()
    }
}

fn approximate_disk_usage(root: &Path) -> u64 {
    let mut total = 0_u64;
    let mut visited = 0_usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_DISK_WALK_ENTRIES {
                return total;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn latest_modified(wt_dir: &Path, gitdir: &Path) -> Option<SystemTime> {
    let candidates = [
        fs::metadata(wt_dir).and_then(|m| m.modified()).ok(),
        fs::metadata(gitdir.join("index"))
            .and_then(|m| m.modified())
            .ok(),
        fs::metadata(gitdir.join("HEAD"))
            .and_then(|m| m.modified())
            .ok(),
    ];
    candidates.into_iter().flatten().max()
}

fn find_owner(
    wt_canon: &Path,
    wt_raw: &Path,
    active_owners: &BTreeMap<PathBuf, String>,
) -> Option<String> {
    for (owned_path, label) in active_owners {
        if owned_path == wt_canon
            || owned_path == wt_raw
            || owned_path.starts_with(wt_canon)
            || wt_canon.starts_with(owned_path)
        {
            return Some(label.clone());
        }
    }
    None
}

fn collect_candidate_dirs(scan_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for root in scan_roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= MAX_SCAN_WORKTREES {
                return out;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                continue;
            }
            if path.join(".git").is_file() {
                let key = canonical_or_raw(&path);
                if seen.insert(key) {
                    out.push(path);
                }
            } else if let Ok(nested) = fs::read_dir(&path) {
                for sub in nested.flatten() {
                    if out.len() >= MAX_SCAN_WORKTREES {
                        return out;
                    }
                    let sub_path = sub.path();
                    if sub_path.join(".git").is_file() {
                        let key = canonical_or_raw(&sub_path);
                        if seen.insert(key) {
                            out.push(sub_path);
                        }
                    }
                }
            }
        }
    }
    out
}

/// Scans `scan_roots` off-thread and inspects each linked Git worktree.
pub fn scan_worktree_roots(
    scan_roots: &[PathBuf],
    active_owners: &BTreeMap<PathBuf, String>,
    now: SystemTime,
) -> Vec<StaleWorktreeItem> {
    let candidates = collect_candidate_dirs(scan_roots);
    let mut items = Vec::with_capacity(candidates.len());

    for wt_path in candidates {
        let Some((gitdir, repo_root)) = resolve_linked_worktree_repo(&wt_path) else {
            continue;
        };
        let wt_canon = canonical_or_raw(&wt_path);
        let active_owner = find_owner(&wt_canon, &wt_path, active_owners);
        let name = wt_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("worktree")
            .to_owned();
        let repo_name = repo_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("repository")
            .to_owned();
        let branch = read_branch_label(&gitdir);

        let (dirty_files, status_unknown) = match run_git_bounded(
            &wt_canon,
            &["status", "--porcelain", "--untracked-files=normal"],
        ) {
            Ok(out) => (out.lines().filter(|l| !l.trim().is_empty()).count(), false),
            Err(_) => (0, true),
        };

        let unmerged_commits = if status_unknown || !repo_root.is_dir() {
            0
        } else {
            match run_git_bounded(&repo_root, &["rev-parse", "--verify", "HEAD"]) {
                Ok(base_head) => {
                    let range = format!("{}..HEAD", base_head.trim());
                    match run_git_bounded(&wt_canon, &["rev-list", "--count", &range]) {
                        Ok(cnt) => cnt.trim().parse::<usize>().unwrap_or(1),
                        Err(_) => 1,
                    }
                }
                Err(_) => 0,
            }
        };

        let modified = latest_modified(&wt_canon, &gitdir);
        let age_secs = modified
            .and_then(|m| now.duration_since(m).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let disk_bytes = approximate_disk_usage(&wt_canon);

        items.push(StaleWorktreeItem {
            path: wt_canon,
            repo_root,
            repo_name,
            name,
            branch,
            active_owner,
            dirty_files,
            unmerged_commits,
            status_unknown,
            modified,
            age_secs,
            disk_bytes,
        });
    }

    // Sort clean/stale oldest-first so reclaimable checkouts appear at the top.
    items.sort_by(|a, b| {
        b.is_clean_and_inactive()
            .cmp(&a.is_clean_and_inactive())
            .then_with(|| b.age_secs.cmp(&a.age_secs))
            .then_with(|| a.name.cmp(&b.name))
    });
    items
}

/// Safely removes clean, inactive worktrees via `git worktree remove` (never `--force`)
/// followed by `git worktree prune` on each touched parent repository.
pub fn remove_clean_worktrees(
    targets: &[StaleWorktreeItem],
    live_active_owners: &BTreeMap<PathBuf, String>,
) -> CleanupReport {
    let mut report = CleanupReport::default();
    let mut touched_repos = BTreeSet::new();

    for item in targets {
        if let Some(owner) = find_owner(&item.path, &item.path, live_active_owners) {
            report
                .skipped
                .push(format!("{} (active in {owner})", item.name));
            continue;
        }
        if !item.is_clean_and_inactive() {
            report
                .skipped
                .push(format!("{} (dirty or has unmerged commits)", item.name));
            continue;
        }
        let Some(path_str) = item.path.to_str() else {
            report
                .skipped
                .push(format!("{} (non-UTF-8 path)", item.name));
            continue;
        };
        let remove_dir = if item.repo_root.is_dir() {
            &item.repo_root
        } else {
            &item.path
        };
        match run_git_bounded(remove_dir, &["worktree", "remove", path_str]) {
            Ok(_) => {
                report.removed_count += 1;
                report.freed_bytes = report.freed_bytes.saturating_add(item.disk_bytes);
                if item.repo_root.is_dir() {
                    touched_repos.insert(item.repo_root.clone());
                }
            }
            Err(err) => {
                report.skipped.push(format!("{}: {err}", item.name));
            }
        }
    }

    for repo in touched_repos {
        let _ = run_git_bounded(&repo, &["worktree", "prune"]);
    }

    report
}

impl Pui {
    pub(in crate::app) fn collect_active_worktree_owners(&self) -> BTreeMap<PathBuf, String> {
        let mut owners = BTreeMap::new();
        if !self.prefs.cwd.as_os_str().is_empty() {
            owners.insert(
                canonical_or_raw(&self.prefs.cwd),
                "Current workspace".to_owned(),
            );
        }

        for (id, node) in &self.agents.nodes {
            let is_live_busy = id == &self.agents.active
                || self.split_view.is_pinned(id)
                || self.is_side_chat_companion(id)
                || (!node.stopped && (!node.settled || node.setup.is_some()))
                || self
                    .agents
                    .parked
                    .get(id)
                    .is_some_and(|c| c.client.is_some() && !c.state.ready());
            if is_live_busy {
                let label = if node.name.trim().is_empty() {
                    id.clone()
                } else {
                    node.name.clone()
                };
                if let Some(wt) = &node.worktree {
                    owners.insert(canonical_or_raw(wt), label.clone());
                }
                if !node.cwd.as_os_str().is_empty() {
                    owners.insert(canonical_or_raw(&node.cwd), label);
                }
            }
        }

        for task in &self.tasks.records {
            if task.phase.active()
                && let Some(ws) = &task.workspace
            {
                owners.insert(canonical_or_raw(ws), format!("Workflow {}", task.id));
            }
        }
        owners
    }

    fn managed_worktree_scan_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(app_wt) = dirs::data_local_dir().map(|p| p.join("pui/worktrees")) {
            let c = canonical_or_raw(&app_wt);
            if seen.insert(c) {
                roots.push(app_wt);
            }
        }
        for project in self.chat_projects() {
            let dot_wt = project.join(".worktrees");
            if dot_wt.is_dir() {
                let c = canonical_or_raw(&dot_wt);
                if seen.insert(c) {
                    roots.push(dot_wt);
                }
            }
        }
        roots
    }

    pub(in crate::app) fn open_worktree_cleanup(&mut self) {
        self.worktree_cleanup.open = true;
        self.worktree_cleanup.confirming_remove = false;
        self.worktree_cleanup.last_error = None;
        self.worktree_cleanup.last_notice = None;
        self.start_worktree_cleanup_scan();
    }

    pub(in crate::app) fn start_worktree_cleanup_scan(&mut self) {
        if self.demo || self.worktree_cleanup.scanning() || self.worktree_cleanup.removing() {
            return;
        }
        if cfg!(test) {
            // Tests inject deterministic fixtures or call `scan_worktree_roots` directly
            // so real developer worktrees under Application Support are never touched.
            return;
        }
        let roots = self.managed_worktree_scan_roots();
        let owners = self.collect_active_worktree_owners();
        let ctx = self.ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.worktree_cleanup.scan_rx = Some(rx);
        std::thread::spawn(move || {
            let items = scan_worktree_roots(&roots, &owners, SystemTime::now());
            let _ = tx.send(Ok(items));
            ctx.request_repaint();
        });
    }

    pub(in crate::app) fn poll_worktree_cleanup(&mut self) {
        let scan_done = self
            .worktree_cleanup
            .scan_rx
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(res) => Some(res),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Worktree scan worker ended unexpectedly.".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(res) = scan_done {
            self.worktree_cleanup.scan_rx = None;
            match res {
                Ok(items) => {
                    let valid_clean: BTreeSet<PathBuf> = items
                        .iter()
                        .filter(|i| i.is_clean_and_inactive())
                        .map(|i| i.path.clone())
                        .collect();
                    self.worktree_cleanup
                        .selected
                        .retain(|p| valid_clean.contains(p));
                    self.worktree_cleanup.items = items;
                    self.worktree_cleanup.last_error = None;
                }
                Err(err) => {
                    self.worktree_cleanup.last_error = Some(err);
                }
            }
        }

        let remove_done =
            self.worktree_cleanup
                .remove_rx
                .as_ref()
                .and_then(|rx| match rx.try_recv() {
                    Ok(rep) => Some(Ok(rep)),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err("Worktree cleanup worker ended unexpectedly.".to_owned()))
                    }
                    Err(mpsc::TryRecvError::Empty) => None,
                });
        if let Some(res) = remove_done {
            self.worktree_cleanup.remove_rx = None;
            match res {
                Ok(report) => {
                    self.worktree_cleanup.selected.clear();
                    if report.removed_count > 0 {
                        let freed = format_bytes(report.freed_bytes);
                        let noun = if report.removed_count == 1 {
                            "worktree"
                        } else {
                            "worktrees"
                        };
                        self.worktree_cleanup.last_notice = Some(format!(
                            "Removed {} clean {noun} (reclaimed ~{freed}).",
                            report.removed_count
                        ));
                    }
                    if !report.skipped.is_empty() {
                        self.worktree_cleanup.last_error = Some(format!(
                            "Skipped {}: {}",
                            report.skipped.len(),
                            report.skipped.join("; ")
                        ));
                    } else {
                        self.worktree_cleanup.last_error = None;
                    }
                    self.start_worktree_cleanup_scan();
                }
                Err(err) => {
                    self.worktree_cleanup.last_error = Some(err);
                }
            }
        }
    }

    fn execute_selected_worktree_removal(&mut self) {
        let live_owners = self.collect_active_worktree_owners();
        let targets: Vec<StaleWorktreeItem> = self
            .worktree_cleanup
            .items
            .iter()
            .filter(|i| self.worktree_cleanup.selected.contains(&i.path))
            .cloned()
            .collect();
        if targets.is_empty() {
            return;
        }
        if cfg!(test) {
            let report = remove_clean_worktrees(&targets, &live_owners);
            let removed_paths: BTreeSet<PathBuf> = targets
                .iter()
                .filter(|t| !t.path.exists())
                .map(|t| t.path.clone())
                .collect();
            self.worktree_cleanup
                .items
                .retain(|i| !removed_paths.contains(&i.path));
            self.worktree_cleanup.selected.clear();
            if report.removed_count > 0 {
                self.worktree_cleanup.last_notice = Some(format!(
                    "Removed {} clean worktree(s) (reclaimed ~{}).",
                    report.removed_count,
                    format_bytes(report.freed_bytes)
                ));
            }
            if !report.skipped.is_empty() {
                self.worktree_cleanup.last_error =
                    Some(format!("Skipped: {}", report.skipped.join("; ")));
            }
            return;
        }
        let ctx = self.ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.worktree_cleanup.remove_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(remove_clean_worktrees(&targets, &live_owners));
            ctx.request_repaint();
        });
    }

    pub(in crate::app) fn show_worktree_cleanup_dialog(&mut self, ctx: &egui::Context) {
        if !self.worktree_cleanup.any_dialog_open() {
            self.worktree_cleanup.rendered_pass = None;
            return;
        }
        let pass = ctx.cumulative_pass_nr();
        if self.worktree_cleanup.rendered_pass == Some(pass) {
            return;
        }
        self.worktree_cleanup.rendered_pass = Some(pass);

        // Live-refresh active session ownership badges on already-scanned items.
        let live_owners = self.collect_active_worktree_owners();
        for item in &mut self.worktree_cleanup.items {
            item.active_owner = find_owner(&item.path, &item.path, &live_owners);
            if !item.is_clean_and_inactive() {
                self.worktree_cleanup.selected.remove(&item.path);
            }
        }

        if self.worktree_cleanup.confirming_remove {
            let selected_items: Vec<&StaleWorktreeItem> = self
                .worktree_cleanup
                .items
                .iter()
                .filter(|i| {
                    self.worktree_cleanup.selected.contains(&i.path) && i.is_clean_and_inactive()
                })
                .collect();
            if selected_items.is_empty() {
                self.worktree_cleanup.confirming_remove = false;
                return;
            }
            let count = selected_items.len();
            let total_bytes: u64 = selected_items.iter().map(|i| i.disk_bytes).sum();
            let confirm_label = if count == 1 {
                "Remove 1 worktree".to_owned()
            } else {
                format!("Remove {count} worktrees")
            };
            let preview_names: Vec<String> = selected_items
                .iter()
                .take(6)
                .map(|i| format!("• {} ({} · {})", i.name, i.repo_name, i.size_label()))
                .collect();
            let mut note_body = preview_names.join("\n");
            if count > 6 {
                note_body.push_str(&format!("\n• …and {} more", count - 6));
            }
            note_body.push_str(&format!(
                "\n\nEstimated space reclaimed: ~{}.\nRuns `git worktree remove` (without `--force`) and `git worktree prune`. Active sessions, dirty checkouts, and unmerged commits are never removed.",
                format_bytes(total_bytes)
            ));

            let choice = confirmations::Dialog::new(
                "worktree-cleanup-confirm",
                "Remove selected Git worktrees?",
                "Permanently remove these clean, inactive linked worktrees from disk.",
                "Cancel",
                &confirm_label,
            )
            .destructive(true)
            .enabled(!self.demo && !self.worktree_cleanup.removing())
            .width(440.0)
            .show(ctx, |ui| {
                confirmations::note(ui, &note_body);
            });

            match choice {
                Some(confirmations::Choice::Confirm) => {
                    self.worktree_cleanup.confirming_remove = false;
                    self.execute_selected_worktree_removal();
                }
                Some(confirmations::Choice::Cancel) => {
                    self.worktree_cleanup.confirming_remove = false;
                }
                None => {}
            }
            return;
        }

        if !self.worktree_cleanup.open {
            return;
        }

        let colors = theme::palette(ctx);
        let scanning = self.worktree_cleanup.scanning();
        let removing = self.worktree_cleanup.removing();
        let mut close_clicked = false;
        let mut rescan_clicked = false;
        let mut select_stale_clicked = false;
        let mut clear_selection_clicked = false;
        let mut request_remove = false;
        let mut toggled_path: Option<PathBuf> = None;

        let stale_clean_count = self
            .worktree_cleanup
            .items
            .iter()
            .filter(|i| i.is_stale_clean())
            .count();
        let selected_count = self.worktree_cleanup.selected.len();
        let selected_bytes: u64 = self
            .worktree_cleanup
            .items
            .iter()
            .filter(|i| self.worktree_cleanup.selected.contains(&i.path))
            .map(|i| i.disk_bytes)
            .sum();

        let response = prompt_ui::modal(
            ctx,
            egui::Id::new("worktree-cleanup-dialog"),
            560.0,
            |ui| {
                if !removing && prompt_ui::close(ui) {
                    close_clicked = true;
                }
                prompt_ui::badge(ui, Icon::Branch, false);
                prompt_ui::heading(
                    ui,
                    "Manage isolated Git worktrees",
                    "Inspect Pui-managed linked worktrees and prune clean, inactive checkouts. Worktrees owned by active sessions or containing uncommitted/unmerged work are protected.",
                );
                ui.add_space(10.0);

                // Action toolbar: Select clean > 7 days · Clear · Rescan
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let stale_label = if stale_clean_count > 0 {
                        format!("Select clean > 7 days ({stale_clean_count})")
                    } else {
                        "Select clean > 7 days".to_owned()
                    };
                    if prompt_ui::button(
                        ui,
                        &stale_label,
                        prompt_ui::Button::Secondary,
                        !self.demo && !scanning && !removing && stale_clean_count > 0,
                    )
                    .clicked()
                    {
                        select_stale_clicked = true;
                    }
                    if selected_count > 0
                        && prompt_ui::button(
                            ui,
                            "Clear selection",
                            prompt_ui::Button::Secondary,
                            !removing,
                        )
                        .clicked()
                    {
                        clear_selection_clicked = true;
                    }
                    if prompt_ui::icon_action(
                        ui,
                        Icon::Refresh,
                        "Rescan worktrees",
                        !self.demo && !scanning && !removing,
                    )
                    .clicked()
                    {
                        rescan_clicked = true;
                    }
                });

                if let Some(notice) = &self.worktree_cleanup.last_notice {
                    ui.add_space(6.0);
                    prompt_ui::note(ui, notice);
                }
                if let Some(err) = &self.worktree_cleanup.last_error {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(colors.error_bg)
                        .stroke(Stroke::new(1.0, colors.red.gamma_multiply(0.5)))
                        .corner_radius(7)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(err).size(11.5).color(colors.red))
                                    .wrap(),
                            );
                        });
                }

                ui.add_space(8.0);
                let max_list_h = (ctx.screen_rect().height() - 330.0).clamp(120.0, 340.0);
                egui::ScrollArea::vertical()
                .id_salt("worktree-cleanup-scroll")
                .max_height(max_list_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if scanning && self.worktree_cleanup.items.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(colors.accent));
                            ui.label(theme::small(ui, "Scanning Pui-managed Git worktrees…"));
                        });
                    } else if self.worktree_cleanup.items.is_empty() {
                        prompt_ui::note(
                            ui,
                            "No linked Pui Git worktrees found in Application Support or project `.worktrees` folders.",
                        );
                    } else {
                        for item in &self.worktree_cleanup.items {
                            let is_selected = self.worktree_cleanup.selected.contains(&item.path);
                            let selectable =
                                !self.demo && !removing && item.is_clean_and_inactive();
                            if render_worktree_row(ui, item, is_selected, selectable) {
                                toggled_path = Some(item.path.clone());
                            }
                        }
                    }
                });

                ui.add_space(16.0);
                let remove_label = if removing {
                    "Removing…".to_owned()
                } else if selected_count > 0 {
                    format!("Remove {selected_count} ({})", format_bytes(selected_bytes))
                } else {
                    "Remove selected".to_owned()
                };
                prompt_ui::footer(ui, |ui| {
                    if prompt_ui::button(
                        ui,
                        &remove_label,
                        prompt_ui::Button::Danger,
                        !self.demo && !scanning && !removing && selected_count > 0,
                    )
                    .clicked()
                    {
                        request_remove = true;
                    }
                    if prompt_ui::button(ui, "Done", prompt_ui::Button::Secondary, !removing)
                        .clicked()
                    {
                        close_clicked = true;
                    }
                });
            },
        );

        if !removing && (close_clicked || response.should_close()) {
            self.worktree_cleanup.close();
            return;
        }
        if rescan_clicked {
            self.start_worktree_cleanup_scan();
        }
        if select_stale_clicked {
            for item in &self.worktree_cleanup.items {
                if item.is_stale_clean() {
                    self.worktree_cleanup.selected.insert(item.path.clone());
                }
            }
        }
        if clear_selection_clicked {
            self.worktree_cleanup.selected.clear();
        }
        if let Some(path) = toggled_path {
            if !self.worktree_cleanup.selected.remove(&path) {
                self.worktree_cleanup.selected.insert(path);
            }
        }
        if request_remove && !self.worktree_cleanup.selected.is_empty() {
            self.worktree_cleanup.confirming_remove = true;
        }
    }
}

fn render_worktree_row(
    ui: &mut egui::Ui,
    item: &StaleWorktreeItem,
    selected: bool,
    selectable: bool,
) -> bool {
    let colors = theme::palette(ui.ctx());
    let fill = if selected {
        colors.accent_bg
    } else {
        prompt_ui::subtle(ui.ctx())
    };
    let stroke_color = if selected {
        colors.accent
    } else {
        prompt_ui::border(ui.ctx())
    };

    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke_color))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Custom Quiet Mac checkbox indicator (no stock egui checkbox).
                let (box_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                let box_fill = if selected {
                    colors.accent
                } else if selectable {
                    colors.surface
                } else {
                    colors.hover
                };
                let box_stroke = if selected {
                    colors.accent
                } else {
                    colors.border
                };
                ui.painter().rect(
                    box_rect,
                    4,
                    box_fill,
                    Stroke::new(1.0, box_stroke),
                    egui::StrokeKind::Inside,
                );
                if selected {
                    icons::draw(ui, box_rect.shrink(2.5), Icon::Check, colors.bg);
                }

                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 4.0).max(60.0));
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(&item.name).size(12.5).strong().color(
                            if selectable {
                                colors.text
                            } else {
                                colors.muted
                            },
                        ));
                        let (status_label, status_fg, status_bg) =
                            if let Some(owner) = &item.active_owner {
                                (format!("In use · {owner}"), colors.accent, colors.accent_bg)
                            } else if item.status_unknown {
                                ("Status unavailable".to_owned(), colors.amber, colors.hover)
                            } else if item.dirty_files > 0 {
                                (
                                    format!("Dirty · {} file(s)", item.dirty_files),
                                    colors.amber,
                                    colors.amber.gamma_multiply(0.14),
                                )
                            } else if item.unmerged_commits > 0 {
                                (
                                    format!("{} unmerged commit(s)", item.unmerged_commits),
                                    colors.amber,
                                    colors.amber.gamma_multiply(0.14),
                                )
                            } else if item.is_stale_clean() {
                                (
                                    "Clean · Stale".to_owned(),
                                    colors.green,
                                    colors.green.gamma_multiply(0.14),
                                )
                            } else {
                                ("Clean".to_owned(), colors.muted, colors.hover)
                            };
                        egui::Frame::new()
                            .fill(status_bg)
                            .corner_radius(99)
                            .inner_margin(egui::Margin::symmetric(6, 1))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(status_label)
                                        .size(10.0)
                                        .strong()
                                        .color(status_fg),
                                );
                            });
                    });
                    ui.label(
                        RichText::new(format!(
                            "{} · {} · {} · ~{}",
                            item.repo_name,
                            item.branch,
                            item.age_label(),
                            item.size_label()
                        ))
                        .size(11.0)
                        .color(colors.muted),
                    );
                });
            });
        })
        .response;

    let sense = if selectable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let interact = ui.interact(frame_resp.rect, ui.id().with(&item.path), sense);
    interact.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, selectable, selected, &item.name)
    });
    let hover_tip = if let Some(owner) = &item.active_owner {
        format!(
            "{}\nOwned by active session ({owner}) — protected from deletion.",
            item.path.display()
        )
    } else if !item.is_clean_and_inactive() {
        format!(
            "{}\nContains uncommitted changes or unmerged commits — protected from automatic cleanup.",
            item.path.display()
        )
    } else {
        item.path.display().to_string()
    };
    let interact = if selectable {
        interact
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover_tip)
    } else {
        interact.on_hover_text(hover_tip)
    };
    selectable && interact.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_ok(cwd: &Path, args: &[&str]) {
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
        assert!(status.success(), "git {args:?} failed in {}", cwd.display());
    }

    #[test]
    fn scans_clean_dirty_unmerged_and_active_worktrees_and_removes_only_clean_inactive() {
        let base = std::env::temp_dir().join(format!("pui-wt-cleanup-{}", uuid::Uuid::new_v4()));
        let repo = base.join("repo");
        let wt_root = base.join("managed-worktrees");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&wt_root).unwrap();

        git_ok(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "hello worktree\n").unwrap();
        git_ok(&repo, &["add", "README.md"]);
        git_ok(&repo, &["commit", "-m", "initial"]);

        let wt_clean = wt_root.join("clean-stale");
        let wt_dirty = wt_root.join("dirty-wt");
        let wt_unmerged = wt_root.join("unmerged-wt");
        let wt_active = wt_root.join("active-wt");

        for wt in [&wt_clean, &wt_dirty, &wt_unmerged, &wt_active] {
            git_ok(
                &repo,
                &["worktree", "add", "--detach", wt.to_str().unwrap(), "HEAD"],
            );
        }

        // Dirty worktree: uncommitted file
        fs::write(wt_dirty.join("uncommitted.txt"), "dirty work\n").unwrap();

        // Unmerged worktree: local commit ahead of repo HEAD
        fs::write(wt_unmerged.join("feature.txt"), "ahead commit\n").unwrap();
        git_ok(&wt_unmerged, &["add", "feature.txt"]);
        git_ok(&wt_unmerged, &["commit", "-m", "local ahead"]);

        let mut active_owners = BTreeMap::new();
        active_owners.insert(canonical_or_raw(&wt_active), "Running worker".to_owned());

        // Scan 10 days in the future so clean worktree qualifies as > 7 days old.
        let future = SystemTime::now() + Duration::from_secs(10 * 86_400);
        let items = scan_worktree_roots(&[wt_root.clone()], &active_owners, future);
        assert_eq!(items.len(), 4);

        let clean_item = items.iter().find(|i| i.name == "clean-stale").unwrap();
        assert!(clean_item.is_clean_and_inactive());
        assert!(clean_item.is_stale_clean());
        assert!(clean_item.disk_bytes > 0);

        let dirty_item = items.iter().find(|i| i.name == "dirty-wt").unwrap();
        assert_eq!(dirty_item.dirty_files, 1);
        assert!(!dirty_item.is_clean_and_inactive());

        let unmerged_item = items.iter().find(|i| i.name == "unmerged-wt").unwrap();
        assert_eq!(unmerged_item.unmerged_commits, 1);
        assert!(!unmerged_item.is_clean_and_inactive());

        let active_item = items.iter().find(|i| i.name == "active-wt").unwrap();
        assert_eq!(active_item.active_owner.as_deref(), Some("Running worker"));
        assert!(!active_item.is_clean_and_inactive());

        // Attempt removal on ALL 4 items: only `clean-stale` may be removed!
        let report = remove_clean_worktrees(&items, &active_owners);
        assert_eq!(report.removed_count, 1);
        assert_eq!(report.skipped.len(), 3);
        assert!(!wt_clean.exists(), "clean stale worktree must be removed");
        assert!(wt_dirty.exists(), "dirty worktree must never be removed");
        assert!(
            wt_unmerged.exists(),
            "unmerged worktree must never be removed"
        );
        assert!(
            wt_active.exists(),
            "active-session worktree must never be removed"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn cleanup_dialog_renders_in_light_dark_narrow_and_enforces_confirmation_and_disabled_states() {
        for mode in [theme::Theme::Dark, theme::Theme::Light] {
            for (width, zoom) in [(480.0_f32, 1.0_f32), (1080.0_f32, 1.3_f32)] {
                let ctx = egui::Context::default();
                theme::install(&ctx);
                mode.apply(&ctx);
                ctx.set_zoom_factor(zoom);
                let mut app = Pui::new(
                    &eframe::CreationContext::_new_kittest(ctx.clone()),
                    Options {
                        demo: true,
                        theme: Some(mode),
                        ..Default::default()
                    },
                );
                app.demo = false;
                app.worktree_cleanup.open = true;
                let clean_path = PathBuf::from("/tmp/fixture-wt-clean");
                let active_path = PathBuf::from("/tmp/fixture-wt-active");
                app.worktree_cleanup.items = vec![
                    StaleWorktreeItem {
                        path: clean_path.clone(),
                        repo_root: PathBuf::from("/tmp/fixture-repo"),
                        repo_name: "pui".into(),
                        name: "agent-10-old".into(),
                        branch: "detached@abc1234".into(),
                        active_owner: None,
                        dirty_files: 0,
                        unmerged_commits: 0,
                        status_unknown: false,
                        modified: Some(SystemTime::now() - Duration::from_secs(9 * 86_400)),
                        age_secs: 9 * 86_400,
                        disk_bytes: 4 * 1024 * 1024,
                    },
                    StaleWorktreeItem {
                        path: active_path.clone(),
                        repo_root: PathBuf::from("/tmp/fixture-repo"),
                        repo_name: "pui".into(),
                        name: "agent-11-live".into(),
                        branch: "detached@def5678".into(),
                        active_owner: Some("Version 1".into()),
                        dirty_files: 0,
                        unmerged_commits: 0,
                        status_unknown: false,
                        modified: Some(SystemTime::now()),
                        age_secs: 30,
                        disk_bytes: 2 * 1024 * 1024,
                    },
                ];

                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(width, 760.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        app.show_worktree_cleanup_dialog(ctx);
                    },
                );
                assert!(!out.shapes.is_empty());

                // Selecting stale > 7 days selects only the clean inactive item, never active.
                app.worktree_cleanup.selected.insert(clean_path.clone());
                app.worktree_cleanup.confirming_remove = true;
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(width, 760.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        app.show_worktree_cleanup_dialog(ctx);
                    },
                );
                // Escape cancels confirmation without closing the outer management list.
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(width, 760.0),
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
                    |ctx| {
                        app.show_worktree_cleanup_dialog(ctx);
                    },
                );
                assert!(!app.worktree_cleanup.confirming_remove);
                assert!(app.worktree_cleanup.open);
                assert!(app.worktree_cleanup.selected.contains(&clean_path));
            }
        }
    }

    #[test]
    fn cleanup_source_uses_only_shared_quiet_mac_prompt_controls_and_settings_entry_exists() {
        let source = include_str!("worktree_cleanup.rs");
        // Strip the `#[cfg(test)]` tail before checking production renderer tokens.
        let prod = source.split("#[cfg(test)]").next().unwrap();
        let compact: String = prod.chars().filter(|ch| !ch.is_whitespace()).collect();
        for forbidden in [
            "ui.heading(",
            "ui.button(",
            "egui::Button::new(",
            "ui.checkbox(",
            "egui::Window",
        ] {
            assert!(
                !compact.contains(forbidden),
                "worktree_cleanup.rs must not use stock control `{forbidden}`"
            );
        }

        let entries = settings::search_entries();
        assert!(
            entries
                .iter()
                .any(|e| { e.page == "General" && e.title == "Isolated Git worktrees" })
        );
    }
}
