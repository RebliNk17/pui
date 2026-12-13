//! Scoped per-environment Git account isolation (author identity, SSH key, and CLI/HTTPS auth).
//! Never mutates global `~/.gitconfig` or global `gh auth switch` state, and never persists raw tokens.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{LazyLock, Mutex, RwLock},
    time::{Duration, Instant},
};

const TOKEN_CACHE_TTL: Duration = Duration::from_secs(600);
#[cfg_attr(test, allow(dead_code))]
const CLI_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitProvider {
    #[default]
    GitHub,
    GitLab,
    Custom,
}

impl GitProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Custom => "Custom Git",
        }
    }

    pub fn default_host(self) -> &'static str {
        match self {
            Self::GitHub => "github.com",
            Self::GitLab => "gitlab.com",
            Self::Custom => "github.com",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitAccount {
    pub id: String,
    pub label: String,
    pub provider: GitProvider,
    pub host: String,
    pub username: String,
    pub author_name: String,
    pub author_email: String,
    pub ssh_key_path: Option<PathBuf>,
    /// Optional `gh` or `glab` CLI username used to resolve an auth token in memory on demand.
    pub cli_account: Option<String>,
}

impl Default for GitAccount {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            provider: GitProvider::GitHub,
            host: "github.com".into(),
            username: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            ssh_key_path: None,
            cli_account: None,
        }
    }
}

impl GitAccount {
    pub fn badge(&self) -> String {
        let user = self.username.trim();
        if !user.is_empty() {
            format!("@{user}")
        } else if !self.label.trim().is_empty() {
            self.label.trim().to_owned()
        } else if !self.author_email.trim().is_empty() {
            self.author_email.trim().to_owned()
        } else {
            "Git account".into()
        }
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.label.trim().is_empty() {
            parts.push(self.label.trim().to_owned());
        }
        if !self.username.trim().is_empty() {
            parts.push(format!("@{}", self.username.trim()));
        }
        if !self.author_email.trim().is_empty() {
            parts.push(format!("<{}>", self.author_email.trim()));
        }
        if let Some(key) = &self.ssh_key_path
            && let Some(name) = key.file_name().and_then(|n| n.to_str())
        {
            parts.push(format!("SSH:{name}"));
        }
        if parts.is_empty() {
            self.provider.label().to_owned()
        } else {
            parts.join(" · ")
        }
    }

    /// Build scoped process environment variables for Git, SSH, `gh`, and `glab`.
    pub fn build_process_env(&self, cached_token: Option<&str>) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        let name = sanitized_single_line(&self.author_name);
        let email = sanitized_single_line(&self.author_email);
        if !name.is_empty() {
            env.insert("GIT_AUTHOR_NAME".into(), name.clone());
            env.insert("GIT_COMMITTER_NAME".into(), name);
        }
        if !email.is_empty() {
            env.insert("GIT_AUTHOR_EMAIL".into(), email.clone());
            env.insert("GIT_COMMITTER_EMAIL".into(), email);
        }
        if let Some(key_path) = &self.ssh_key_path
            && let Some(cmd) = build_git_ssh_command(key_path)
        {
            env.insert("GIT_SSH_COMMAND".into(), cmd);
            if let Some(raw) = key_path.to_str()
                && !raw.chars().any(char::is_control)
            {
                env.insert("PUI_GIT_SSH_KEY_PATH".into(), raw.to_owned());
            }
        }
        let host = sanitized_host(&self.host, self.provider.default_host());
        if let Some(token) = cached_token.map(str::trim).filter(|t| !t.is_empty())
            && !token.chars().any(char::is_control)
        {
            match self.provider {
                GitProvider::GitHub => {
                    env.insert("GH_TOKEN".into(), token.to_owned());
                    env.insert("GITHUB_TOKEN".into(), token.to_owned());
                    env.insert("GH_HOST".into(), host.clone());
                    // Override osxkeychain / global helpers for this host so HTTPS git
                    // push/fetch/clone authenticates as this exact GitHub account.
                    env.insert("GIT_CONFIG_COUNT".into(), "2".into());
                    env.insert(
                        "GIT_CONFIG_KEY_0".into(),
                        format!("credential.https://{host}.helper"),
                    );
                    env.insert("GIT_CONFIG_VALUE_0".into(), String::new());
                    env.insert(
                        "GIT_CONFIG_KEY_1".into(),
                        format!("credential.https://{host}.helper"),
                    );
                    env.insert(
                        "GIT_CONFIG_VALUE_1".into(),
                        "!gh auth git-credential".into(),
                    );
                }
                GitProvider::GitLab => {
                    env.insert("GITLAB_TOKEN".into(), token.to_owned());
                    env.insert("GLAB_TOKEN".into(), token.to_owned());
                    env.insert("GITLAB_HOST".into(), host.clone());
                    env.insert("GIT_CONFIG_COUNT".into(), "2".into());
                    env.insert(
                        "GIT_CONFIG_KEY_0".into(),
                        format!("credential.https://{host}.helper"),
                    );
                    env.insert("GIT_CONFIG_VALUE_0".into(), String::new());
                    env.insert(
                        "GIT_CONFIG_KEY_1".into(),
                        format!("credential.https://{host}.helper"),
                    );
                    env.insert(
                        "GIT_CONFIG_VALUE_1".into(),
                        "!glab auth git-credential".into(),
                    );
                }
                GitProvider::Custom => {}
            }
        }
        env
    }
}

