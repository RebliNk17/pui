//! Session Teleport — packages an active chat's `.jsonl` transcript, Git branch,
//! remote URL, and bounded uncommitted diff patch (`<= 2 MiB`) for 1-click transfer
//! between Local Pui Desktop, Pui Cloud Daemon, or a portable `.pui-teleport.json` bundle.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_PATCH_BYTES: usize = 2 * 1024 * 1024;
const MAX_TRANSCRIPT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TeleportBundle {
    pub version: u32,
    pub created_at: u64,
    pub title: String,
    pub source_host: String,
    pub repo_name: String,
    #[serde(default)]
    pub remote_url: Option<String>,
    pub branch: String,
    #[serde(default)]
    pub head_commit: Option<String>,
    pub diff_files_count: usize,
    pub diff_patch: String,
    pub patch_truncated: bool,
    pub transcript_jsonl: String,
    pub message_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct TeleportPreview {
    pub title: String,
    pub branch: String,
    pub remote_url: Option<String>,
    pub head_commit: Option<String>,
    pub diff_files_count: usize,
    pub diff_bytes: usize,
    pub message_count: usize,
}

pub fn inspect_local_state(cwd: &Path, title: &str, message_count: usize) -> TeleportPreview {
    let branch = git_stdout(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])
        .unwrap_or_else(|| "detached".into());
    let head_commit = git_stdout(cwd, &["rev-parse", "--short", "HEAD"]);
    let remote_url = git_stdout(cwd, &["remote", "get-url", "origin"]);
    let diff = git_stdout_raw(cwd, &["diff", "HEAD"]).unwrap_or_default();
    let files = git_stdout(cwd, &["diff", "--name-only", "HEAD"])
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    TeleportPreview {
        title: title.to_owned(),
        branch,
        remote_url,
        head_commit,
        diff_files_count: files,
        diff_bytes: diff.len(),
        message_count,
    }
}

pub fn create_bundle(
    cwd: &Path,
    session_file: Option<&Path>,
    title: &str,
    message_count: usize,
) -> Result<TeleportBundle, String> {
    let preview = inspect_local_state(cwd, title, message_count);
    let raw_diff = git_stdout_raw(cwd, &["diff", "HEAD"]).unwrap_or_default();
    let (diff_patch, patch_truncated) = if raw_diff.len() > MAX_PATCH_BYTES {
        (
            raw_diff.chars().take(MAX_PATCH_BYTES).collect::<String>(),
            true,
        )
    } else {
        (raw_diff, false)
    };
    let transcript_jsonl = if let Some(path) = session_file.filter(|p| p.is_file()) {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Cannot read session transcript {}: {e}", path.display()))?;
        if raw.len() > MAX_TRANSCRIPT_BYTES {
            // Keep the most recent tail lines within the size bound.
            let mut kept = Vec::new();
            let mut size = 0usize;
            for line in raw.lines().rev() {
                if size + line.len() + 1 > MAX_TRANSCRIPT_BYTES {
                    break;
                }
                size += line.len() + 1;
                kept.push(line);
            }
            kept.reverse();
            kept.join("\n")
        } else {
            raw
        }
    } else {
        String::new()
    };

    let repo_name = cwd
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("workspace")
        .to_owned();
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    Ok(TeleportBundle {
        version: 1,
        created_at,
        title: title.to_owned(),
        source_host: "local-macos".into(),
        repo_name,
        remote_url: preview.remote_url,
        branch: preview.branch,
        head_commit: preview.head_commit,
        diff_files_count: preview.diff_files_count,
        diff_patch,
        patch_truncated,
        transcript_jsonl,
        message_count,
    })
}

pub fn export_bundle_file(bundle: &TeleportBundle, dest: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(bundle)
        .map_err(|e| format!("Cannot encode teleport bundle: {e}"))?;
    fs::write(dest, bytes).map_err(|e| format!("Cannot write {}: {e}", dest.display()))?;
    Ok(dest.to_path_buf())
}

pub fn load_bundle_file(path: &Path) -> Result<TeleportBundle, String> {
    let raw =
        fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("Invalid teleport bundle: {e}"))
}

