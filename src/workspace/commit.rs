//! Explicit local staged commit, frozen index and compare-and-swap branch publication.
use super::*;
mod diagnostics;
pub(crate) mod identity_setup;
use std::{fs, io::Read};
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub root: PathBuf,
    pub head: String,
    pub branch: String,
    pub preview: String,
    pub files: Vec<history::files::Entry>,
    pub author: Identity,
    pub committer: Identity,
    signing_config: Vec<u8>,
    index_path: PathBuf,
    index: Vec<u8>,
}
fn run(
    root: &Path,
    args: &[&str],
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let (out, status) = read_only::run(
        read_only::command(root)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args(args),
        cancel,
        deadline,
        128 * 1024,
        "Staged commit",
        "Staged commit output exceeds 128 KiB.",
    )?;
    if !status.success() {
        return Err(
            "Git commit inspection failed; inspect repository and identity configuration.".into(),
        );
    }
    Ok(out)
}
fn line(bytes: Vec<u8>) -> Result<String, String> {
    let s = String::from_utf8(bytes).map_err(|_| "Invalid Git response")?;
    let s = s.strip_suffix('\n').unwrap_or(&s);
    if s.is_empty() || s.len() > 8192 || s.chars().any(char::is_control) {
        return Err("Invalid Git response".into());
    }
    Ok(s.into())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    pub name: String,
    pub email: String,
}
fn identity(bytes: Vec<u8>) -> Result<Identity, String> {
    let value = line(bytes)?;
    let (prefix, _date) = value.rsplit_once("> ").ok_or("Invalid Git identity")?;
    let (name, email) = prefix.rsplit_once(" <").ok_or("Invalid Git identity")?;
    if name.is_empty()
        || email.is_empty()
        || name.len() > 512
        || email.len() > 512
        || name.contains(['<', '>'])
        || email.contains(['<', '>'])
    {
        return Err("Git identity must have bounded name and email.".into());
    }
    Ok(Identity {
        name: name.into(),
        email: email.into(),
    })
}
pub(super) fn index_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let m = fs::symlink_metadata(path).map_err(|_| "Index unavailable")?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > 16 * 1024 * 1024 {
        return Err("Requires ordinary index <=16 MiB.".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| "Index unavailable")?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Index read failed")?;
    if bytes.len() > 16 * 1024 * 1024 || !bytes.starts_with(b"DIRC") {
        return Err("Invalid or oversized index.".into());
    }
    Ok(bytes)
}
pub(super) fn branch_head(
    root: &Path,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<(String, String), String> {
    let (fast, fast_status) = read_only::run(
        read_only::command(root)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args(["rev-parse", "HEAD^{commit}", "--symbolic-full-name", "HEAD"]),
        cancel,
        deadline,
        2048,
        "Commit HEAD",
        "Invalid HEAD response",
    )?;
    if fast_status.success()
        && let Ok(text) = String::from_utf8(fast)
    {
        let lines: Vec<_> = text.lines().collect();
        if lines.len() == 2 && history::oid(lines[0]) {
            let head = lines[0].to_owned();
            if lines[1] == "HEAD" {
                return Ok((String::new(), head));
            }
            if lines[1].starts_with("refs/heads/")
                && lines[1].len() <= 1024
                && !lines[1].chars().any(char::is_control)
            {
                return Ok((lines[1].to_owned(), head));
            }
            return Err("Invalid local branch".into());
        }
    }
    let (out, status) = read_only::run(
        read_only::command(root).args(["symbolic-ref", "-q", "HEAD"]),
        cancel,
        deadline,
        1024,
        "Current branch",
        "Branch exceeds limit",
    )?;
    let branch = if status.success() {
        let branch = line(out)?;
        if !branch.starts_with("refs/heads/") || branch.len() > 1024 {
            return Err("Invalid local branch".into());
        }
        branch
    } else if status.code() == Some(1) && out.is_empty() {
        String::new()
    } else {
        return Err("Current branch unavailable".into());
    };
    if branch.is_empty() {
        return Err("Missing HEAD without a local unborn branch".into());
    }
    let (_, exists) = read_only::run(
        read_only::command(root).args(["show-ref", "--verify", "--quiet", &branch]),
        cancel,
        deadline,
        1024,
        "Unborn branch inspection",
        "Invalid branch response",
    )?;
    if exists.code() != Some(1) {
        return Err("HEAD is unavailable or invalid, not an unborn local branch.".into());
    }
    let head = match line(run(
        root,
        &["rev-parse", "--show-object-format"],
        cancel,
        deadline,
    )?)?
    .as_str()
    {
        "sha1" => "0".repeat(40),
        "sha256" => "0".repeat(64),
        _ => return Err("Unsupported object format".into()),
    };
    Ok((branch, head))
}
pub(crate) fn prepare(root: &Path, cancel: &AtomicBool) -> Result<Snapshot, String> {
    let deadline = Instant::now() + DEADLINE;
    read_only::filters_disabled(root, cancel, deadline)?;
    if !root.is_absolute() {
        return Err("Exact repository root required.".into());
    }
    let (branch, head) = branch_head(root, cancel, deadline)?;
    if branch.is_empty() {
        return Err("Commit requires a local branch, not detached HEAD.".into());
    }
    // Resolve the repository root, six Git-owned paths, and optional split-index
    // path in one invocation. Validate every returned row.
    let paths = run(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-path",
            "MERGE_HEAD",
            "--git-path",
            "CHERRY_PICK_HEAD",
            "--git-path",
            "REVERT_HEAD",
            "--git-path",
            "rebase-merge",
            "--git-path",
            "rebase-apply",
            "--git-path",
            "index",
            "--shared-index-path",
        ],
        cancel,
        deadline,
    )?;
    let paths = String::from_utf8(paths).map_err(|_| "Invalid Git paths")?;
    let paths = paths
        .lines()
        .map(|path| line(format!("{path}\n").into_bytes()).map(PathBuf::from))
        .collect::<Result<Vec<_>, _>>()?;
    if !matches!(paths.len(), 7 | 8) || paths.iter().any(|path| !path.is_absolute()) {
        return Err("Invalid Git path inventory.".into());
    }
    if paths[0] != root {
        return Err("Exact repository root required.".into());
    }
    if paths[1..6].iter().any(|path| path.exists()) {
        return Err("Finish the merge/rebase/cherry-pick/revert first.".into());
    }
    let index_path = paths[6].clone();
    let index = index_bytes(&index_path)?;
    if paths.len() == 8 {
        return Err("Split index unsupported.".into());
    }
    if !run(root, &["ls-files", "--unmerged", "-z"], cancel, deadline)?.is_empty() {
        return Err("Resolve index conflicts first.".into());
    }
    let initial = head.bytes().all(|b| b == b'0');
    let mut file_args = vec![
        "diff",
        "--cached",
        "--name-status",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
    ];
    let mut patch_args = vec![
        "diff",
        "--cached",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ];
    if !initial {
        file_args.push(&head);
        patch_args.push(&head);
    }
    file_args.push("--");
    patch_args.push("--");
    let files = history::files::parse(&run(root, &file_args, cancel, deadline)?)?;
    let bytes = run(root, &patch_args, cancel, deadline)?;
    let preview = String::from_utf8(bytes).map_err(|_| "Staged patch is not UTF-8")?;
    if preview.is_empty() {
        return Err("No staged changes to commit.".into());
    }
    if preview.lines().count() > 1024
        || preview
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err("Staged preview exceeds 1024 lines or contains unsupported controls.".into());
    }
    if index_bytes(&index_path)? != index {
        return Err("Index changed during staged review; inspect again.".into());
    }
    let author = identity(run(root, &["var", "GIT_AUTHOR_IDENT"], cancel, deadline)?)?;
    let committer = if [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ]
    .iter()
    .all(|k| std::env::var_os(k).is_none())
    {
        author.clone()
    } else {
        identity(run(
            root,
            &["var", "GIT_COMMITTER_IDENT"],
            cancel,
            deadline,
        )?)?
    };
    let (signing_config, signing_status) = read_only::run(
        read_only::command(root).args([
            "config",
            "--includes",
            "--null",
            "--get-regexp",
            "^(gpg\\.|user\\.signingkey$)",
        ]),
        cancel,
        deadline,
        16384,
        "Signing configuration",
        "Signing configuration exceeds 16 KiB",
    )?;
    if !(signing_status.success() || signing_status.code() == Some(1) && signing_config.is_empty())
    {
        return Err("Cannot inspect signing configuration".into());
    }
    Ok(Snapshot {
        signing_config,
        author,
        committer,
        files,
        root: root.into(),
        branch,
        head,
        preview,
        index_path,
        index,
    })
}
pub(crate) fn valid_message(message: &str) -> bool {
    !message.trim().is_empty()
        && message.len() <= 4096
        && !message
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
}
pub(crate) fn apply(
    snapshot: Snapshot,
    message: &str,
    cancel: &AtomicBool,
) -> Result<String, String> {
    apply_with_signing(snapshot, message, false, cancel)
}
pub(crate) fn apply_with_signing(
    snapshot: Snapshot,
    message: &str,
    sign: bool,
    cancel: &AtomicBool,
) -> Result<String, String> {
    apply_options(snapshot, message, sign, false, cancel)
}
pub(crate) fn apply_options(
    snapshot: Snapshot,
    message: &str,
    sign: bool,
    pre_commit: bool,
    cancel: &AtomicBool,
) -> Result<String, String> {
    apply_checks(snapshot, message, sign, pre_commit, false, cancel)
}
pub(crate) fn apply_checks(
    snapshot: Snapshot,
    message: &str,
    sign: bool,
    pre_commit: bool,
    commit_msg: bool,
    cancel: &AtomicBool,
) -> Result<String, String> {
    apply_timed_checks(snapshot, message, sign, pre_commit, commit_msg, 30, cancel)
}
pub(crate) fn apply_timed_checks(
    snapshot: Snapshot,
    message: &str,
    sign: bool,
    pre_commit: bool,
    commit_msg: bool,
    hook_timeout: u64,
    cancel: &AtomicBool,
) -> Result<String, String> {
    apply_timeouts(
        snapshot,
        message,
        sign,
        pre_commit,
        commit_msg,
        hook_timeout,
        30,
        cancel,
    )
}
#[expect(clippy::too_many_arguments)]
pub(crate) fn apply_timeouts(
    snapshot: Snapshot,
    message: &str,
    sign: bool,
    pre_commit: bool,
    commit_msg: bool,
    hook_timeout: u64,
    sign_timeout: u64,
    cancel: &AtomicBool,
) -> Result<String, String> {
    apply_message_preparation(
        snapshot,
        message,
        sign,
        pre_commit,
        commit_msg,
        false,
        hook_timeout,
        sign_timeout,
        cancel,
    )
}
#[expect(clippy::too_many_arguments)]
pub(crate) fn apply_message_preparation(
    snapshot: Snapshot,
    message: &str,
    sign: bool,
    pre_commit: bool,
    commit_msg: bool,
    prepare_msg: bool,
    hook_timeout: u64,
    sign_timeout: u64,
    cancel: &AtomicBool,
) -> Result<String, String> {
    if !(1..=300).contains(&sign_timeout) {
        return Err("Signing timeout must be 1–300 seconds.".into());
    }
    if !(1..=300).contains(&hook_timeout) {
        return Err("Hook timeout must be 1–300 seconds.".into());
    }
    if !valid_message(message) {
        return Err(
            "Commit message requires 1–4096 UTF-8 bytes without unsupported controls.".into(),
        );
    }
    let lock_path = snapshot.index_path.with_file_name("index.lock");
    let _lock = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|_| "Index is locked; nothing committed.")?;
    struct Lock(PathBuf);
    impl Drop for Lock {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _cleanup = Lock(lock_path);
    if index_bytes(&snapshot.index_path)? != snapshot.index {
        return Err("Index changed; inspect again.".into());
    }
    let fresh = prepare(&snapshot.root, cancel)?;
    if fresh != snapshot {
        return Err(
            "Staged snapshot, branch or author/committer identity changed; inspect again.".into(),
        );
    }
    // Hook waits do not consume the later short Git-publication budget.
    // write-tree uses a private exact index, never updates the original index.
    let private = snapshot
        .index_path
        .with_file_name(format!("pui-commit-index-{}", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    let mut file = options
        .open(&private)
        .map_err(|_| "Cannot create private index")?;
    let _private_cleanup = Lock(private.clone());
    file.write_all(&snapshot.index)
        .map_err(|_| "Cannot write private index")?;
    drop(file);
    if pre_commit {
        let mut hook = read_only::command(&snapshot.root);
        hook.env("GIT_INDEX_FILE", &private)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args(["hook", "run", "--ignore-missing", "pre-commit"]);
        diagnostics::run(
            &mut hook,
            cancel,
            Instant::now() + std::time::Duration::from_secs(hook_timeout),
            "Pre-commit check",
        )?;
        if index_bytes(&private)? != snapshot.index
            || index_bytes(&snapshot.index_path)? != snapshot.index
            || branch_head(&snapshot.root, cancel, Instant::now() + DEADLINE)?
                != (snapshot.branch.clone(), snapshot.head.clone())
        {
            return Err("Pre-commit check changed the reviewed index or source state; nothing committed. Inspect changes and review again.".into());
        }
    }
    if commit_msg || prepare_msg {
        let message_path = snapshot
            .index_path
            .with_file_name(format!("pui-commit-message-{}", uuid::Uuid::new_v4()));
        let mut message_file = options
            .open(&message_path)
            .map_err(|_| "Cannot create private commit message")?;
        let _message_cleanup = Lock(message_path.clone());
        let confirmed = message.trim().as_bytes();
        message_file
            .write_all(confirmed)
            .map_err(|_| "Cannot write private commit message")?;
        drop(message_file);
        for (enabled, name) in [
            (prepare_msg, "prepare-commit-msg"),
            (commit_msg, "commit-msg"),
        ] {
            if !enabled {
                continue;
            }
            let mut hook = read_only::command(&snapshot.root);
            hook.env("GIT_INDEX_FILE", &private)
                .env("GIT_NO_REPLACE_OBJECTS", "1")
                .args(["hook", "run", "--ignore-missing", name, "--"])
                .arg(&message_path);
            if name == "prepare-commit-msg" {
                hook.arg("message");
            }
            diagnostics::run(
                &mut hook,
                cancel,
                Instant::now() + std::time::Duration::from_secs(hook_timeout),
                name,
            )?;
            let meta = fs::symlink_metadata(&message_path)
                .map_err(|_| "Commit-message hook removed message; nothing committed")?;
            if !meta.is_file()
                || meta.file_type().is_symlink()
                || meta.len() != confirmed.len() as u64
            {
                return Err("Commit-message hook rewrote the confirmed message; nothing committed. Review the message again.".into());
            }
            let mut actual = Vec::new();
            fs::File::open(&message_path)
                .map_err(|_| "Cannot read checked message")?
                .take(4097)
                .read_to_end(&mut actual)
                .map_err(|_| "Cannot read checked message")?;
            if actual != confirmed
                || index_bytes(&private)? != snapshot.index
                || index_bytes(&snapshot.index_path)? != snapshot.index
                || branch_head(&snapshot.root, cancel, Instant::now() + DEADLINE)?
                    != (snapshot.branch.clone(), snapshot.head.clone())
            {
                return Err("Commit-message hook changed the reviewed message or snapshot; nothing committed. Review again.".into());
            }
        }
    }
    let deadline = Instant::now() + DEADLINE;
    let mut cmd = read_only::command(&snapshot.root);
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_INDEX_FILE", &private)
        .args(["-c", "core.splitIndex=false", "write-tree"]);
    let (out, status) = read_only::run(
        &mut cmd,
        cancel,
        deadline,
        1024,
        "Commit tree",
        "Invalid commit tree",
    )?;
    if !status.success() {
        return Err("Cannot create staged tree.".into());
    }
    let tree = line(out)?;
    // Signing explicitly requested; failure never falls back to unsigned. Hooks remain disabled.
    let mut command = read_only::command(&snapshot.root);
    command
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_AUTHOR_NAME", &snapshot.author.name)
        .env("GIT_AUTHOR_EMAIL", &snapshot.author.email)
        .env("GIT_COMMITTER_NAME", &snapshot.committer.name)
        .env("GIT_COMMITTER_EMAIL", &snapshot.committer.email)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
            "commit-tree",
            &tree,
        ]);
    if !snapshot.head.bytes().all(|b| b == b'0') {
        command.args(["-p", &snapshot.head]);
    }
    if sign {
        command.arg("-S");
    }
    command.args(["-m", message.trim()]);
    let (out, status) = read_only::run(
        &mut command,
        cancel,
        if sign {
            Instant::now() + std::time::Duration::from_secs(sign_timeout)
        } else {
            deadline
        },
        1024,
        "Create commit object",
        "Commit response exceeds limit",
    )?;
    if !status.success() {
        return Err(if sign{"Signing failed or signer unavailable; no unsigned fallback or branch publication. Configure an available Git signer/key."}else{"Cannot create commit object with reviewed identity."}.into());
    }
    let deadline = Instant::now() + DEADLINE;
    let oid = line(out)?;
    if !history::oid(&oid) {
        return Err("Invalid commit object".into());
    }
    if index_bytes(&snapshot.index_path)? != snapshot.index
        || line(run(
            &snapshot.root,
            &["symbolic-ref", "-q", "HEAD"],
            cancel,
            deadline,
        )?)? != snapshot.branch
    {
        return Err("Index or branch changed; unattached commit object may remain.".into());
    }
    publish_branch(
        &snapshot.root,
        &snapshot.branch,
        &oid,
        &snapshot.head,
        cancel,
        deadline,
    )?;
    Ok(oid)
}
/// Shared final compare-and-swap; callers hold the Git index lock and validated HEAD.
pub(super) fn publish_branch(
    root: &Path,
    branch: &str,
    oid: &str,
    parent: &str,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<(), String> {
    run(root, &["-c", "core.hooksPath=/dev/null", "update-ref", "--no-deref", "-m", "Pui: commit verified snapshot", branch, oid, parent], cancel, deadline)
        .map(|_| ())
        .map_err(|_| "Branch update failed or completion uncertain; inspect History before retrying. An unattached object may remain.".into())
}
/// Run only after successful publication. Error is a warning, never a failed commit.
pub(crate) fn post_commit(root: &Path, cancel: &AtomicBool, timeout: u64) -> Result<(), String> {
    if !(1..=300).contains(&timeout) {
        return Err(
            "Commit already published; post-commit timeout invalid. Do not repeat the commit."
                .into(),
        );
    }
    let mut hook = read_only::command(root);
    hook.env("GIT_NO_REPLACE_OBJECTS", "1").args([
        "hook",
        "run",
        "--ignore-missing",
        "post-commit",
    ]);
    diagnostics::run(&mut hook,cancel,Instant::now()+std::time::Duration::from_secs(timeout),"Post-commit hook").map_err(|_|"Commit already published; post-commit hook failed, was cancelled or exceeded its limits. Output hidden. Inspect local state; do not repeat the commit to retry this hook.".into())
}
#[cfg(test)]
mod tests;