fn sanitized_single_line(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}

fn sanitized_host(value: &str, fallback: &str) -> String {
    let trimmed = value.trim();
    let candidate = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if !candidate.is_empty()
        && candidate.len() <= 255
        && candidate
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
    {
        candidate.to_owned()
    } else {
        fallback.to_owned()
    }
}

/// Builds an OpenSSH command pinned exclusively to `key_path` (`-o IdentitiesOnly=yes`)
/// so other keys loaded in macOS `ssh-agent` cannot authenticate as a different account.
pub fn build_git_ssh_command(key_path: &Path) -> Option<String> {
    let raw = key_path.to_str()?;
    if raw.is_empty() || raw.len() > 4096 || raw.chars().any(char::is_control) {
        return None;
    }
    let escaped = raw.replace('\'', "'\\''");
    Some(format!("ssh -i '{escaped}' -o IdentitiesOnly=yes"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredCliAccount {
    pub provider: GitProvider,
    pub host: String,
    pub username: String,
    pub active: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DiscoverySnapshot {
    pub cli_accounts: Vec<DiscoveredCliAccount>,
    pub ssh_keys: Vec<PathBuf>,
    pub global_user_name: String,
    pub global_user_email: String,
}

/// Parse `gh auth status` output (both stdout and stderr across gh CLI versions).
pub fn parse_gh_auth_status(output: &str) -> Vec<DiscoveredCliAccount> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut current_index: Option<usize> = None;
    for raw_line in output.lines() {
        let line = raw_line.trim();
        // Matches e.g.:
        // "✓ Logged in to github.com account RebliNk17 (keyring)"
        // "Logged in to github.company.com as shai.cohen (oauth_token)"
        if let Some(pos) = line.find("Logged in to ") {
            let rest = &line[pos + "Logged in to ".len()..];
            let mut parts = rest.split_whitespace();
            let Some(host) = parts.next() else {
                continue;
            };
            let marker = parts.next().unwrap_or("");
            if marker != "account" && marker != "as" {
                continue;
            }
            let Some(raw_user) = parts.next() else {
                continue;
            };
            let username = raw_user
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != '.')
                .to_owned();
            let host = sanitized_host(host, "github.com");
            if !username.is_empty() && seen.insert((host.clone(), username.clone())) {
                out.push(DiscoveredCliAccount {
                    provider: GitProvider::GitHub,
                    host,
                    username,
                    active: false,
                });
                current_index = Some(out.len() - 1);
            }
        } else if line.contains("Active account:")
            && line.ends_with("true")
            && let Some(idx) = current_index
            && let Some(item) = out.get_mut(idx)
        {
            item.active = true;
        }
    }
    out
}

/// Parse `glab auth status` output.
#[cfg_attr(test, allow(dead_code))]
pub fn parse_glab_auth_status(output: &str) -> Vec<DiscoveredCliAccount> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if let Some(pos) = line.find("Logged in to ") {
            let rest = &line[pos + "Logged in to ".len()..];
            let mut parts = rest.split_whitespace();
            let Some(host) = parts.next() else {
                continue;
            };
            let marker = parts.next().unwrap_or("");
            if marker != "as" && marker != "account" {
                continue;
            }
            let Some(raw_user) = parts.next() else {
                continue;
            };
            let username = raw_user
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != '.')
                .to_owned();
            let host = sanitized_host(host, "gitlab.com");
            if !username.is_empty() && seen.insert((host.clone(), username.clone())) {
                out.push(DiscoveredCliAccount {
                    provider: GitProvider::GitLab,
                    host,
                    username,
                    active: true,
                });
            }
        }
    }
    out
}