/// Imports a `TeleportBundle` into a fresh local session `.jsonl` file (and optionally
/// applies its patch inside a clean isolated Git worktree of `target_repo`).
pub fn import_bundle_locally(
    bundle: &TeleportBundle,
    target_repo: &Path,
    apply_patch_in_worktree: bool,
) -> Result<(PathBuf, PathBuf), String> {
    let session_root =
        crate::sessions::session_root().ok_or("Cannot determine Pui session storage directory")?;
    let worktree_base = dirs::data_local_dir()
        .map(|d| d.join("pui").join("worktrees"))
        .unwrap_or_else(|| std::env::temp_dir().join("pui-teleport-worktrees"));
    import_bundle_into(
        bundle,
        target_repo,
        &session_root,
        &worktree_base,
        apply_patch_in_worktree,
    )
}

fn import_bundle_into(
    bundle: &TeleportBundle,
    target_repo: &Path,
    session_root: &Path,
    worktree_base: &Path,
    apply_patch_in_worktree: bool,
) -> Result<(PathBuf, PathBuf), String> {
    let work_dir = if apply_patch_in_worktree
        && target_repo.is_dir()
        && !bundle.diff_patch.trim().is_empty()
    {
        fs::create_dir_all(worktree_base)
            .map_err(|e| format!("Cannot create worktree dir: {e}"))?;
        let short = &uuid::Uuid::new_v4().to_string()[..8];
        let wt = worktree_base.join(format!("teleport-{short}"));
        let branch_name = format!("teleport/{}-{short}", sanitize_branch(&bundle.branch));
        let out = Command::new("git")
            .args([
                "worktree",
                "add",
                "-b",
                &branch_name,
                &wt.to_string_lossy(),
                "HEAD",
            ])
            .current_dir(target_repo)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("Failed to create teleport worktree: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "git worktree add failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        // Apply patch into the fresh worktree (never mutating the original checkout!).
        let patch_file = wt.join(".pui-teleport.patch");
        let normalized_patch = if bundle.diff_patch.ends_with('\n') {
            bundle.diff_patch.clone()
        } else {
            format!("{}\n", bundle.diff_patch)
        };
        fs::write(&patch_file, &normalized_patch)
            .map_err(|e| format!("Cannot write temporary patch: {e}"))?;
        let apply = Command::new("git")
            .args(["apply", "--3way", ".pui-teleport.patch"])
            .current_dir(&wt)
            .stdin(Stdio::null())
            .output();
        let _ = fs::remove_file(&patch_file);
        if let Ok(res) = apply
            && !res.status.success()
        {
            let err_msg = String::from_utf8_lossy(&res.stderr).trim().to_owned();
            // Clean up the stray worktree & branch so failed imports never leak git worktrees.
            let _ = Command::new("git")
                .args(["worktree", "remove", "--force"])
                .arg(&wt)
                .current_dir(target_repo)
                .stdin(Stdio::null())
                .output();
            let _ = Command::new("git")
                .args(["branch", "-D", &branch_name])
                .current_dir(target_repo)
                .stdin(Stdio::null())
                .output();
            return Err(format!(
                "Teleport import failed while applying patch (cleaned up temporary worktree): {err_msg}"
            ));
        }
        wt
    } else {
        target_repo.to_path_buf()
    };

    let encoded_cwd = format!(
        "--{}--",
        work_dir
            .to_string_lossy()
            .trim_start_matches('/')
            .replace('/', "-")
    );
    let dest_dir = session_root.join(encoded_cwd);
    fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("Cannot create session dir {}: {e}", dest_dir.display()))?;
    let session_path = dest_dir.join(format!("teleport-{}.jsonl", uuid::Uuid::new_v4()));
    let content = if bundle.transcript_jsonl.trim().is_empty() {
        format!(
            "{{\"type\":\"session\",\"id\":\"{}\",\"cwd\":\"{}\"}}\n",
            uuid::Uuid::new_v4(),
            work_dir.display()
        )
    } else {
        bundle.transcript_jsonl.clone()
    };
    fs::write(&session_path, content)
        .map_err(|e| format!("Cannot write imported transcript: {e}"))?;
    Ok((session_path, work_dir))
}

