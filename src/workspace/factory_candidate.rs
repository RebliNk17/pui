//! Factory candidates: capture Git's release tree without staging in the real index.
//! All filesystem/Git work here is performed by host jobs, never in a paint callback.
use super::{commit, history, read_only, valid_diff_path};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const LIMIT: usize = 4 * 1024 * 1024;
static CANCEL: AtomicBool = AtomicBool::new(false);
type FileCounts = Vec<(String, usize, usize)>;
fn git(root: &Path, args: &[&str], index: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut cmd = read_only::command(root);
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.splitIndex=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.fileMode=true",
        ]);
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    cmd.args(args);
    let (out, status) = read_only::run(
        &mut cmd,
        &CANCEL,
        Instant::now() + Duration::from_secs(30),
        LIMIT,
        "Factory candidate",
        "Factory candidate inspection exceeded 4 MiB; no partial evidence accepted.",
    )?;
    status.success().then_some(out).ok_or_else(|| format!("Git {} failed while inspecting/publishing the Factory candidate. Inspect the lane before retrying.", args[0]))
}
fn git_path(cwd: &Path, arg: &str) -> Result<PathBuf, String> {
    let out = git(cwd, &["rev-parse", "--path-format=absolute", arg], None)?;
    let path = super::line(&out, 8192, "path")?;
    fs::canonicalize(path).map_err(|e| e.to_string())
}
fn object(bytes: &[u8]) -> Result<String, String> {
    super::line(bytes, 64, "object")
        .ok()
        .filter(|s| history::oid(s))
        .ok_or_else(|| "Invalid Git object identity.".into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lane {
    pub repo: PathBuf,
    pub root: PathBuf,
    git_dir: PathBuf,
    common: PathBuf,
    pub branch: String,
    pub head: String,
}
impl Lane {
    pub fn provision(repo: &Path, wt: &Path, branch: &str) -> Result<Self, String> {
        let head = object(&git(
            repo,
            &["rev-parse", "--verify", "HEAD^{commit}"],
            None,
        )?)?;
        read_only::checkout_filters_disabled(repo, &CANCEL, Instant::now() + read_only::DEADLINE)?;
        git(
            repo,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                wt.to_str().ok_or("Non-UTF-8 Factory worktree path")?,
                &head,
            ],
            None,
        )?;
        let lane = Self::inspect(repo, wt, branch)?;
        if lane.head != head {
            return Err("Factory lane HEAD changed during provisioning. Worktree retained.".into());
        }
        Ok(lane)
    }
    pub fn inspect(repo: &Path, cwd: &Path, branch: &str) -> Result<Self, String> {
        let repo = git_path(repo, "--show-toplevel")?;
        let root = git_path(cwd, "--show-toplevel")?;
        let common = git_path(&repo, "--git-common-dir")?;
        let git_dir = git_path(&root, "--git-dir")?;
        let (actual, head) =
            commit::branch_head(&root, &CANCEL, Instant::now() + read_only::DEADLINE)?;
        if root != fs::canonicalize(cwd).map_err(|e| e.to_string())?
            || root == repo
            || !branch.starts_with("factory/")
            || actual != format!("refs/heads/{branch}")
            || git_dir == git_path(&repo, "--git-dir")?
            || common != git_path(&root, "--git-common-dir")?
            || !history::oid(&head)
            || head.bytes().all(|b| b == b'0')
        {
            return Err(
                "Expected the run's isolated Factory worktree and branch. Nothing was released."
                    .into(),
            );
        }
        Ok(Self {
            repo,
            root,
            git_dir,
            common,
            branch: branch.into(),
            head,
        })
    }
    fn validate(&self) -> Result<(), String> {
        if Self::inspect(&self.repo, &self.root, &self.branch)? != *self {
            return Err(
                "Factory repository, worktree, branch or HEAD changed; evaluate a new candidate."
                    .into(),
            );
        }
        if [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
            "sequencer",
        ]
        .iter()
        .any(|p| self.git_dir.join(p).exists())
            || !git(&self.root, &["rev-parse", "--shared-index-path"], None)?.is_empty()
        {
            return Err(
                "Finish any Git operation and use a non-split index before evaluating.".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub lane: Lane,
    pub tree: String,
    pub fingerprint: String,
    index_digest: String,
}
struct Owned(PathBuf);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}
fn index_digest(lane: &Lane) -> Result<String, String> {
    let bytes = git(
        &lane.root,
        &["ls-files", "--sparse", "--stage", "-v", "-z"],
        None,
    )?;
    for row in bytes.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let (header, _) = row.split_at(
            row.iter()
                .position(|b| *b == b'\t')
                .ok_or("Invalid index entry")?,
        );
        if !(header.starts_with(b"H 100644 ")
            || header.starts_with(b"H 100755 ")
            || header.starts_with(b"H 120000 "))
            || !header.ends_with(b" 0")
        {
            return Err(
                "Unmerged, flagged, sparse or submodule entries cannot be released by Factory."
                    .into(),
            );
        }
    }
    Ok(crate::hex::lower(Sha256::digest(bytes)))
}
impl Candidate {
    pub(crate) fn index_identity(&self) -> &str {
        &self.index_digest
    }
    pub fn capture(lane: &Lane) -> Result<Self, String> {
        Self::prepare_index(lane).map(|(candidate, _)| candidate)
    }
    fn prepare_index(lane: &Lane) -> Result<(Self, Owned), String> {
        lane.validate()?;
        read_only::filters_disabled(&lane.root, &CANCEL, Instant::now() + read_only::DEADLINE)?;
        // The workflow fingerprint traverses the working tree; never let an inherited Git
        // override redirect its tracked/untracked inventory outside the scoped lane.
        if [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_NAMESPACE",
        ]
        .iter()
        .any(|k| std::env::var_os(k).is_some())
        {
            return Err(
                "Inherited Git repository overrides are unsupported for Factory verification."
                    .into(),
            );
        }
        let fingerprint = crate::tasks::workspace::fingerprint(&lane.root)?;
        let index_digest_before = index_digest(lane)?;
        let actual_index = lane.git_dir.join("index");
        let _ = commit::index_bytes(&actual_index)?; // require a bounded ordinary index
        let staged = git(
            &lane.root,
            &[
                "diff",
                "--cached",
                "--name-only",
                "--no-renames",
                "-z",
                &lane.head,
                "--",
            ],
            None,
        )?;
        let private = lane
            .git_dir
            .join(format!("pui-factory-index-{}", uuid::Uuid::new_v4()));
        // A new index has no stat cache from the real checkout. Never let mtime/size or
        // assume-unchanged flags substitute for comparing reviewed bytes with the base.
        let private = Owned(private);
        git(&lane.root, &["read-tree", &lane.head], Some(&private.0))?;
        let status = git(
            &lane.root,
            &[
                "status",
                "--porcelain=v1",
                "--no-renames",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ],
            Some(&private.0),
        )?;
        let files = super::status(&status)?;
        let mut add = vec!["add", "--"];
        for f in &files {
            let xy = f.status.as_bytes();
            if f.status != "??" && !(xy[0] == b' ' && b"MDT".contains(&xy[1])) {
                return Err("Partially staged or conflicting paths cannot be released. The index was not changed.".into());
            }
            if xy[1] != b' ' {
                add.push(&f.path);
            }
        }
        if add.len() > 2 {
            git(&lane.root, &add, Some(&private.0))?;
        }
        // Do not discard an existing staged version in favor of a different working copy.
        if !staged.is_empty() {
            let mut compare = vec!["ls-files", "--stage", "-z", "--"];
            for raw in staged.split(|b| *b == 0).filter(|r| !r.is_empty()) {
                compare.push(
                    std::str::from_utf8(raw)
                        .ok()
                        .filter(|s| valid_diff_path(s))
                        .ok_or("Invalid staged path")?,
                );
            }
            let staged_tree = git(&lane.root, &compare, None)?;
            let candidate_entries = git(&lane.root, &compare, Some(&private.0))?;
            if staged_tree != candidate_entries {
                return Err(
                    "Staged content differs from the candidate. The index was not changed.".into(),
                );
            }
        }
        let tree = object(&git(&lane.root, &["write-tree"], Some(&private.0))?)?;
        if index_digest(lane)? != index_digest_before
            || crate::tasks::workspace::fingerprint(&lane.root)? != fingerprint
        {
            return Err("Factory candidate changed during capture. Nothing was staged.".into());
        }
        lane.validate()?;
        Ok((
            Self {
                lane: lane.clone(),
                tree,
                fingerprint,
                index_digest: index_digest_before,
            },
            private,
        ))
    }
    pub fn verify(&self) -> Result<(), String> {
        if Self::capture(&self.lane)? != *self {
            return Err("The candidate changed since verification. Run Evaluate again; no release was authorized.".into());
        }
        Ok(())
    }
    pub fn diff(&self) -> Result<(String, FileCounts), String> {
        let args = |stat| {
            vec![
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--no-color",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                if stat { "--numstat" } else { "--patch" },
                "-z",
                &self.lane.head,
                &self.tree,
                "--",
            ]
        };
        let counts = git(&self.lane.root, &args(true), None)?;
        let mut files = Vec::new();
        for row in counts.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let mut fields = std::str::from_utf8(row)
                .map_err(|_| "Non-UTF-8 diff path")?
                .splitn(3, '\t');
            let mut count = || match fields.next() {
                Some("-") => Ok(0),
                Some(n) => n.parse::<usize>().map_err(|_| "Invalid line count"),
                None => Err("Missing line count"),
            };
            let (added, removed) = (count()?, count()?);
            let path = fields
                .next()
                .filter(|s| valid_diff_path(s))
                .ok_or("Invalid diff path")?;
            files.push((path.into(), added, removed));
        }
        let patch = git(&self.lane.root, &args(false), None)?;
        Ok((String::from_utf8_lossy(&patch).into_owned(), files))
    }
    /// Materialize an immutable, unattached commit *before* consent so both the
    /// local ref update and optional push refer to the displayed commit OID.
    pub fn prepare_commit(&self, message: &str) -> Result<String, String> {
        if !commit::valid_message(message) {
            return Err("Invalid Factory commit message".into());
        }
        self.verify()?;
        if self.tree
            == object(&git(
                &self.lane.root,
                &["rev-parse", &format!("{}^{{tree}}", self.lane.head)],
                None,
            )?)?
        {
            return Ok(self.lane.head.clone());
        }
        object(&git(
            &self.lane.root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit-tree",
                &self.tree,
                "-p",
                &self.lane.head,
                "-m",
                message,
            ],
            None,
        )?)
    }
    /// Hold the ordinary index lock across revalidation, CAS publication and index sync. Only
    /// the verified immutable tree can become a commit; never rewrite working files.
    pub fn publish(&self, oid: &str) -> Result<(), String> {
        if !history::oid(oid)
            || object(&git(
                &self.lane.root,
                &["rev-parse", &format!("{oid}^{{tree}}")],
                None,
            )?)? != self.tree
            || (oid != self.lane.head
                && super::line(
                    &git(
                        &self.lane.root,
                        &["show", "-s", "--format=%P", oid, "--"],
                        None,
                    )?,
                    64,
                    "parents",
                )? != self.lane.head)
        {
            return Err("Release object is not the verified tree and parent.".into());
        }
        self.lane.validate()?;
        let index_path = self.lane.git_dir.join("index");
        let lock_path = self.lane.git_dir.join("index.lock");
        let mut lock = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .map_err(|_| "Factory index is locked; nothing was committed.")?;
        let mut cleanup = Owned(lock_path);
        let (fresh, private) = Self::prepare_index(&self.lane)?;
        if &fresh != self {
            return Err("Stale Factory approval: candidate or index changed. Evaluate again; nothing was committed.".into());
        }
        if oid == self.lane.head {
            return Ok(());
        }
        let bytes = commit::index_bytes(&private.0)?;
        lock.write_all(&bytes)
            .and_then(|()| lock.sync_all())
            .map_err(|e| e.to_string())?;
        fs::set_permissions(
            &cleanup.0,
            fs::metadata(&index_path)
                .map_err(|e| e.to_string())?
                .permissions(),
        )
        .map_err(|e| e.to_string())?;
        drop(lock);
        self.lane.validate()?;
        commit::publish_branch(
            &self.lane.root,
            &format!("refs/heads/{}", self.lane.branch),
            oid,
            &self.lane.head,
            &CANCEL,
            Instant::now() + read_only::DEADLINE,
        )?;
        fs::rename(&cleanup.0, &index_path).map_err(|_| format!("Verified commit {oid} published locally, but index synchronization failed. Inspect the lane; do not replay."))?;
        cleanup.0.clear(); // the lock no longer belongs to us after rename
        Ok(())
    }
}