/// Discover SSH private key paths inside `ssh_dir` (`*.pub` pairs + `config` `IdentityFile`s).
#[cfg_attr(test, allow(dead_code))]
pub fn discover_ssh_keys_in(ssh_dir: &Path) -> Vec<PathBuf> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    let home = dirs::home_dir();
    if let Ok(entries) = std::fs::read_dir(ssh_dir) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.extension().and_then(|e| e.to_str()) == Some("pub") {
                let private = path.with_extension("");
                if private.is_file() && seen.insert(private.clone()) {
                    keys.push(private);
                }
            }
        }
    }
    let config_path = ssh_dir.join("config");
    if let Ok(config) = std::fs::read_to_string(&config_path) {
        for line in config.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                continue;
            }
            let mut parts = trimmed.split_whitespace();
            if let Some(directive) = parts.next()
                && directive.eq_ignore_ascii_case("IdentityFile")
                && let Some(raw_target) = parts.next()
            {
                let unquoted = raw_target.trim_matches('"').trim_matches('\'');
                let expanded = if let Some(rest) = unquoted.strip_prefix("~/")
                    && let Some(h) = &home
                {
                    h.join(rest)
                } else {
                    PathBuf::from(unquoted)
                };
                if expanded.is_file() && seen.insert(expanded.clone()) {
                    keys.push(expanded);
                }
            }
        }
    }
    keys
}

#[cfg_attr(test, allow(dead_code))]
fn run_bounded_output(mut cmd: Command, timeout: Duration) -> Option<String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = crate::rpc::child_path() {
        cmd.env("PATH", path);
    }
    let mut child = cmd.spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let out = child.wait_with_output().ok()?;
                let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
                if !out.stderr.is_empty() {
                    if !combined.ends_with('\n') {
                        combined.push('\n');
                    }
                    combined.push_str(&String::from_utf8_lossy(&out.stderr));
                }
                return Some(combined);
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
}

/// Run off-thread to discover existing `gh`/`glab` accounts, `~/.ssh` keys, and global Git author.
#[cfg_attr(test, allow(dead_code))]
pub fn discover_system_git_accounts() -> DiscoverySnapshot {
    let mut snap = DiscoverySnapshot::default();
    if let Some(out) = run_bounded_output(
        {
            let mut c = Command::new("gh");
            c.args(["auth", "status"]);
            c
        },
        CLI_PROBE_TIMEOUT,
    ) {
        snap.cli_accounts.extend(parse_gh_auth_status(&out));
    }
    if let Some(out) = run_bounded_output(
        {
            let mut c = Command::new("glab");
            c.args(["auth", "status"]);
            c
        },
        CLI_PROBE_TIMEOUT,
    ) {
        snap.cli_accounts.extend(parse_glab_auth_status(&out));
    }
    if let Some(home) = dirs::home_dir() {
        snap.ssh_keys = discover_ssh_keys_in(&home.join(".ssh"));
    }
    if let Some(name) = run_bounded_output(
        {
            let mut c = Command::new("git");
            c.args(["config", "--global", "--get", "user.name"]);
            c
        },
        Duration::from_secs(2),
    ) {
        snap.global_user_name = sanitized_single_line(&name);
    }
    if let Some(email) = run_bounded_output(
        {
            let mut c = Command::new("git");
            c.args(["config", "--global", "--get", "user.email"]);
            c
        },
        Duration::from_secs(2),
    ) {
        snap.global_user_email = sanitized_single_line(&email);
    }
    snap
}

/// Verify an account's CLI and/or SSH authentication off-thread without mutating global config.
pub fn verify_git_account(account: &GitAccount) -> Result<String, String> {
    let mut verified = Vec::new();
    if let Some(user) = account
        .cli_account
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match resolve_cli_token_blocking(account.provider, &account.host, user) {
            Some(_) => verified.push(format!("{} CLI (@{user}) ready", account.provider.label())),
            None => {
                return Err(format!(
                    "Could not resolve {} token for @{user} on {}. Run `gh auth login` first.",
                    account.provider.label(),
                    account.host
                ));
            }
        }
    }
    if let Some(key) = &account.ssh_key_path {
        if !key.is_file() {
            return Err(format!("SSH key not found: {}", key.display()));
        }
        verified.push(format!(
            "SSH key ({}) present",
            key.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("private key")
        ));
    }
    if !account.author_name.trim().is_empty() && !account.author_email.trim().is_empty() {
        verified.push(format!(
            "Author: {} <{}>",
            account.author_name.trim(),
            account.author_email.trim()
        ));
    }
    if verified.is_empty() {
        Err("Configure at least a Git author, SSH key, or CLI account.".into())
    } else {
        Ok(verified.join(" · "))
    }
}