/// Builds a concise handoff prompt for teleporting a local session onto a paired Pui Cloud host.
pub fn build_cloud_handoff_prompt(bundle: &TeleportBundle) -> String {
    let mut out = format!(
        "Teleported session \"{}\" from local Mac (branch `{}`, commit `{}`).\n",
        bundle.title,
        bundle.branch,
        bundle.head_commit.as_deref().unwrap_or("unknown")
    );
    if !bundle.diff_patch.trim().is_empty() {
        out.push_str(&format!(
            "\nUncommitted local changes ({} file(s)):\n```diff\n{}\n```\n\nApply these changes onto this cloud worktree and continue from where the local session left off.",
            bundle.diff_files_count,
            bundle.diff_patch.chars().take(16_000).collect::<String>()
        ));
    } else {
        out.push_str("\nWorking tree was clean on transfer. Continue from the branch state.");
    }
    out
}

fn sanitize_branch(branch: &str) -> String {
    let s: String = branch
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = s.trim_matches('-');
    if trimmed.is_empty() {
        "session".into()
    } else {
        trimmed.chars().take(30).collect()
    }
}

fn git_stdout_raw(cwd: &Path, args: &[&str]) -> Option<String> {
    if !cwd.is_dir() {
        return None;
    }
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    (!s.trim().is_empty()).then_some(s)
}

fn git_stdout(cwd: &Path, args: &[&str]) -> Option<String> {
    if !cwd.is_dir() {
        return None;
    }
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teleport_bundle_exports_and_reloads_roundtrip_and_builds_cloud_prompt() {
        let tmp = std::env::temp_dir().join(format!("pui-teleport-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let transcript = tmp.join("chat.jsonl");
        fs::write(&transcript, "{\"type\":\"session\",\"id\":\"s1\"}\n").unwrap();

        let bundle = create_bundle(&tmp, Some(&transcript), "Refactor auth", 6).unwrap();
        assert_eq!(bundle.title, "Refactor auth");
        assert_eq!(bundle.message_count, 6);
        assert!(bundle.transcript_jsonl.contains("\"s1\""));

        let file = tmp.join("auth.pui-teleport.json");
        export_bundle_file(&bundle, &file).unwrap();
        let loaded = load_bundle_file(&file).unwrap();
        assert_eq!(loaded.title, "Refactor auth");
        assert!(build_cloud_handoff_prompt(&loaded).contains("Refactor auth"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn teleport_diff_preserves_trailing_newline_and_applies_cleanly_in_git_worktree() {
        let tmp = std::env::temp_dir().join(format!("pui-teleport-git-{}", uuid::Uuid::new_v4()));
        let repo = tmp.join("repo");
        let sessions = tmp.join("sessions");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "Pui Test")
                .env("GIT_AUTHOR_EMAIL", "test@pui.local")
                .env("GIT_COMMITTER_NAME", "Pui Test")
                .env("GIT_COMMITTER_EMAIL", "test@pui.local")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        git(&["init", "-b", "main"]);
        fs::write(repo.join("hello.txt"), "line 1\nline 2\n").unwrap();
        git(&["add", "hello.txt"]);
        git(&["commit", "-m", "init"]);

        // Make an uncommitted modification and create a bundle.
        fs::write(repo.join("hello.txt"), "line 1\nline 2 updated\n").unwrap();
        let bundle = create_bundle(&repo, None, "Patch test", 2).unwrap();
        assert!(
            bundle.diff_patch.ends_with('\n'),
            "git diff patch must preserve trailing newline"
        );

        let wt_base = tmp.join("worktrees");
        let (_sess, wt) = import_bundle_into(&bundle, &repo, &sessions, &wt_base, true).unwrap();
        assert_eq!(
            fs::read_to_string(wt.join("hello.txt")).unwrap(),
            "line 1\nline 2 updated\n"
        );

        // A corrupt patch must fail AND clean up its temporary worktree.
        let mut bad = bundle.clone();
        bad.diff_patch = "diff --git a/nope b/nope\n@@ -1,1 +1,1 @@\n-missing\n+bad\n".into();
        let before_wt = Command::new("git")
            .args(["worktree", "list", "--porcelain"])
            .current_dir(&repo)
            .output()
            .unwrap()
            .stdout;
        assert!(import_bundle_into(&bad, &repo, &sessions, &wt_base, true).is_err());
        let after_wt = Command::new("git")
            .args(["worktree", "list", "--porcelain"])
            .current_dir(&repo)
            .output()
            .unwrap()
            .stdout;
        assert_eq!(
            before_wt, after_wt,
            "failed patch import must not leave a stray git worktree behind"
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
