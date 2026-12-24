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

/// Everything a cloud host needs to continue a local chat. Built once, shown to
/// the user, then sent unchanged.
#[derive(Clone, Debug)]
pub struct Handoff {
    pub title: String,
    pub repo_name: String,
    pub remote_url: String,
    pub branch: String,
    /// Full hash; must already be on `origin` so the host can check it out.
    pub base_commit: String,
    /// Uncommitted paths in the patch, relative to the repository root.
    pub files: Vec<String>,
    pub untracked: usize,
    pub patch: String,
    pub transcript: String,
    pub source_cwd: PathBuf,
}

const MAX_HANDOFF_FILES_BYTES: u64 = 20 * 1024 * 1024;
const MAX_HANDOFF_TRANSCRIPT_BYTES: u64 = 30 * 1024 * 1024;

/// Reads the chat and repository without changing either. Nothing is truncated:
/// a chat that does not fit is refused.
pub fn prepare_handoff(cwd: &Path, session: &Path, title: &str) -> Result<Handoff, String> {
    let base_commit = git_stdout(cwd, &["rev-parse", "--verify", "HEAD"])
        .ok_or("This folder is not a Git repository with at least one commit.")?;
    let remote_url = git_stdout(cwd, &["remote", "get-url", "origin"])
        .ok_or("This repository has no `origin` remote for the cloud host to clone.")?;
    git_stdout(
        cwd,
        &[
            "for-each-ref",
            "--count=1",
            &format!("--contains={base_commit}"),
            "refs/remotes/origin",
        ],
    )
    .ok_or("Your latest commit is not on origin yet. Push this branch, then try again.")?;

    let size = fs::metadata(session)
        .map_err(|e| format!("Cannot read this chat: {e}"))?
        .len();
    if size > MAX_HANDOFF_TRANSCRIPT_BYTES {
        return Err("This chat is larger than 30 MB, which is too large to send.".into());
    }
    let transcript =
        fs::read_to_string(session).map_err(|e| format!("Cannot read this chat: {e}"))?;

    let scratch = std::env::temp_dir().join(format!("pui-handoff-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&scratch).map_err(|e| format!("Cannot prepare local changes: {e}"))?;
    let changes = working_tree_patch(cwd, &scratch);
    let _ = fs::remove_dir_all(&scratch);
    let (files, untracked, patch) = changes?;

    Ok(Handoff {
        title: title.to_owned(),
        repo_name: cwd
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "workspace".into()),
        remote_url,
        branch: git_stdout(cwd, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .unwrap_or_else(|| "detached HEAD".into()),
        base_commit,
        files,
        untracked,
        patch,
        transcript,
        source_cwd: cwd.to_path_buf(),
    })
}

/// All uncommitted work, including untracked files that Git does not ignore.
/// Staging happens in a scratch index and object store, never the user's.
fn working_tree_patch(cwd: &Path, scratch: &Path) -> Result<(Vec<String>, usize, String), String> {
    let git_path = |name: &str| {
        git_stdout(cwd, &["rev-parse", "--git-path", name])
            .map(|path| cwd.join(path))
            .ok_or_else(|| "Cannot locate this repository's Git data.".to_owned())
    };
    let root = git_stdout(cwd, &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .ok_or("Cannot locate the repository root.")?;
    let index = scratch.join("index");
    let source = git_path("index")?;
    if source.is_file() {
        fs::copy(&source, &index).map_err(|e| format!("Cannot read the Git index: {e}"))?;
    }
    let objects = scratch.join("objects");
    fs::create_dir_all(&objects).map_err(|e| format!("Cannot prepare local changes: {e}"))?;
    let real_objects = fs::canonicalize(git_path("objects")?)
        .map_err(|e| format!("Cannot read Git objects: {e}"))?;
    let run = |args: &[&str]| -> Result<Vec<u8>, String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(&root)
            .env("GIT_INDEX_FILE", &index)
            .env("GIT_OBJECT_DIRECTORY", &objects)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &real_objects)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("Cannot run Git: {e}"))?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(format!(
                "Cannot read local changes: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    };
    let names = |bytes: &[u8]| {
        bytes
            .split(|b| *b == 0)
            .filter(|name| !name.is_empty())
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect::<Vec<_>>()
    };
    let too_large =
        || "Uncommitted files are larger than 20 MB. Commit and push them, or ignore them.";
    let untracked = names(&run(&["ls-files", "--others", "--exclude-standard", "-z"])?);
    let untracked_bytes: u64 = untracked
        .iter()
        .filter_map(|name| fs::symlink_metadata(root.join(name)).ok())
        .map(|meta| meta.len())
        .sum();
    if untracked_bytes > MAX_HANDOFF_FILES_BYTES {
        return Err(too_large().into());
    }
    run(&["add", "--all"])?;
    let files = names(&run(&["diff", "--cached", "--name-only", "-z", "HEAD"])?);
    let patch = run(&[
        "diff",
        "--cached",
        "--binary",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "HEAD",
    ])?;
    if patch.len() as u64 > MAX_HANDOFF_FILES_BYTES {
        return Err(too_large().into());
    }
    let patch = String::from_utf8(patch).map_err(|_| {
        "A changed file is not UTF-8 text. Commit and push it, then try again.".to_owned()
    })?;
    Ok((files, untracked.len(), patch))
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
    fn teleport_bundle_exports_and_reloads_roundtrip() {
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

    #[test]
    fn handoff_carries_untracked_work_without_touching_the_repository() {
        let tmp = std::env::temp_dir().join(format!("pui-handoff-test-{}", uuid::Uuid::new_v4()));
        let repo = tmp.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=Pui", "-c", "user.email=test@pui.local"])
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        git(&["init", "-b", "main"]);
        fs::write(repo.join(".gitignore"), "secret.env\n").unwrap();
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "first"]);
        let session = tmp.join("chat.jsonl");
        fs::write(&session, "{\"type\":\"session\"}\n").unwrap();
        let prepare = || prepare_handoff(&repo, &session, "Move me");

        assert!(prepare().unwrap_err().contains("origin"));
        git(&["remote", "add", "origin", "git@github.com:me/repo.git"]);
        assert!(prepare().unwrap_err().contains("Push"));
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert!(prepare().unwrap().patch.is_empty());

        fs::write(repo.join("a.txt"), "two\n").unwrap();
        fs::write(repo.join("new.bin"), [0_u8, 159, 146, 150]).unwrap();
        fs::write(repo.join("secret.env"), "TOKEN=x\n").unwrap();
        let status = git(&["status", "--porcelain"]);
        let objects = git(&["count-objects"]);
        let handoff = prepare().unwrap();
        assert_eq!(handoff.files, ["a.txt", "new.bin"]);
        assert_eq!(handoff.untracked, 1);
        assert_eq!(handoff.branch, "main");
        assert!(!handoff.patch.contains("TOKEN"), "ignored files stay local");
        assert_eq!(git(&["status", "--porcelain"]), status);
        assert_eq!(git(&["count-objects"]), objects);

        // The patch reproduces the working tree on a clean checkout.
        let patch = tmp.join("changes.patch");
        fs::write(&patch, &handoff.patch).unwrap();
        let copy = tmp.join("copy");
        git(&[
            "worktree",
            "add",
            copy.to_str().unwrap(),
            &handoff.base_commit,
        ]);
        assert!(
            Command::new("git")
                .args(["apply", "--binary"])
                .arg(&patch)
                .current_dir(&copy)
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(fs::read_to_string(copy.join("a.txt")).unwrap(), "two\n");
        assert_eq!(
            fs::read(copy.join("new.bin")).unwrap(),
            [0_u8, 159, 146, 150]
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