type TokenKey = (GitProvider, String, String);

static TOKEN_CACHE: LazyLock<RwLock<HashMap<TokenKey, (String, Instant)>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static TOKEN_IN_FLIGHT: LazyLock<Mutex<HashSet<TokenKey>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
static PATH_BINDINGS: LazyLock<RwLock<Vec<(PathBuf, GitAccount)>>> =
    LazyLock::new(|| RwLock::new(Vec::new()));

fn resolve_cli_token_blocking(provider: GitProvider, host: &str, user: &str) -> Option<String> {
    let clean_host = sanitized_host(host, provider.default_host());
    let clean_user = sanitized_single_line(user);
    if clean_user.is_empty() {
        return None;
    }
    let key = (provider, clean_host.clone(), clean_user.clone());
    if let Ok(cache) = TOKEN_CACHE.read()
        && let Some((tok, at)) = cache.get(&key)
        && at.elapsed() < TOKEN_CACHE_TTL
    {
        return Some(tok.clone());
    }
    let out = match provider {
        GitProvider::GitHub => {
            let mut c = Command::new("gh");
            c.args([
                "auth",
                "token",
                "--hostname",
                &clean_host,
                "--user",
                &clean_user,
            ]);
            c.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if let Some(path) = crate::rpc::child_path() {
                c.env("PATH", path);
            }
            let output = c.output().ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8(output.stdout).ok()?.trim().to_owned()
        }
        GitProvider::GitLab => {
            let mut c = Command::new("glab");
            c.args(["config", "get", "token", "--host", &clean_host]);
            c.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if let Some(path) = crate::rpc::child_path() {
                c.env("PATH", path);
            }
            let output = c.output().ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8(output.stdout).ok()?.trim().to_owned()
        }
        GitProvider::Custom => return None,
    };
    if out.is_empty() || out.chars().any(char::is_control) {
        return None;
    }
    if let Ok(mut cache) = TOKEN_CACHE.write() {
        cache.insert(key, (out.clone(), Instant::now()));
    }
    Some(out)
}

fn cached_or_warm_cli_token(account: &GitAccount, allow_blocking: bool) -> Option<String> {
    let user = account
        .cli_account
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())?;
    let clean_host = sanitized_host(&account.host, account.provider.default_host());
    let key = (account.provider, clean_host.clone(), user.to_owned());
    if let Ok(cache) = TOKEN_CACHE.read()
        && let Some((tok, at)) = cache.get(&key)
        && at.elapsed() < TOKEN_CACHE_TTL
    {
        return Some(tok.clone());
    }
    if allow_blocking {
        return resolve_cli_token_blocking(account.provider, &clean_host, user);
    }
    if let Ok(mut inflight) = TOKEN_IN_FLIGHT.lock()
        && inflight.insert(key.clone())
    {
        let provider = account.provider;
        let user_owned = user.to_owned();
        std::thread::spawn(move || {
            let _ = resolve_cli_token_blocking(provider, &clean_host, &user_owned);
            if let Ok(mut inflight) = TOKEN_IN_FLIGHT.lock() {
                inflight.remove(&key);
            }
        });
    }
    None
}

/// Publish current `(folder_or_worktree_root, GitAccount)` bindings from `Pui`.
pub fn sync_bindings(mut bindings: Vec<(PathBuf, GitAccount)>) {
    // Longest path prefix wins so nested worktrees/subfolders resolve accurately.
    bindings.sort_by(|a, b| b.0.as_os_str().len().cmp(&a.0.as_os_str().len()));
    for (_, acct) in &bindings {
        let _ = cached_or_warm_cli_token(acct, false);
    }
    if let Ok(mut guard) = PATH_BINDINGS.write() {
        *guard = bindings;
    }
}

pub fn account_for_path_in<'a>(
    bindings: &'a [(PathBuf, GitAccount)],
    path: &Path,
) -> Option<&'a GitAccount> {
    bindings
        .iter()
        .filter(|(prefix, _)| path.starts_with(prefix))
        .max_by_key(|(prefix, _)| prefix.as_os_str().len())
        .map(|(_, acct)| acct)
}

pub fn account_for_path(path: &Path) -> Option<GitAccount> {
    let guard = PATH_BINDINGS.read().ok()?;
    account_for_path_in(&guard, path).cloned()
}

