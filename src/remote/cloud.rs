//! Pure-stdlib client for connecting Pui Desktop to a headless `pui-daemon` cloud host
//! (e.g. Oracle Cloud Always Free VM over Tailscale) for explicit credential sync,
//! dedicated revocable Git SSH key provisioning, and remote repo cloning.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudHostConfig {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub token: String,
    pub tls: bool,
}

pub const PLAYWRIGHT_RESEARCH_MCP: &str = "playwright-research";

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct CloudRepoItem {
    pub full_name: String,
    pub name: String,
    pub git_remote: String,
    pub private: bool,
    pub cloned: bool,
    pub path: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct CloudCatalogProject {
    pub name: String,
    pub git_remote: String,
    pub cloned: bool,
    pub path: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CloudHostHealth {
    pub host_type: Option<String>,
    pub driver: Option<String>,
    pub slack_enabled: bool,
}

impl CloudHostHealth {
    pub fn is_cloud_hub(&self) -> bool {
        self.host_type.as_deref() == Some("cloud_hub")
    }

    pub fn sandbox_summary(&self) -> String {
        match self.driver.as_deref() {
            Some("k8s") => "Kubernetes · per-dev Pod & PVC".to_owned(),
            Some("docker") => "Docker · per-dev container & volume".to_owned(),
            Some("process") => "Process · per-dev local sandbox".to_owned(),
            _ => "Multi-developer Cloud Hub".to_owned(),
        }
    }

    pub fn slack_summary(&self) -> String {
        if self.slack_enabled {
            "Socket Mode · @Pui & /pui active".to_owned()
        } else {
            "Disabled on hub (set SLACK_* tokens)".to_owned()
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CloudAdminStatus {
    pub has_pi_auth: bool,
    pub pi_auth_providers: Vec<String>,
    pub has_git_ssh_key: bool,
    pub git_key_mode: Option<String>,
    pub git_public_key: Option<String>,
    /// `Some(false)` when the cloud key exists but GitHub rejects it (not registered).
    pub github_ssh_ok: Option<bool>,
    pub git_user_name: Option<String>,
    pub git_user_email: Option<String>,
    pub skills: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub service_creds: Vec<String>,
    pub catalog_projects: Vec<CloudCatalogProject>,
    pub projects: Vec<String>,
    pub workspaces_dir: String,
    /// Populated from `GET /v1/health` so Desktop can detect a `pui-hub` cluster + Slack Bot.
    pub health: CloudHostHealth,
}

#[derive(Clone, Debug)]
pub struct LocalMcpItem {
    pub name: String,
    pub blocked_on_cloud: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LocalServiceCred {
    pub id: String,
    pub label: String,
    pub scope: String,
    pub path: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GitAuthChoice {
    #[default]
    DedicatedCloudKey,
    CopyMacKey,
}

#[derive(Clone, Debug)]
pub struct LocalSshKeyInfo {
    pub path: PathBuf,
    pub label: String,
    pub unencrypted: bool,
}

#[derive(Clone, Debug)]
pub struct CloudActionNotice {
    pub title: String,
    pub detail: String,
    pub copy_text: Option<String>,
    pub open_url: Option<String>,
    pub open_label: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CloudSyncReport {
    pub title: String,
    pub summary: String,
    pub action_needed: Option<CloudActionNotice>,
}

#[derive(Clone, Debug, Default)]
pub struct LocalSyncInventory {
    pub providers: Vec<String>,
    pub mcps: Vec<LocalMcpItem>,
    pub skills: Vec<String>,
    pub service_creds: Vec<LocalServiceCred>,
    pub mac_ssh_key: Option<LocalSshKeyInfo>,
    pub local_projects: Vec<CloudCatalogProject>,
    pub git_remote: Option<String>,
    pub project_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudSyncPlan {
    pub providers: BTreeSet<String>,
    pub setup_git_ssh: bool,
    pub git_auth_choice: GitAuthChoice,
    pub add_playwright_research: bool,
    pub mcps: BTreeSet<String>,
    pub skills: BTreeSet<String>,
    pub service_creds: BTreeSet<String>,
    pub sync_projects: bool,
    pub clone_current_repo: bool,
}

impl CloudSyncPlan {
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
            && !self.setup_git_ssh
            && !self.add_playwright_research
            && self.mcps.is_empty()
            && self.skills.is_empty()
            && self.service_creds.is_empty()
            && !self.sync_projects
            && !self.clone_current_repo
    }

    /// Builds a plan reflecting what is currently shared on the cloud host.
    /// On a fresh unconfigured host (`status == None`), suggests sensible defaults
    /// (local providers + dedicated Git SSH + project catalog) while keeping services/skills opt-in.
    pub fn from_live_state(inv: &LocalSyncInventory, status: Option<&CloudAdminStatus>) -> Self {
        let mut plan = Self::default();
        let Some(st) = status else {
            for p in &inv.providers {
                plan.providers.insert(p.clone());
            }
            plan.setup_git_ssh = true;
            plan.sync_projects = !inv.local_projects.is_empty();
            return plan;
        };

        let cloud_provs: BTreeSet<&str> = st.pi_auth_providers.iter().map(String::as_str).collect();
        for p in &inv.providers {
            if cloud_provs.contains(p.as_str()) {
                plan.providers.insert(p.clone());
            }
        }
        // A key GitHub rejects is not "in sync": leave it unchecked so selecting it re-runs
        // registration (and surfaces the copy-key notice when `gh` cannot register it).
        plan.setup_git_ssh = st.has_git_ssh_key && st.github_ssh_ok != Some(false);
        plan.git_auth_choice = if st.git_key_mode.as_deref() == Some("copied") {
            GitAuthChoice::CopyMacKey
        } else {
            GitAuthChoice::DedicatedCloudKey
        };

        let cloud_svcs: BTreeSet<&str> = st.service_creds.iter().map(String::as_str).collect();
        for cred in &inv.service_creds {
            if cloud_svcs.contains(cred.id.as_str()) {
                plan.service_creds.insert(cred.id.clone());
            }
        }

        let cloud_mcps: BTreeSet<&str> = st.mcp_servers.iter().map(String::as_str).collect();
        plan.add_playwright_research = cloud_mcps.contains(PLAYWRIGHT_RESEARCH_MCP);
        for mcp in &inv.mcps {
            if !mcp.blocked_on_cloud && cloud_mcps.contains(mcp.name.as_str()) {
                plan.mcps.insert(mcp.name.clone());
            }
        }

        let cloud_skills: BTreeSet<&str> = st.skills.iter().map(String::as_str).collect();
        for s in &inv.skills {
            if cloud_skills.contains(s.as_str()) {
                plan.skills.insert(s.clone());
            }
        }
        plan.sync_projects = !st.catalog_projects.is_empty();

        plan
    }
}

#[derive(Clone, Debug)]
pub struct CloudGitResult {
    pub public_key: String,
    pub registered_on_github: bool,
}

pub fn parse_pairing_uri(input: &str) -> Result<CloudHostConfig, String> {
    let trimmed = input.trim();
    let Some(rest) = trimmed.strip_prefix("pui://pair?") else {
        return Err("Expected a pui://pair?... link from `pui-daemon`.".into());
    };
    let mut host = String::new();
    let mut port: u16 = 4817;
    let mut token = String::new();
    let mut name = "pui-cloud".to_owned();
    let mut tls = false;

    for pair in rest.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let val = url_decode(v);
        match k {
            "host" => host = val.trim().to_owned(),
            "port" => {
                if let Ok(p) = val.parse::<u16>() {
                    if p > 0 {
                        port = p;
                    }
                }
            }
            "token" => token = val.trim().to_owned(),
            "name" if !val.trim().is_empty() => name = val.trim().to_owned(),
            "tls" => tls = val == "1" || val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if host.is_empty() {
        return Err("Pairing link is missing `host`.".into());
    }
    if token.is_empty() {
        return Err("Pairing link is missing `token`.".into());
    }
    Ok(CloudHostConfig {
        name,
        host,
        port,
        token,
        tls,
    })
}

/// Reconstructs the `pui://pair?...` URI for this cloud host so Pui Mobile can scan or paste it.
pub fn pairing_uri(cfg: &CloudHostConfig) -> String {
    let encoded_name = percent_encode_component(&cfg.name);
    format!(
        "pui://pair?v=1&host={}&port={}&token={}&name={}&tls={}",
        cfg.host,
        cfg.port,
        cfg.token,
        encoded_name,
        if cfg.tls { 1 } else { 0 }
    )
}

pub fn percent_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode_chunked_body(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((size_line, after_size)) = rest.split_once("\r\n") {
        let hex = size_line.split(';').next().unwrap_or("").trim();
        let Ok(len) = usize::from_str_radix(hex, 16) else {
            break;
        };
        if len == 0 {
            break;
        }
        if after_size.len() < len {
            out.push_str(after_size);
            break;
        }
        out.push_str(&after_size[..len]);
        rest = after_size[len..]
            .strip_prefix("\r\n")
            .unwrap_or(&after_size[len..]);
    }
    out
}

fn https_request_json_via_curl(
    cfg: &CloudHostConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<(u16, Value), String> {
    let url = if cfg.port == 443 {
        format!("https://{}{path}", cfg.host)
    } else {
        format!("https://{}:{}{path}", cfg.host, cfg.port)
    };
    let payload = body
        .map(|b| serde_json::to_vec(b).unwrap_or_default())
        .unwrap_or_default();

    // Pass Authorization header via a 0600 temp curl config file so the token is never in `ps`.
    let cfg_file = std::env::temp_dir().join(format!(
        "pui-cloud-curl-{}-{}.cfg",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let mut cfg_contents = format!("header = \"Authorization: Bearer {}\"\n", cfg.token);
    if body.is_some() {
        cfg_contents.push_str("header = \"Content-Type: application/json\"\n");
    }
    std::fs::write(&cfg_file, cfg_contents)
        .map_err(|e| format!("Could not prepare HTTPS request config: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&cfg_file, std::fs::Permissions::from_mode(0o600));
    }

    let mut cmd = std::process::Command::new("/usr/bin/curl");
    cmd.args([
        "-sS",
        "--max-time",
        &timeout.as_secs().to_string(),
        "-X",
        method,
        "-K",
        cfg_file.to_string_lossy().as_ref(),
        "-w",
        "\n%{http_code}",
    ]);
    if body.is_some() {
        cmd.args(["--data-binary", "@-"]);
    }
    cmd.arg(&url)
        .stdin(if body.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let child_res = cmd.spawn();
    let output_res = match child_res {
        Ok(mut child) => {
            if body.is_some()
                && let Some(mut stdin) = child.stdin.take()
            {
                let _ = stdin.write_all(&payload);
            }
            child
                .wait_with_output()
                .map_err(|e| format!("HTTPS request failed: {e}"))
        }
        Err(e) => Err(format!(
            "Could not invoke /usr/bin/curl for HTTPS sync: {e}"
        )),
    };
    let _ = std::fs::remove_file(&cfg_file);
    let output = output_res?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            format!("Could not connect to {url} over HTTPS.")
        } else {
            format!("HTTPS request to {} failed: {stderr}", cfg.host)
        });
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let (body_str, code_str) = raw.rsplit_once('\n').unwrap_or(("", raw.trim()));
    let status = code_str.trim().parse::<u16>().unwrap_or(500);
    let trimmed = body_str.trim();
    let parsed: Value = if trimmed.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(trimmed)
            .map_err(|e| format!("Invalid JSON response from cloud host (HTTP {status}): {e}"))?
    };
    if !(200..300).contains(&status) {
        let msg = parsed["error"]
            .as_str()
            .unwrap_or("Cloud host returned an unexpected response.");
        return Err(format!("HTTP {status}: {msg}"));
    }
    Ok((status, parsed))
}

fn http_request_json(
    cfg: &CloudHostConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<(u16, Value), String> {
    http_request_json_within(cfg, method, path, body, Duration::from_secs(30))
}

fn http_request_json_within(
    cfg: &CloudHostConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<(u16, Value), String> {
    if cfg.tls {
        return https_request_json_via_curl(cfg, method, path, body, timeout);
    }
    let addr = format!("{}:{}", cfg.host, cfg.port);
    let mut stream = TcpStream::connect(&addr)
        .map_err(|e| format!("Could not connect to {addr} over Tailscale: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let payload = body
        .map(|b| serde_json::to_vec(b).unwrap_or_default())
        .unwrap_or_default();

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n",
        cfg.token
    );
    if body.is_some() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .and_then(|_| {
            if !payload.is_empty() {
                stream.write_all(&payload)?;
            }
            stream.flush()
        })
        .map_err(|e| format!("Failed sending request to {addr}: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("Failed reading response from {addr}: {e}"))?;
    let text = String::from_utf8_lossy(&raw);
    let Some((head, body_str)) = text.split_once("\r\n\r\n") else {
        return Err("Malformed HTTP response from cloud host.".into());
    };
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(500);
    let is_chunked = head.lines().any(|l| {
        let lower = l.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });
    let decoded_body = if is_chunked {
        decode_chunked_body(body_str)
    } else {
        body_str.to_owned()
    };
    let trimmed = decoded_body.trim();
    let parsed: Value = if trimmed.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(trimmed)
            .map_err(|e| format!("Invalid JSON response from cloud host (HTTP {status}): {e}"))?
    };
    if !(200..300).contains(&status) {
        let msg = parsed["error"]
            .as_str()
            .unwrap_or("Cloud host returned an unexpected response.");
        return Err(format!("HTTP {status}: {msg}"));
    }
    Ok((status, parsed))
}

pub fn fetch_health(cfg: &CloudHostConfig) -> CloudHostHealth {
    http_request_json(cfg, "GET", "/v1/health", None)
        .ok()
        .and_then(|(_, val)| serde_json::from_value::<CloudHostHealth>(val).ok())
        .unwrap_or_default()
}

pub fn fetch_status(cfg: &CloudHostConfig) -> Result<CloudAdminStatus, String> {
    let (_, val) = http_request_json(cfg, "GET", "/v1/admin/status", None)?;
    let mut status: CloudAdminStatus =
        serde_json::from_value(val).map_err(|e| format!("Invalid cloud status payload: {e}"))?;
    status.health = fetch_health(cfg);
    Ok(status)
}

/// Like [`fetch_status`] but asks the daemon to re-probe GitHub SSH access immediately.
pub fn fetch_status_fresh(cfg: &CloudHostConfig) -> Result<CloudAdminStatus, String> {
    let (_, val) = http_request_json(cfg, "GET", "/v1/admin/status?refresh=1", None)?;
    let mut status: CloudAdminStatus =
        serde_json::from_value(val).map_err(|e| format!("Invalid cloud status payload: {e}"))?;
    status.health = fetch_health(cfg);
    Ok(status)
}

fn candidate_pi_agent_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    if let Ok(dir) = std::env::var("PI_CODING_AGENT_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            dirs_out.push(p);
        }
    }
    if let Some(data_dir) = dirs::data_local_dir() {
        let managed = data_dir.join("pui").join("pi-agent");
        if managed.is_dir() && !dirs_out.contains(&managed) {
            dirs_out.push(managed);
        }
    }
    if let Some(home) = dirs::home_dir() {
        let legacy = home.join(".pi").join("agent");
        if legacy.is_dir() && !dirs_out.contains(&legacy) {
            dirs_out.push(legacy);
        }
    }
    dirs_out
}

fn local_pi_file(filename: &str) -> Option<PathBuf> {
    for dir in candidate_pi_agent_dirs() {
        let p = dir.join(filename);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn local_skills_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = dirs::home_dir() {
        let agents_skills = home.join(".agents").join("skills");
        if agents_skills.is_dir() {
            out.push(agents_skills);
        }
    }
    for dir in candidate_pi_agent_dirs() {
        let s = dir.join("skills");
        if s.is_dir() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn read_local_mcp_map() -> serde_json::Map<String, Value> {
    let Some(mcp_path) = local_pi_file("mcp.json") else {
        return serde_json::Map::new();
    };
    let Ok(raw) = std::fs::read_to_string(&mcp_path) else {
        return serde_json::Map::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return serde_json::Map::new();
    };
    if let Some(obj) = val.get("mcpServers").and_then(Value::as_object) {
        obj.clone()
    } else if let Some(obj) = val.as_object() {
        obj.clone()
    } else {
        serde_json::Map::new()
    }
}

fn classify_local_only_mcp(name: &str, cfg: &Value) -> (bool, Option<String>) {
    let lower = name.to_ascii_lowercase();
    let blob = cfg.to_string().to_ascii_lowercase();
    if lower.contains("browser") || blob.contains("browsermcp") || blob.contains("chrome") {
        return (
            true,
            Some(
                "Blocked on cloud — controls local desktop Chrome; use Headless Playwright instead"
                    .into(),
            ),
        );
    }
    if blob.contains("/users/") || blob.contains("/applications/") || blob.contains("osascript") {
        return (false, Some("References a local macOS path".into()));
    }
    (false, None)
}

fn discover_local_service_creds() -> Vec<LocalServiceCred> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let candidates: Vec<(&str, &str, &str, Vec<PathBuf>)> = vec![
        (
            "gh",
            "GitHub CLI (gh)",
            "PRs, issues, CI checks & releases",
            vec![home.join(".config").join("gh").join("hosts.yml")],
        ),
        (
            "railway",
            "Railway",
            "Deploy & manage Railway projects/services",
            vec![home.join(".railway").join("config.json")],
        ),
        (
            "render",
            "Render",
            "Deploy & manage Render services",
            vec![
                home.join(".render").join("cli.yaml"),
                home.join(".config").join("render").join("cli.yaml"),
            ],
        ),
        (
            "vercel",
            "Vercel",
            "Deploy & manage Vercel projects",
            vec![
                home.join("Library")
                    .join("Application Support")
                    .join("com.vercel.cli")
                    .join("auth.json"),
                home.join(".config").join("vercel").join("auth.json"),
            ],
        ),
        (
            "fly",
            "Fly.io",
            "Deploy & manage Fly apps",
            vec![home.join(".fly").join("config.yml")],
        ),
        (
            "wrangler",
            "Cloudflare Wrangler",
            "Deploy Cloudflare Workers/Pages",
            vec![
                home.join("Library")
                    .join("Preferences")
                    .join(".wrangler")
                    .join("config")
                    .join("default.toml"),
                home.join(".config")
                    .join(".wrangler")
                    .join("config")
                    .join("default.toml"),
            ],
        ),
        (
            "npm",
            "npm registry",
            "Publish or install private npm packages",
            vec![home.join(".npmrc")],
        ),
    ];

    let mut found = Vec::new();
    for (id, label, scope, paths) in candidates {
        if let Some(p) = paths.into_iter().find(|p| p.is_file()) {
            if id == "npm" {
                let has_token = std::fs::read_to_string(&p)
                    .map(|s| s.contains("_authToken") || s.contains("_auth="))
                    .unwrap_or(false);
                if !has_token {
                    continue;
                }
            }
            found.push(LocalServiceCred {
                id: id.into(),
                label: label.into(),
                scope: scope.into(),
                path: p,
            });
        }
    }
    found
}

fn discover_local_ssh_key() -> Option<LocalSshKeyInfo> {
    let home = dirs::home_dir()?;
    let ssh_dir = home.join(".ssh");
    let mut candidates: Vec<PathBuf> = vec![ssh_dir.join("id_ed25519"), ssh_dir.join("id_rsa")];
    if let Ok(rd) = std::fs::read_dir(&ssh_dir) {
        let mut extras: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                        !n.ends_with(".pub")
                            && n.to_ascii_lowercase().contains("github")
                            && !candidates.contains(p)
                    })
            })
            .collect();
        extras.sort();
        candidates.extend(extras);
    }

    let mut fallback_encrypted: Option<LocalSshKeyInfo> = None;
    for p in candidates {
        if !p.is_file() {
            continue;
        }
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "key".into());
        let unencrypted = Command::new("ssh-keygen")
            .args(["-y", "-P", "", "-f"])
            .arg(&p)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let info = LocalSshKeyInfo {
            path: p,
            label: format!("~/.ssh/{name}"),
            unencrypted,
        };
        if unencrypted {
            return Some(info);
        }
        if fallback_encrypted.is_none() {
            fallback_encrypted = Some(info);
        }
    }
    fallback_encrypted
}

pub fn discover_local_git_projects(known_paths: &[PathBuf]) -> Vec<CloudCatalogProject> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for dir in known_paths {
        if !dir.is_dir() {
            continue;
        }
        let Some(remote) = Command::new("git")
            .args(["remote", "get-url", "origin"])
            .current_dir(dir)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name = dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "repo".into());
        if seen.insert(name.to_ascii_lowercase()) {
            out.push(CloudCatalogProject {
                name,
                git_remote: remote,
                cloned: false,
                path: None,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn sync_catalog_projects(
    cfg: &CloudHostConfig,
    projects: &[CloudCatalogProject],
) -> Result<Vec<CloudCatalogProject>, String> {
    let payload: Vec<Value> = projects
        .iter()
        .map(|p| json!({ "name": p.name, "git_remote": p.git_remote }))
        .collect();
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/admin/sync-projects",
        Some(&json!({ "projects": payload })),
    )?;
    let synced: Vec<CloudCatalogProject> =
        serde_json::from_value(res["catalog_projects"].clone()).unwrap_or_default();
    Ok(synced)
}

/// Anthropic Pro/Max OAuth uses single-use rotating refresh tokens: copying the same
/// credential to two hosts causes whichever host refreshes first to revoke the other.
/// Cloud hosts should use a dedicated sign-in (`push_single_provider_auth`) instead.
pub fn is_single_use_oauth_provider(provider_id: &str, cred: &Value) -> bool {
    let is_anthropic = provider_id == "anthropic" || provider_id.starts_with("anthropic~");
    is_anthropic && cred["type"].as_str() == Some("oauth")
}

pub fn push_single_provider_auth(
    cfg: &CloudHostConfig,
    provider_id: &str,
    cred: &Value,
) -> Result<Vec<String>, String> {
    let mut map = serde_json::Map::new();
    map.insert(provider_id.to_owned(), cred.clone());
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/admin/sync-auth",
        Some(&json!({ "auth": Value::Object(map), "merge": true })),
    )?;
    let providers = res["providers"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(providers)
}

pub fn discover_local_inventory(cwd: &Path, known_projects: &[PathBuf]) -> LocalSyncInventory {
    let mut providers = Vec::new();
    if let Some(auth_path) = local_pi_file("auth.json") {
        if let Ok(raw) = std::fs::read_to_string(&auth_path) {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                providers = map
                    .iter()
                    .filter(|(k, v)| !is_single_use_oauth_provider(k, v))
                    .map(|(k, _)| k.clone())
                    .collect();
                providers.sort();
            }
        }
    }

    let mut mcps: Vec<LocalMcpItem> = read_local_mcp_map()
        .into_iter()
        .map(|(name, cfg)| {
            let (blocked_on_cloud, reason) = classify_local_only_mcp(&name, &cfg);
            LocalMcpItem {
                name,
                blocked_on_cloud,
                reason,
            }
        })
        .collect();
    mcps.sort_by(|a, b| a.name.cmp(&b.name));

    let mut skill_set = BTreeSet::new();
    for dir in local_skills_dirs() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for ent in rd.flatten() {
                if ent.file_type().is_ok_and(|t| t.is_dir()) {
                    let name = ent.file_name().to_string_lossy().into_owned();
                    if !name.starts_with('.') {
                        skill_set.insert(name);
                    }
                }
            }
        }
    }
    let skills: Vec<String> = skill_set.into_iter().collect();

    let git_remote = Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(cwd)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());

    let project_name = cwd
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".into());

    let mut all_paths = vec![cwd.to_path_buf()];
    for p in known_projects {
        if !all_paths.contains(p) {
            all_paths.push(p.clone());
        }
    }

    LocalSyncInventory {
        providers,
        mcps,
        skills,
        service_creds: discover_local_service_creds(),
        mac_ssh_key: discover_local_ssh_key(),
        local_projects: discover_local_git_projects(&all_paths),
        git_remote,
        project_name,
    }
}

pub fn sync_selected_pi_auth(
    cfg: &CloudHostConfig,
    selected: &BTreeSet<String>,
    replace: bool,
) -> Result<Vec<String>, String> {
    if selected.is_empty() {
        if !replace {
            return Ok(Vec::new());
        }
        let (_, _) = http_request_json(
            cfg,
            "POST",
            "/v1/admin/sync-auth",
            Some(&json!({ "auth": {}, "merge": false })),
        )?;
        return Ok(Vec::new());
    }
    let auth_path = local_pi_file("auth.json")
        .ok_or_else(|| "No local Pi provider logins found.".to_owned())?;
    let raw = std::fs::read_to_string(&auth_path)
        .map_err(|e| format!("Could not read {}: {e}", auth_path.display()))?;
    let Value::Object(all_map) = serde_json::from_str::<Value>(&raw)
        .map_err(|e| format!("Invalid JSON in {}: {e}", auth_path.display()))?
    else {
        return Err("Local auth.json is not a JSON object.".into());
    };
    let mut filtered = serde_json::Map::new();
    for (k, v) in all_map {
        if selected.contains(&k) && !is_single_use_oauth_provider(&k, &v) {
            filtered.insert(k, v);
        }
    }
    // Always merge so dedicated cloud-only OAuth logins (like Claude Pro/Max on pui-cloud)
    // are never wiped out by a Mac -> Cloud sync.
    let _ = replace;
    if filtered.is_empty() {
        return Ok(Vec::new());
    }
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/admin/sync-auth",
        Some(&json!({ "auth": Value::Object(filtered), "merge": true })),
    )?;
    let providers = res["providers"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(providers)
}

pub fn sync_selected_mcps(
    cfg: &CloudHostConfig,
    selected: &BTreeSet<String>,
    add_playwright_research: bool,
    replace: bool,
) -> Result<Vec<String>, String> {
    if selected.is_empty() && !add_playwright_research && !replace {
        return Ok(Vec::new());
    }
    let all = read_local_mcp_map();
    let mut filtered = serde_json::Map::new();
    for (k, v) in all {
        if selected.contains(&k) {
            let (blocked, _) = classify_local_only_mcp(&k, &v);
            if !blocked {
                filtered.insert(k, v);
            }
        }
    }
    if add_playwright_research {
        filtered.insert(
            PLAYWRIGHT_RESEARCH_MCP.to_owned(),
            json!({
                "command": "npx",
                "args": ["-y", "@playwright/mcp@latest", "--headless", "--isolated"],
            }),
        );
    }
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/admin/sync-mcps",
        Some(&json!({ "mcpServers": Value::Object(filtered), "merge": !replace })),
    )?;
    let servers = res["mcp_servers"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(servers)
}

/// On macOS, `gh` stores its OAuth token in Keychain so `~/.config/gh/hosts.yml` has no
/// `oauth_token:` line. Materialize the token into a Linux-compatible `hosts.yml` so headless
/// Ubuntu doesn't fail looking for `org.freedesktop.secrets`.
fn materialize_gh_hosts_yml(existing: &str) -> String {
    if existing.contains("oauth_token:") {
        return existing.to_owned();
    }
    let token = Command::new("gh")
        .args(["auth", "token", "--hostname", "github.com"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());
    let Some(token) = token else {
        return existing.to_owned();
    };
    let mut lines: Vec<String> = existing.lines().map(str::to_owned).collect();
    if let Some(idx) = lines.iter().position(|l| l.trim() == "github.com:") {
        lines.insert(idx + 1, format!("    oauth_token: {token}"));
        let mut out = lines.join("\n");
        out.push('\n');
        out
    } else {
        format!("github.com:\n    oauth_token: {token}\n    git_protocol: https\n")
    }
}

pub fn sync_selected_service_creds(
    cfg: &CloudHostConfig,
    add_ids: &BTreeSet<String>,
    remove_ids: &BTreeSet<String>,
) -> Result<Vec<String>, String> {
    if add_ids.is_empty() && remove_ids.is_empty() {
        return Ok(Vec::new());
    }
    let available = discover_local_service_creds();
    let mut payload = Vec::new();
    for cred in available {
        if add_ids.contains(&cred.id) {
            if let Ok(raw) = std::fs::read_to_string(&cred.path) {
                let content = if cred.id == "gh" {
                    materialize_gh_hosts_yml(&raw)
                } else {
                    raw
                };
                if !content.trim().is_empty() {
                    payload.push(json!({
                        "id": cred.id,
                        "content": content,
                    }));
                }
            }
        }
    }
    let remove_list: Vec<&String> = remove_ids.iter().collect();
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/admin/sync-service-creds",
        Some(&json!({ "credentials": payload, "remove": remove_list })),
    )?;
    let synced = res["service_creds"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(synced)
}

fn collect_skill_text_files(root: &Path, dir: &Path, out: &mut Vec<Value>) {
    if out.len() >= 30 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        if out.len() >= 30 {
            break;
        }
        let path = ent.path();
        let name = ent.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "node_modules" {
            continue;
        }
        if ent.file_type().is_ok_and(|t| t.is_dir()) {
            collect_skill_text_files(root, &path, out);
        } else if ent.file_type().is_ok_and(|t| t.is_file()) {
            if let Ok(meta) = ent.metadata() {
                if meta.len() > 200 * 1024 {
                    continue;
                }
            }
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Ok(rel) = path.strip_prefix(root) {
                    out.push(json!({
                        "path": rel.to_string_lossy().replace('\\', "/"),
                        "content": content,
                    }));
                }
            }
        }
    }
}

pub fn sync_selected_skills(
    cfg: &CloudHostConfig,
    add_skills: &BTreeSet<String>,
    remove_skills: &BTreeSet<String>,
) -> Result<Vec<String>, String> {
    if add_skills.is_empty() && remove_skills.is_empty() {
        return Ok(Vec::new());
    }
    let mut bundles = Vec::new();
    let dirs = local_skills_dirs();
    for skill_name in add_skills {
        let Some(skill_dir) = dirs.iter().map(|d| d.join(skill_name)).find(|p| p.is_dir()) else {
            continue;
        };
        let mut files = Vec::new();
        collect_skill_text_files(&skill_dir, &skill_dir, &mut files);
        if !files.is_empty() {
            bundles.push(json!({
                "name": skill_name,
                "files": files,
            }));
        }
    }
    let remove_list: Vec<&String> = remove_skills.iter().collect();
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/admin/sync-skills",
        Some(&json!({ "skills": bundles, "remove": remove_list })),
    )?;
    let synced = res["skills"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(synced)
}

pub fn remove_cloud_git_key(cfg: &CloudHostConfig) -> Result<(), String> {
    http_request_json(
        cfg,
        "POST",
        "/v1/admin/git-setup",
        Some(&json!({ "remove": true })),
    )?;
    Ok(())
}

pub fn copy_mac_ssh_key_to_cloud(cfg: &CloudHostConfig) -> Result<(), String> {
    let key_info = discover_local_ssh_key().ok_or_else(|| {
        "No local SSH key found at ~/.ssh/id_ed25519 or ~/.ssh/id_rsa.".to_owned()
    })?;
    if !key_info.unencrypted {
        return Err(format!(
            "{} is passphrase-protected and cannot be used unattended on a headless cloud host. Use a dedicated cloud key instead.",
            key_info.label
        ));
    }
    let private_key = std::fs::read_to_string(&key_info.path)
        .map_err(|e| format!("Could not read {}: {e}", key_info.label))?;
    let pub_path = PathBuf::from(format!("{}.pub", key_info.path.display()));
    let public_key = std::fs::read_to_string(&pub_path).ok();
    let user_name = local_git_config("user.name");
    let user_email = local_git_config("user.email");
    http_request_json(
        cfg,
        "POST",
        "/v1/admin/git-setup",
        Some(&json!({
            "user_name": user_name,
            "user_email": user_email,
            "private_key": private_key,
            "public_key": public_key,
        })),
    )?;
    Ok(())
}

pub fn execute_selective_sync(
    cfg: &CloudHostConfig,
    cwd: &Path,
    known_projects: &[PathBuf],
    initial: &CloudSyncPlan,
    plan: &CloudSyncPlan,
    force_resync: bool,
) -> Result<CloudSyncReport, String> {
    let mut added_parts = Vec::new();
    let mut removed_parts = Vec::new();
    let mut action_needed: Option<CloudActionNotice> = None;

    // 1. Provider logins
    if force_resync || plan.providers != initial.providers {
        if plan.providers.is_empty() && !initial.providers.is_empty() {
            sync_selected_pi_auth(cfg, &plan.providers, true)?;
            removed_parts.push("providers".into());
        } else if !plan.providers.is_empty() {
            let provs = sync_selected_pi_auth(cfg, &plan.providers, true)?;
            added_parts.push(format!("{} provider(s)", provs.len()));
        }
    }

    // 2. Git SSH key
    let git_changed = plan.setup_git_ssh != initial.setup_git_ssh
        || (plan.setup_git_ssh && plan.git_auth_choice != initial.git_auth_choice);
    if force_resync || git_changed {
        if !plan.setup_git_ssh && initial.setup_git_ssh {
            remove_cloud_git_key(cfg)?;
            removed_parts.push("Git SSH key".into());
        } else if plan.setup_git_ssh {
            match plan.git_auth_choice {
                GitAuthChoice::CopyMacKey => {
                    copy_mac_ssh_key_to_cloud(cfg)?;
                    added_parts.push("Mac SSH key".into());
                }
                GitAuthChoice::DedicatedCloudKey => {
                    let git_res = setup_git_and_register_github(cfg)?;
                    if git_res.registered_on_github {
                        added_parts.push("Git SSH".into());
                    } else {
                        added_parts.push("Git SSH key".into());
                        action_needed = Some(CloudActionNotice {
                            title: "Add cloud SSH key to GitHub".into(),
                            detail: "Public key copied — paste once in GitHub SSH settings to enable auto-clone.".into(),
                            copy_text: Some(git_res.public_key),
                            open_url: Some("https://github.com/settings/ssh/new".into()),
                            open_label: Some("Open GitHub SSH".into()),
                        });
                    }
                }
            }
        }
    }

    // 3. Research browser & MCPs
    let mcps_changed = plan.mcps != initial.mcps
        || plan.add_playwright_research != initial.add_playwright_research;
    if force_resync || mcps_changed {
        sync_selected_mcps(cfg, &plan.mcps, plan.add_playwright_research, true)?;
        if plan.add_playwright_research && !initial.add_playwright_research {
            added_parts.push("Playwright".into());
        } else if !plan.add_playwright_research && initial.add_playwright_research {
            removed_parts.push("Playwright".into());
        } else if force_resync && plan.add_playwright_research {
            added_parts.push("Playwright".into());
        }
        let added_mcps = plan.mcps.difference(&initial.mcps).count();
        let removed_mcps = initial.mcps.difference(&plan.mcps).count();
        if added_mcps > 0 {
            added_parts.push(format!("{added_mcps} MCP(s)"));
        }
        if removed_mcps > 0 {
            removed_parts.push(format!("{removed_mcps} MCP(s)"));
        }
    }

    // 4. Service credentials
    let add_svcs: BTreeSet<String> = if force_resync {
        plan.service_creds.clone()
    } else {
        plan.service_creds
            .difference(&initial.service_creds)
            .cloned()
            .collect()
    };
    let rm_svcs: BTreeSet<String> = initial
        .service_creds
        .difference(&plan.service_creds)
        .cloned()
        .collect();
    if !add_svcs.is_empty() || !rm_svcs.is_empty() {
        sync_selected_service_creds(cfg, &add_svcs, &rm_svcs)?;
        if !add_svcs.is_empty() {
            added_parts.push(format!("{} service(s)", add_svcs.len()));
        }
        if !rm_svcs.is_empty() {
            removed_parts.push(format!("{} service(s)", rm_svcs.len()));
        }
    }

    // 5. Skills
    let add_skills: BTreeSet<String> = if force_resync {
        plan.skills.clone()
    } else {
        plan.skills.difference(&initial.skills).cloned().collect()
    };
    let rm_skills: BTreeSet<String> = initial.skills.difference(&plan.skills).cloned().collect();
    if !add_skills.is_empty() || !rm_skills.is_empty() {
        sync_selected_skills(cfg, &add_skills, &rm_skills)?;
        if !add_skills.is_empty() {
            added_parts.push(format!("{} skill(s)", add_skills.len()));
        }
        if !rm_skills.is_empty() {
            removed_parts.push(format!("{} skill(s)", rm_skills.len()));
        }
    }

    // 5b. Project catalog (lightweight repo list for auto-cloning on demand)
    if force_resync || plan.sync_projects != initial.sync_projects {
        if !plan.sync_projects && initial.sync_projects {
            sync_catalog_projects(cfg, &[])?;
            removed_parts.push("project list".into());
        } else if plan.sync_projects {
            let mut all_paths = vec![cwd.to_path_buf()];
            for p in known_projects {
                if !all_paths.contains(p) {
                    all_paths.push(p.clone());
                }
            }
            let local_projs = discover_local_git_projects(&all_paths);
            let synced = sync_catalog_projects(cfg, &local_projs)?;
            added_parts.push(format!("{} project(s)", synced.len()));
        }
    }

    // 6. Optional repo pre-clone
    if plan.clone_current_repo {
        let _ = clone_current_repo_to_cloud(cfg, cwd)?;
        added_parts.push("repo cloned".into());
    }

    let summary = match (added_parts.is_empty(), removed_parts.is_empty()) {
        (true, true) => "Already in sync.".into(),
        (false, true) => added_parts.join(" · "),
        (true, false) => format!("Removed: {}", removed_parts.join(" · ")),
        (false, false) => format!(
            "Synced: {} · Removed: {}",
            added_parts.join(" · "),
            removed_parts.join(" · ")
        ),
    };

    Ok(CloudSyncReport {
        title: format!("Updated {}", cfg.name),
        summary,
        action_needed,
    })
}

fn local_git_config(key: &str) -> Option<String> {
    Command::new("git")
        .args(["config", "--global", "--get", key])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

pub fn setup_git_and_register_github(cfg: &CloudHostConfig) -> Result<CloudGitResult, String> {
    let user_name = local_git_config("user.name");
    let user_email = local_git_config("user.email");
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/admin/git-setup",
        Some(&json!({
            "user_name": user_name,
            "user_email": user_email,
            "regenerate_key": false,
        })),
    )?;
    let public_key = res["public_key"]
        .as_str()
        .ok_or_else(|| "Cloud host did not return a public SSH key.".to_owned())?
        .trim()
        .to_owned();

    // Register the cloud host's dedicated revocable public key on GitHub via local `gh` CLI (if available).
    let title = format!("Pui Cloud ({})", cfg.name);
    let registered = Command::new("gh")
        .args(["ssh-key", "add", "-", "--title", &title])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = writeln!(stdin, "{public_key}");
            }
            child.wait_with_output()
        });

    match registered {
        Ok(out) if out.status.success() => Ok(CloudGitResult {
            public_key,
            registered_on_github: true,
        }),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Ok(CloudGitResult {
                public_key,
                registered_on_github: err.to_ascii_lowercase().contains("already in use"),
            })
        }
        Err(_) => Ok(CloudGitResult {
            public_key,
            registered_on_github: false,
        }),
    }
}

pub fn clone_current_repo_to_cloud(cfg: &CloudHostConfig, cwd: &Path) -> Result<String, String> {
    let out = Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("Could not inspect git remote in {}: {e}", cwd.display()))?;
    if !out.status.success() {
        return Err("Current workspace has no Git `origin` remote to clone.".into());
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let (_, res) = http_request_json(
        cfg,
        "POST",
        "/v1/projects/clone",
        Some(&json!({ "url": url })),
    )?;
    let path = res["path"].as_str().unwrap_or("workspace").to_owned();
    let existed = res["already_exists"].as_bool().unwrap_or(false);
    if existed {
        Ok(format!(
            "Repository already exists on {} at {path}.",
            cfg.name
        ))
    } else {
        Ok(format!("Cloned into {} at {path}.", cfg.name))
    }
}

pub fn fetch_cloud_repos(
    cfg: &CloudHostConfig,
    refresh: bool,
) -> Result<Vec<CloudRepoItem>, String> {
    let path = if refresh {
        "/v1/repos?refresh=1"
    } else {
        "/v1/repos"
    };
    let (_, res) = http_request_json(cfg, "GET", path, None)?;
    serde_json::from_value(res["repos"].clone())
        .map_err(|e| format!("Invalid cloud repos payload: {e}"))
}

/// Creates a new session on the cloud daemon (auto-cloning the selected Git repo
/// into `~/workspaces/<repo>` on demand if it isn't already cloned) and returns the remote
/// session `.jsonl` path.
// Only the non-test cloud transport (rpc::run_cloud) calls this.
#[cfg_attr(test, allow(dead_code))]
pub fn create_cloud_session(
    cfg: &CloudHostConfig,
    local_cwd: &Path,
    selected_repo: Option<&CloudRepoItem>,
    permission_mode: &str,
) -> Result<String, String> {
    let (git_remote, repo_name) = if let Some(repo) = selected_repo {
        (Some(repo.git_remote.clone()), Some(repo.name.clone()))
    } else {
        let remote = Command::new("git")
            .args(["remote", "get-url", "origin"])
            .current_dir(local_cwd)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty());
        let name = local_cwd
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
        (remote, name)
    };
    let mut body = serde_json::Map::new();
    if let Some(remote) = git_remote {
        body.insert("git_remote".into(), json!(remote));
    }
    if let Some(name) = repo_name {
        body.insert("repo_name".into(), json!(name));
    }
    body.insert("permission_mode".into(), json!(permission_mode));
    body.insert("origin".into(), desktop_origin());

    let (_, res) = http_request_json(cfg, "POST", "/v1/sessions", Some(&Value::Object(body)))?;
    res["path"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Cloud host did not return a session path.".to_owned())
}

fn desktop_origin() -> Value {
    let device = Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mac".into());
    json!({
        "platform": "macos",
        "device": device,
        "client": "pui-desktop",
        "created_at": chrono::Utc::now().timestamp_millis(),
    })
}

/// A chat created on the cloud host from a local one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentSession {
    pub path: String,
    pub cwd: String,
    pub branch: Option<String>,
}

/// Continues a local chat on the cloud host: same history, commit and uncommitted changes.
pub fn send_handoff(
    cfg: &CloudHostConfig,
    handoff: &crate::teleport::Handoff,
) -> Result<SentSession, String> {
    // Older hosts ignore unknown fields and would start an empty chat instead.
    let (_, info) = http_request_json(cfg, "GET", "/v1/info", None)?;
    let supported = info["capabilities"]
        .as_array()
        .is_some_and(|list| list.iter().any(|c| c == "session_handoff"));
    if !supported {
        return Err(format!(
            "{} runs an older Pui version that cannot receive chats. Update it, then try again.",
            cfg.name
        ));
    }
    let body = json!({
        "git_remote": handoff.remote_url,
        "repo_name": handoff.repo_name,
        "title": handoff.title,
        "permission_mode": "auto",
        "origin": desktop_origin(),
        "handoff": {
            "transcript_jsonl": handoff.transcript,
            "base_commit": handoff.base_commit,
            "patch": handoff.patch,
            "source_cwd": handoff.source_cwd,
        },
    });
    // The host may have to clone the repository first.
    let (_, res) = http_request_json_within(
        cfg,
        "POST",
        "/v1/sessions",
        Some(&body),
        Duration::from_secs(240),
    )?;
    Ok(SentSession {
        path: res["path"]
            .as_str()
            .map(str::to_owned)
            .ok_or("Cloud host did not return a session path.")?,
        cwd: res["cwd"].as_str().unwrap_or_default().to_owned(),
        branch: res["branch"].as_str().map(str::to_owned),
    })
}

#[derive(Clone, Debug)]
pub struct CloudSessionSummary {
    pub path: String,
    pub title: String,
    pub project: String,
    pub project_name: String,
    pub cwd: String,
    pub branch: Option<String>,
    pub status: String,
    pub busy: bool,
    pub has_pending_dialog: bool,
    pub modified_ms: u64,
    pub created_ms: Option<u64>,
    pub origin: Option<crate::remote::SessionOrigin>,
}

/// Extracts the cloud worktree branch (e.g. `pui_agent/hello-132e5b`) from a worktree path
/// like `/home/ubuntu/workspaces/.worktrees/pui/pui_agent/hello-132e5b`.
pub fn extract_cloud_branch(explicit: Option<&str>, cwd: &str) -> Option<String> {
    if let Some(b) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(b.to_owned());
    }
    if let Some(rest) = cwd.split("/.worktrees/").nth(1) {
        if let Some((_, branch)) = rest.split_once('/') {
            let trimmed = branch.trim_matches('/');
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

/// Shortens `/home/<user>/...` cloud paths to `~/...` for compact display.
pub fn compact_cloud_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("/home/") {
        if let Some((_, tail)) = rest.split_once('/') {
            return format!("~/{tail}");
        }
    }
    path.to_owned()
}

/// Maps a cloud worktree path like `/home/ubuntu/workspaces/.worktrees/pui/pui_agent/foo-123456`
/// to a clean logical project path so `sessions::project_name` shows `pui`.
pub fn project_path_for_cloud_session(project: &str, project_name: &str, cwd: &str) -> PathBuf {
    if !project_name.trim().is_empty() && !project_name.contains('/') {
        return PathBuf::from(format!("cloud/{}", project_name.trim()));
    }
    if let Some(rest) = cwd.split("/.worktrees/").nth(1) {
        if let Some(repo) = rest.split('/').next().filter(|s| !s.is_empty()) {
            return PathBuf::from(format!("cloud/{repo}"));
        }
    }
    PathBuf::from(if !project.is_empty() { project } else { cwd })
}

pub fn fetch_cloud_sessions(cfg: &CloudHostConfig) -> Result<Vec<CloudSessionSummary>, String> {
    let (_, res) = http_request_json(cfg, "GET", "/v1/sessions", None)?;
    let arr = res["sessions"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(path) = item["path"].as_str().map(str::to_owned) else {
            continue;
        };
        let title = item["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("New conversation")
            .to_owned();
        let cwd = item["cwd"].as_str().unwrap_or("").to_owned();
        let project = item["project"].as_str().unwrap_or(&cwd).to_owned();
        let project_name = item["project_name"].as_str().unwrap_or("").to_owned();
        let branch = extract_cloud_branch(item["branch"].as_str(), &cwd);
        let status = item["status"].as_str().unwrap_or("Saved").to_owned();
        let busy = item["busy"].as_bool().unwrap_or(false);
        let has_pending_dialog = item["has_pending_dialog"].as_bool().unwrap_or(false);
        let modified_ms = item["modified_ms"].as_u64().unwrap_or(0);
        let created_ms = item["created_ms"].as_u64();
        let origin =
            serde_json::from_value::<crate::remote::SessionOrigin>(item["origin"].clone()).ok();
        out.push(CloudSessionSummary {
            path,
            title,
            project,
            project_name,
            cwd,
            branch,
            status,
            busy,
            has_pending_dialog,
            modified_ms,
            created_ms,
            origin,
        });
    }
    Ok(out)
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    if let Ok(b) = u8::from_str_radix(hex, 16) {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                }
                out.push(b'%');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cloud_pairing_uri() {
        let cfg = parse_pairing_uri(
            "pui://pair?v=1&host=100.84.93.31&port=4817&token=abc123&name=pui-cloud&tls=0",
        )
        .unwrap();
        assert_eq!(cfg.host, "100.84.93.31");
        assert_eq!(cfg.port, 4817);
        assert_eq!(cfg.token, "abc123");
        assert_eq!(cfg.name, "pui-cloud");
        assert!(!cfg.tls);

        assert!(parse_pairing_uri("https://example.com").is_err());
        assert!(parse_pairing_uri("pui://pair?v=1&host=100.84.93.31").is_err());
    }

    #[test]
    fn parses_cloud_hub_health_metadata_and_summaries() {
        let hub_k8s: CloudHostHealth = serde_json::from_value(json!({
            "ok": true,
            "protocol_version": 1,
            "host_type": "cloud_hub",
            "driver": "k8s",
            "slack_enabled": true
        }))
        .unwrap();
        assert!(hub_k8s.is_cloud_hub());
        assert!(hub_k8s.sandbox_summary().contains("Kubernetes"));
        assert!(hub_k8s.slack_summary().contains("Socket Mode"));

        let hub_no_slack: CloudHostHealth = serde_json::from_value(json!({
            "ok": true,
            "host_type": "cloud_hub",
            "driver": "docker",
            "slack_enabled": false
        }))
        .unwrap();
        assert!(hub_no_slack.is_cloud_hub());
        assert!(hub_no_slack.sandbox_summary().contains("Docker"));
        assert!(hub_no_slack.slack_summary().contains("Disabled"));

        let standalone: CloudHostHealth = serde_json::from_value(json!({
            "ok": true,
            "host_type": "cloud_daemon"
        }))
        .unwrap();
        assert!(!standalone.is_cloud_hub());
    }

    #[test]
    fn handoff_is_refused_by_old_hosts_and_sends_the_reviewed_payload() {
        use std::net::TcpListener;
        let handoff = crate::teleport::Handoff {
            title: "Move me".into(),
            repo_name: "app".into(),
            remote_url: "git@github.com:me/app.git".into(),
            branch: "main".into(),
            base_commit: "a".repeat(40),
            files: vec!["a.txt".into()],
            untracked: 0,
            patch: "PATCH".into(),
            transcript: "TRANSCRIPT".into(),
            source_cwd: "/Users/me/app".into(),
        };
        for supported in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let mut requests = Vec::new();
                for _ in 0..if supported { 2 } else { 1 } {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = stream.read(&mut buf).unwrap();
                        raw.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&raw);
                        let Some((head, body)) = text.split_once("\r\n\r\n") else {
                            continue;
                        };
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .map_or(0, |v| v.parse().unwrap());
                        if n == 0 || body.len() >= length {
                            break;
                        }
                    }
                    let request = String::from_utf8(raw).unwrap();
                    let body = if request.starts_with("GET /v1/info ") {
                        if supported {
                            r#"{"capabilities":["session_handoff"]}"#
                        } else {
                            "{}"
                        }
                    } else {
                        r#"{"path":"/s/x.jsonl","cwd":"/w/app","branch":"pui_agent/move-me-1"}"#
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    requests.push(request);
                }
                requests
            });
            let cfg = CloudHostConfig {
                name: "Pui Cloud".into(),
                host: "127.0.0.1".into(),
                port,
                token: "t".into(),
                tls: false,
            };
            let result = send_handoff(&cfg, &handoff);
            let requests = server.join().unwrap();
            if !supported {
                assert!(result.unwrap_err().contains("older Pui version"));
                continue;
            }
            assert_eq!(
                result.unwrap().branch.as_deref(),
                Some("pui_agent/move-me-1")
            );
            let sent: Value =
                serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(sent["handoff"]["patch"], "PATCH");
            assert_eq!(sent["handoff"]["transcript_jsonl"], "TRANSCRIPT");
            assert_eq!(sent["handoff"]["base_commit"], "a".repeat(40));
        }
    }

    #[test]
    fn fetch_status_enriches_cloud_hub_health_over_http() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/health ") {
                    r#"{"ok":true,"protocol_version":1,"host_type":"cloud_hub","driver":"k8s","slack_enabled":true}"#
                } else {
                    r#"{"has_pi_auth":true,"pi_auth_providers":["anthropic"],"has_git_ssh_key":true,"skills":[],"mcp_servers":[],"service_creds":[],"catalog_projects":[],"projects":[],"workspaces_dir":"/home/pui/workspaces"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let cfg = CloudHostConfig {
            name: "Pui Cloud".into(),
            host: "127.0.0.1".into(),
            port,
            token: "dev-tok".into(),
            tls: false,
        };
        let status = fetch_status(&cfg).expect("fetch status");
        handle.join().unwrap();

        assert!(status.has_pi_auth);
        assert!(status.health.is_cloud_hub());
        assert_eq!(status.health.driver.as_deref(), Some("k8s"));
        assert!(status.health.slack_enabled);
    }
}