/// Resolve all Git/SSH/CLI environment variables for a worker/subprocess running in `path`.
/// Safe to call from worker threads (`allow_blocking = true` resolves CLI token on first use).
pub fn env_for_path_blocking(path: &Path) -> BTreeMap<String, String> {
    #[cfg(test)]
    if PATH_BINDINGS.read().is_ok_and(|g| g.is_empty()) {
        return BTreeMap::new();
    }
    let Some(account) = account_for_path(path) else {
        return BTreeMap::new();
    };
    let token = cached_or_warm_cli_token(&account, !cfg!(test));
    account.build_process_env(token.as_deref())
}

/// Apply the Environment's pinned Git Account variables onto a `std::process::Command`.
pub fn apply_to_command(command: &mut Command, cwd: &Path) {
    for (k, v) in env_for_path_blocking(cwd) {
        if k != "PUI_GIT_SSH_KEY_PATH" {
            command.env(k, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gh_auth_status_extracts_multiple_accounts_and_active_flag() {
        let sample = "\
github.com
  ✓ Logged in to github.com account RebliNk17 (keyring)
  - Active account: true
  - Git operations protocol: ssh

  ✓ Logged in to github.com account shai-work (keyring)
  - Active account: false
  - Git operations protocol: https

github.enterprise.local
  ✓ Logged in to github.enterprise.local as shai.cohen (oauth_token)
  - Active account: true
";
        let accounts = parse_gh_auth_status(sample);
        assert_eq!(accounts.len(), 3);
        assert_eq!(accounts[0].host, "github.com");
        assert_eq!(accounts[0].username, "RebliNk17");
        assert!(accounts[0].active);
        assert_eq!(accounts[1].username, "shai-work");
        assert!(!accounts[1].active);
        assert_eq!(accounts[2].host, "github.enterprise.local");
        assert_eq!(accounts[2].username, "shai.cohen");
    }

    #[test]
    fn build_process_env_isolates_author_ssh_key_and_https_credentials() {
        let acct = GitAccount {
            id: "personal".into(),
            label: "Personal".into(),
            provider: GitProvider::GitHub,
            host: "github.com".into(),
            username: "RebliNk17".into(),
            author_name: "Shai Cohen".into(),
            author_email: "shai@personal.example".into(),
            ssh_key_path: Some(PathBuf::from("/Users/shai/.ssh/id_ed25519_personal")),
            cli_account: Some("RebliNk17".into()),
        };
        let env = acct.build_process_env(Some("gho_test_token_123"));
        assert_eq!(env.get("GIT_AUTHOR_NAME").unwrap(), "Shai Cohen");
        assert_eq!(env.get("GIT_COMMITTER_NAME").unwrap(), "Shai Cohen");
        assert_eq!(
            env.get("GIT_AUTHOR_EMAIL").unwrap(),
            "shai@personal.example"
        );
        assert_eq!(
            env.get("GIT_SSH_COMMAND").unwrap(),
            "ssh -i '/Users/shai/.ssh/id_ed25519_personal' -o IdentitiesOnly=yes"
        );
        assert_eq!(env.get("GH_TOKEN").unwrap(), "gho_test_token_123");
        assert_eq!(env.get("GH_HOST").unwrap(), "github.com");
        assert_eq!(env.get("GIT_CONFIG_COUNT").unwrap(), "2");
        assert_eq!(
            env.get("GIT_CONFIG_KEY_0").unwrap(),
            "credential.https://github.com.helper"
        );
        assert_eq!(env.get("GIT_CONFIG_VALUE_0").unwrap(), "");
        assert_eq!(
            env.get("GIT_CONFIG_VALUE_1").unwrap(),
            "!gh auth git-credential"
        );
    }

    #[test]
    fn longest_prefix_binding_matches_nested_subfolders_and_worktrees() {
        let personal = GitAccount {
            id: "p".into(),
            username: "RebliNk17".into(),
            ..Default::default()
        };
        let work = GitAccount {
            id: "w".into(),
            username: "shai-work".into(),
            ..Default::default()
        };
        let bindings = vec![
            (PathBuf::from("/Users/shai/git"), work.clone()),
            (PathBuf::from("/Users/shai/git/oss-fork"), personal.clone()),
        ];
        assert_eq!(
            account_for_path_in(&bindings, Path::new("/Users/shai/git/corp-api/src"))
                .unwrap()
                .username,
            "shai-work"
        );
        assert_eq!(
            account_for_path_in(
                &bindings,
                Path::new("/Users/shai/git/oss-fork/.worktrees/feature-a")
            )
            .unwrap()
            .username,
            "RebliNk17"
        );
        assert!(account_for_path_in(&bindings, Path::new("/tmp/unrelated")).is_none());
    }
}
