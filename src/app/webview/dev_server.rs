//! Workspace dev-server discovery (`.pui/launch.json`, `.claude/launch.json`, `package.json`),
//! single-process-per-workspace supervision in its own process group, bounded ring-buffer logs,
//! localhost readiness detection, and bounded Auto-verify orchestration.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::Read,
    net::{SocketAddr, TcpStream},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

pub(super) const MAX_LOG_LINES: usize = 256;
pub(super) const MAX_LOG_BYTES: usize = 64 * 1024;
const MAX_LINE_BYTES: usize = 2048;
const MAX_CONFIG_FILE_BYTES: usize = 256 * 1024;
const MAX_CONFIGS: usize = 16;
const MAX_AUTO_VERIFY_FILES: usize = 6;
const MAX_AUTO_VERIFY_ERRORS: usize = 3;

static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(1);
static WORKSPACE_PROCESSES: LazyLock<Mutex<BTreeMap<PathBuf, ProcessControl>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

#[derive(Clone)]
struct ProcessControl {
    run_id: u64,
    cancel: Arc<AtomicBool>,
    pgid: Arc<AtomicI32>,
}

impl ProcessControl {
    fn new(run_id: u64) -> Self {
        Self {
            run_id,
            cancel: Arc::new(AtomicBool::new(false)),
            pgid: Arc::new(AtomicI32::new(0)),
        }
    }

    fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
        #[cfg(unix)]
        {
            let pgid = self.pgid.load(Ordering::Acquire);
            if pgid > 0 {
                // SAFETY: `pgid` was created via `Command::process_group(0)`, making the
                // supervised child the leader of its own process group.
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
    }
}

fn canonical_workspace_key(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

fn register_workspace_process(key: PathBuf, control: ProcessControl) {
    let previous = WORKSPACE_PROCESSES
        .lock()
        .ok()
        .and_then(|mut map| map.insert(key, control));
    if let Some(old) = previous {
        old.stop();
    }
}

fn unregister_workspace_process(key: &Path, run_id: u64) {
    if let Ok(mut map) = WORKSPACE_PROCESSES.lock()
        && map.get(key).is_some_and(|entry| entry.run_id == run_id)
    {
        map.remove(key);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConfigSource {
    PuiLaunch,
    ClaudeLaunch,
    PackageJson,
}

impl ConfigSource {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::PuiLaunch => ".pui/launch.json",
            Self::ClaudeLaunch => ".claude/launch.json",
            Self::PackageJson => "package.json (auto)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ServerConfig {
    pub name: String,
    pub executable: String,
    pub args: Vec<String>,
    pub shell_command: Option<String>,
    pub port: Option<u16>,
    pub cwd: Option<String>,
    pub url: Option<String>,
    pub source: ConfigSource,
}

impl ServerConfig {
    pub(super) fn command_summary(&self) -> String {
        if let Some(cmd) = &self.shell_command {
            return cmd.clone();
        }
        if self.args.is_empty() {
            self.executable.clone()
        } else {
            format!("{} {}", self.executable, self.args.join(" "))
        }
    }

    pub(super) fn badge_label(&self) -> String {
        if let Some(port) = self.port {
            format!("{} · :{port}", self.name)
        } else if let Some(url) = &self.url
            && let Ok(parsed) = url::Url::parse(url)
            && let Some(port) = parsed.port()
        {
            format!("{} · :{port}", self.name)
        } else {
            self.name.clone()
        }
    }

    pub(super) fn expected_url(&self) -> Option<String> {
        if let Some(url) = &self.url
            && super::local_preview_url(url)
        {
            return Some(url.clone());
        }
        self.port.map(|port| format!("http://localhost:{port}"))
    }
}

#[derive(Deserialize)]
struct RawLaunchFile {
    #[serde(default)]
    configurations: Vec<RawLaunchEntry>,
}

#[derive(Deserialize)]
struct RawLaunchEntry {
    name: Option<String>,
    #[serde(rename = "runtimeExecutable")]
    runtime_executable: Option<String>,
    command: Option<String>,
    #[serde(rename = "runtimeArgs")]
    runtime_args: Option<Vec<String>>,
    args: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_port")]
    port: Option<u16>,
    cwd: Option<String>,
    url: Option<String>,
}

fn deserialize_port<'de, D>(deserializer: D) -> Result<Option<u16>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u16::try_from(v).ok())
            .filter(|&p| p > 0),
        Some(serde_json::Value::String(s)) => s.trim().parse::<u16>().ok().filter(|&p| p > 0),
        _ => None,
    })
}

#[derive(Serialize, Deserialize)]
struct SavedLaunchFile {
    #[serde(default = "default_launch_version")]
    version: String,
    #[serde(default)]
    configurations: Vec<SavedLaunchEntry>,
}

fn default_launch_version() -> String {
    "0.2.0".into()
}

#[derive(Serialize, Deserialize)]
struct SavedLaunchEntry {
    name: String,
    #[serde(rename = "runtimeExecutable")]
    runtime_executable: String,
    #[serde(rename = "runtimeArgs", skip_serializing_if = "Vec::is_empty", default)]
    runtime_args: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

fn clean_token(raw: &str, max_chars: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > max_chars
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn sanitize_relative_cwd(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == "${workspaceFolder}" {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("${workspaceFolder}/")
        .or_else(|| trimmed.strip_prefix("./"))
        .unwrap_or(trimmed);
    if stripped.is_empty() || stripped == "." {
        return None;
    }
    let path = Path::new(stripped);
    if path.is_absolute() || stripped.len() > 512 || stripped.chars().any(char::is_control) {
        return None;
    }
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(_) => {}
            _ => return None,
        }
    }
    Some(stripped.to_owned())
}

fn resolve_working_dir(
    workspace_root: &Path,
    relative_cwd: Option<&str>,
) -> Result<PathBuf, String> {
    let canonical_root = fs::canonicalize(workspace_root)
        .map_err(|e| format!("Cannot access workspace folder: {e}"))?;
    let Some(rel) = relative_cwd else {
        return Ok(canonical_root);
    };
    let candidate = workspace_root.join(rel);
    let canonical = fs::canonicalize(&candidate)
        .map_err(|e| format!("Cannot access server cwd '{rel}': {e}"))?;
    if !canonical.starts_with(&canonical_root) || !canonical.is_dir() {
        return Err("Dev server cwd must remain inside the workspace.".into());
    }
    Ok(canonical)
}

fn read_bounded_workspace_file(workspace_root: &Path, relative: &str) -> Option<String> {
    let canonical_root = fs::canonicalize(workspace_root).ok()?;
    let path = workspace_root.join(relative);
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_CONFIG_FILE_BYTES as u64
    {
        return None;
    }
    let canonical = fs::canonicalize(&path).ok()?;
    if !canonical.starts_with(&canonical_root) {
        return None;
    }
    let file = fs::File::open(&canonical).ok()?;
    let mut bytes = Vec::new();
    file.take((MAX_CONFIG_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CONFIG_FILE_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

pub(super) fn parse_launch_json(source_text: &str, source: ConfigSource) -> Vec<ServerConfig> {
    let Ok(parsed) = serde_json::from_str::<RawLaunchFile>(source_text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for raw in parsed.configurations.into_iter().take(MAX_CONFIGS) {
        let Some(name) = raw.name.as_deref().and_then(|n| clean_token(n, 80)) else {
            continue;
        };
        let args_list: Vec<String> = raw
            .runtime_args
            .or(raw.args)
            .unwrap_or_default()
            .into_iter()
            .take(32)
            .filter_map(|arg| clean_token(&arg, 512))
            .collect();
        let (executable, args, shell_command) = if let Some(exec) = raw
            .runtime_executable
            .as_deref()
            .and_then(|e| clean_token(e, 512))
        {
            (exec, args_list, None)
        } else if let Some(cmd) = raw.command.as_deref().and_then(|c| clean_token(c, 512)) {
            if args_list.is_empty() && cmd.chars().any(char::is_whitespace) {
                let parts: Vec<&str> = cmd.split_whitespace().collect();
                let simple = parts.iter().all(|part| {
                    !part.contains(['|', '&', ';', '$', '`', '>', '<', '\'', '"', '(', ')', '='])
                });
                if simple && !parts.is_empty() {
                    (
                        parts[0].to_owned(),
                        parts[1..].iter().map(|s| (*s).to_owned()).collect(),
                        None,
                    )
                } else {
                    (cmd.clone(), Vec::new(), Some(cmd))
                }
            } else {
                (cmd, args_list, None)
            }
        } else {
            continue;
        };
        if let Some(raw_cwd) = raw.cwd.as_deref()
            && !raw_cwd.trim().is_empty()
            && raw_cwd.trim() != "."
            && raw_cwd.trim() != "${workspaceFolder}"
            && sanitize_relative_cwd(raw_cwd).is_none()
        {
            continue;
        }
        let cwd = raw.cwd.as_deref().and_then(sanitize_relative_cwd);
        let url = raw
            .url
            .as_deref()
            .and_then(|u| clean_token(u, 512))
            .filter(|u| super::local_preview_url(u));
        out.push(ServerConfig {
            name,
            executable,
            args,
            shell_command,
            port: raw.port,
            cwd,
            url,
            source,
        });
    }
    out
}

fn infer_script_port(script: &str) -> Option<u16> {
    let tokens: Vec<&str> = script.split_whitespace().collect();
    for (idx, token) in tokens.iter().enumerate() {
        if (*token == "--port" || *token == "-p")
            && let Some(next) = tokens.get(idx + 1)
            && let Ok(port) = next.parse::<u16>()
            && port > 0
        {
            return Some(port);
        }
        if let Some(val) = token
            .strip_prefix("--port=")
            .or_else(|| token.strip_prefix("PORT="))
            && let Ok(port) = val.parse::<u16>()
            && port > 0
        {
            return Some(port);
        }
    }
    let lower = script.to_ascii_lowercase();
    if lower.contains("vite") {
        Some(5173)
    } else if lower.contains("astro") {
        Some(4321)
    } else if lower.contains("next")
        || lower.contains("nuxt")
        || lower.contains("react-scripts")
        || lower.contains("remix")
    {
        Some(3000)
    } else if lower.contains("ng serve") || lower.contains("angular") {
        Some(4200)
    } else {
        None
    }
}

fn detect_package_manager(workspace_root: &Path, package_json: &serde_json::Value) -> &'static str {
    if let Some(pm) = package_json.get("packageManager").and_then(|v| v.as_str()) {
        if pm.starts_with("pnpm@") {
            return "pnpm";
        }
        if pm.starts_with("yarn@") {
            return "yarn";
        }
        if pm.starts_with("bun@") {
            return "bun";
        }
        if pm.starts_with("npm@") {
            return "npm";
        }
    }
    if workspace_root.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if workspace_root.join("yarn.lock").is_file() {
        "yarn"
    } else if workspace_root.join("bun.lockb").is_file()
        || workspace_root.join("bun.lock").is_file()
    {
        "bun"
    } else {
        "npm"
    }
}

pub(super) fn detect_package_json_candidates(
    workspace_root: &Path,
    package_json_text: &str,
) -> Vec<ServerConfig> {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(package_json_text) else {
        return Vec::new();
    };
    let Some(scripts) = parsed.get("scripts").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let runner = detect_package_manager(workspace_root, &parsed);
    let mut out = Vec::new();
    for key in ["dev", "start", "preview"] {
        let Some(script_body) = scripts.get(key).and_then(|v| v.as_str()) else {
            continue;
        };
        if script_body.trim().is_empty() {
            continue;
        }
        let port = infer_script_port(script_body);
        out.push(ServerConfig {
            name: key.to_owned(),
            executable: runner.to_owned(),
            args: vec!["run".into(), key.into()],
            shell_command: None,
            port,
            cwd: None,
            url: port.map(|p| format!("http://localhost:{p}")),
            source: ConfigSource::PackageJson,
        });
    }
    out
}

pub(super) fn discover_configs(workspace_root: &Path) -> Vec<ServerConfig> {
    if workspace_root.as_os_str().is_empty() {
        return Vec::new();
    }
    let mut configs = Vec::new();
    let pui_exists = workspace_root.join(".pui/launch.json").is_file();
    let claude_exists = workspace_root.join(".claude/launch.json").is_file();
    if let Some(text) = read_bounded_workspace_file(workspace_root, ".pui/launch.json") {
        configs.extend(parse_launch_json(&text, ConfigSource::PuiLaunch));
    }
    if let Some(text) = read_bounded_workspace_file(workspace_root, ".claude/launch.json") {
        for entry in parse_launch_json(&text, ConfigSource::ClaudeLaunch) {
            if !configs.iter().any(|existing| existing.name == entry.name)
                && configs.len() < MAX_CONFIGS
            {
                configs.push(entry);
            }
        }
    }
    if !pui_exists
        && !claude_exists
        && configs.is_empty()
        && let Some(pkg) = read_bounded_workspace_file(workspace_root, "package.json")
    {
        configs = detect_package_json_candidates(workspace_root, &pkg);
    }
    configs
}

pub(super) fn save_config_to_pui_launch(
    workspace_root: &Path,
    config: &ServerConfig,
) -> Result<PathBuf, String> {
    if workspace_root.as_os_str().is_empty() {
        return Err("No active workspace folder.".into());
    }
    let canonical_root = fs::canonicalize(workspace_root)
        .map_err(|e| format!("Cannot resolve workspace folder: {e}"))?;
    let pui_dir = canonical_root.join(".pui");
    if let Ok(meta) = fs::symlink_metadata(&pui_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("Refusing to write through non-directory .pui path.".into());
        }
    } else {
        fs::create_dir_all(&pui_dir).map_err(|e| format!("Cannot create .pui directory: {e}"))?;
    }
    let launch_path = pui_dir.join("launch.json");
    if let Ok(meta) = fs::symlink_metadata(&launch_path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err("Refusing to overwrite non-regular .pui/launch.json.".into());
    }
    let mut doc = read_bounded_workspace_file(&canonical_root, ".pui/launch.json")
        .and_then(|text| serde_json::from_str::<SavedLaunchFile>(&text).ok())
        .unwrap_or_else(|| SavedLaunchFile {
            version: default_launch_version(),
            configurations: Vec::new(),
        });
    let (runtime_executable, runtime_args) = if let Some(shell) = &config.shell_command {
        ("/bin/sh".to_owned(), vec!["-c".to_owned(), shell.clone()])
    } else {
        (config.executable.clone(), config.args.clone())
    };
    let saved_entry = SavedLaunchEntry {
        name: config.name.clone(),
        runtime_executable,
        runtime_args,
        port: config.port,
        cwd: config.cwd.clone(),
        url: config.url.clone(),
    };
    if let Some(existing) = doc
        .configurations
        .iter_mut()
        .find(|item| item.name == saved_entry.name)
    {
        *existing = saved_entry;
    } else {
        if doc.configurations.len() >= MAX_CONFIGS {
            return Err(".pui/launch.json already has 16 configurations.".into());
        }
        doc.configurations.push(saved_entry);
    }
    let serialized = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("Cannot serialize launch.json: {e}"))?;
    fs::write(&launch_path, format!("{serialized}\n"))
        .map_err(|e| format!("Cannot write .pui/launch.json: {e}"))?;
    Ok(launch_path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LogLine {
    pub text: String,
    pub stderr: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LogRing {
    lines: VecDeque<LogLine>,
    total_bytes: usize,
    stdout_partial: String,
    stderr_partial: String,
}

impl LogRing {
    pub(super) fn clear(&mut self) {
        self.lines.clear();
        self.total_bytes = 0;
        self.stdout_partial.clear();
        self.stderr_partial.clear();
    }

    pub(super) fn lines(&self) -> &VecDeque<LogLine> {
        &self.lines
    }

    #[cfg(test)]
    pub(super) fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub(super) fn push_chunk(&mut self, chunk: &str, stderr: bool) -> Vec<String> {
        let mut completed = Vec::new();
        let partial = if stderr {
            &mut self.stderr_partial
        } else {
            &mut self.stdout_partial
        };
        for ch in chunk.chars() {
            if ch == '\n' {
                let raw = std::mem::take(partial);
                completed.push(raw);
            } else if ch != '\r' && partial.len() < MAX_LINE_BYTES * 2 {
                partial.push(ch);
            }
        }
        let mut clean_lines = Vec::with_capacity(completed.len());
        for raw in completed {
            let stripped = strip_ansi_and_controls(&raw);
            let bounded = truncate_utf8(&stripped, MAX_LINE_BYTES);
            self.push_bounded_line(bounded.clone(), stderr);
            if !bounded.is_empty() {
                clean_lines.push(bounded);
            }
        }
        clean_lines
    }

    pub(super) fn flush_partials(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for (stderr, raw) in [
            (false, std::mem::take(&mut self.stdout_partial)),
            (true, std::mem::take(&mut self.stderr_partial)),
        ] {
            if !raw.is_empty() {
                let stripped = strip_ansi_and_controls(&raw);
                let bounded = truncate_utf8(&stripped, MAX_LINE_BYTES);
                if !bounded.is_empty() {
                    self.push_bounded_line(bounded.clone(), stderr);
                    out.push(bounded);
                }
            }
        }
        out
    }

    pub(super) fn push_line(&mut self, line: &str, stderr: bool) {
        let stripped = strip_ansi_and_controls(line);
        let bounded = truncate_utf8(&stripped, MAX_LINE_BYTES);
        self.push_bounded_line(bounded, stderr);
    }

    fn push_bounded_line(&mut self, text: String, stderr: bool) {
        self.total_bytes = self.total_bytes.saturating_add(text.len());
        self.lines.push_back(LogLine { text, stderr });
        while self.lines.len() > MAX_LOG_LINES || self.total_bytes > MAX_LOG_BYTES {
            if let Some(removed) = self.lines.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(removed.text.len());
            } else {
                self.total_bytes = 0;
                break;
            }
        }
    }
}

fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

pub(super) fn strip_ansi_and_controls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    let _ = chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            let _ = chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    let _ = chars.next();
                }
                None => {}
            }
        } else if ch == '\t' {
            out.push_str("  ");
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out
}

pub(super) fn extract_localhost_url(raw_line: &str) -> Option<String> {
    let clean = strip_ansi_and_controls(raw_line);
    for scheme in ["http://", "https://"] {
        let mut rest = clean.as_str();
        while let Some(pos) = rest.find(scheme) {
            let after = &rest[pos..];
            let end = after
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | '(')
                })
                .unwrap_or(after.len());
            let candidate = after[..end].trim_end_matches(['.', ',', ';', ']', '}']);
            if let Some(normalized) = normalize_candidate_url(candidate) {
                return Some(normalized);
            }
            rest = &after[scheme.len()..];
        }
    }
    None
}

fn normalize_candidate_url(candidate: &str) -> Option<String> {
    let mut parsed = url::Url::parse(candidate).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let rewrite_localhost = match parsed.host() {
        Some(url::Host::Ipv4(ip)) if ip.is_unspecified() => true,
        Some(url::Host::Ipv6(ip)) if ip.is_unspecified() => true,
        _ => false,
    };
    if rewrite_localhost {
        let _ = parsed.set_host(Some("localhost"));
    }
    let normalized = parsed.to_string();
    super::local_preview_url(&normalized).then_some(normalized)
}

fn port_from_url(url: &str) -> Option<u16> {
    url::Url::parse(url).ok()?.port()
}

fn loopback_port_listening(port: u16) -> bool {
    let timeout = Duration::from_millis(35);
    let v4 = SocketAddr::from(([127, 0, 0, 1], port));
    if TcpStream::connect_timeout(&v4, timeout).is_ok() {
        return true;
    }
    let v6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port));
    TcpStream::connect_timeout(&v6, timeout).is_ok()
}

enum WorkerEvent {
    Started {
        pid: u32,
    },
    Chunk {
        stderr: bool,
        data: String,
    },
    Ready {
        url: String,
    },
    Done {
        exit_code: Option<i32>,
        error: Option<String>,
        stopped: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StatusTone {
    Idle,
    Starting,
    Running,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RunStatus {
    Stopped,
    Starting {
        name: String,
        pid: Option<u32>,
    },
    Running {
        name: String,
        pid: u32,
        url: Option<String>,
    },
    Exited {
        name: String,
        code: Option<i32>,
        error: Option<String>,
    },
}

struct ActiveRun {
    name: String,
    control: ProcessControl,
    rx: Receiver<WorkerEvent>,
}

impl Drop for ActiveRun {
    fn drop(&mut self) {
        self.control.stop();
    }
}

fn terminate_process_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn stream_pipe(mut reader: impl Read, stderr: bool, tx: Sender<WorkerEvent>, ctx: egui::Context) {
    let mut buf = [0u8; 4096];
    let mut pending = Vec::new();
    let mut last_flush = Instant::now();
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                pending.extend_from_slice(&buf[..n]);
                if pending.len() >= 1024
                    || pending.contains(&b'\n')
                    || last_flush.elapsed() >= Duration::from_millis(60)
                {
                    let data = String::from_utf8_lossy(&pending).into_owned();
                    pending.clear();
                    last_flush = Instant::now();
                    if tx.send(WorkerEvent::Chunk { stderr, data }).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
        }
    }
    if !pending.is_empty() {
        let data = String::from_utf8_lossy(&pending).into_owned();
        let _ = tx.send(WorkerEvent::Chunk { stderr, data });
        ctx.request_repaint();
    }
}

#[derive(Default)]
pub(super) struct Manager {
    workspace: Option<PathBuf>,
    configs: Vec<ServerConfig>,
    selected: usize,
    active: Option<ActiveRun>,
    status: RunStatus,
    logs: LogRing,
    pub(super) logs_open: bool,
    notice: Option<String>,
    pending_ready_url: Option<String>,
    ready_emitted: bool,
}

impl Default for RunStatus {
    fn default() -> Self {
        Self::Stopped
    }
}

impl Manager {
    pub(super) fn sync_workspace(&mut self, root: &Path) {
        if root.as_os_str().is_empty() {
            return;
        }
        if self.workspace.as_deref() == Some(root) {
            return;
        }
        self.stop();
        self.workspace = Some(root.to_path_buf());
        self.logs.clear();
        self.notice = None;
        self.status = RunStatus::Stopped;
        self.reload_configs();
    }

    pub(super) fn reload_configs(&mut self) {
        let Some(root) = self.workspace.as_deref() else {
            self.configs.clear();
            self.selected = 0;
            return;
        };
        let previous_name = self.selected_config().map(|c| c.name.clone());
        self.configs = discover_configs(root);
        self.selected = previous_name
            .and_then(|name| self.configs.iter().position(|c| c.name == name))
            .unwrap_or(0)
            .min(self.configs.len().saturating_sub(1));
    }

    pub(super) fn configs(&self) -> &[ServerConfig] {
        &self.configs
    }

    pub(super) fn selected_index(&self) -> usize {
        self.selected
    }

    pub(super) fn select(&mut self, index: usize) {
        if index < self.configs.len() {
            self.selected = index;
            self.notice = None;
        }
    }

    pub(super) fn selected_config(&self) -> Option<&ServerConfig> {
        self.configs.get(self.selected)
    }

    pub(super) fn status(&self) -> &RunStatus {
        &self.status
    }

    pub(super) fn status_summary(&self) -> (String, StatusTone) {
        match &self.status {
            RunStatus::Running {
                name, url: Some(u), ..
            } => (format!("{name} · {u}"), StatusTone::Running),
            RunStatus::Running { name, pid, .. } => {
                (format!("{name} · pid {pid}"), StatusTone::Starting)
            }
            RunStatus::Starting { name, .. } => {
                (format!("{name} · starting…"), StatusTone::Starting)
            }
            RunStatus::Exited {
                name,
                code: Some(code),
                ..
            } if *code != 0 => (format!("{name} · exited ({code})"), StatusTone::Error),
            RunStatus::Exited {
                name,
                error: Some(_),
                ..
            } => (format!("{name} · failed"), StatusTone::Error),
            RunStatus::Exited { name, .. } => (format!("{name} · stopped"), StatusTone::Idle),
            RunStatus::Stopped => {
                if let Some(cfg) = self.selected_config() {
                    (format!("{} · stopped", cfg.badge_label()), StatusTone::Idle)
                } else {
                    ("No server configured".into(), StatusTone::Idle)
                }
            }
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn logs(&self) -> &LogRing {
        &self.logs
    }

    pub(super) fn clear_logs(&mut self) {
        self.logs.clear();
    }

    pub(super) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub(super) fn save_selected_to_pui_launch(&mut self) -> Result<PathBuf, String> {
        let root = self
            .workspace
            .clone()
            .ok_or_else(|| "No active workspace folder.".to_owned())?;
        let config = self
            .selected_config()
            .cloned()
            .ok_or_else(|| "No dev server configuration selected.".to_owned())?;
        let path = save_config_to_pui_launch(&root, &config)?;
        self.reload_configs();
        self.notice = Some("Saved configuration to .pui/launch.json.".into());
        Ok(path)
    }

    pub(super) fn start_selected(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let root = self
            .workspace
            .clone()
            .ok_or_else(|| "Open a workspace before starting a dev server.".to_owned())?;
        let config = self
            .selected_config()
            .cloned()
            .ok_or_else(|| "No dev server configured in launch.json or package.json.".to_owned())?;
        self.start_config(ctx, &root, config)
    }

    pub(super) fn start_config(
        &mut self,
        ctx: &egui::Context,
        workspace_root: &Path,
        config: ServerConfig,
    ) -> Result<(), String> {
        self.stop();
        let cwd = resolve_working_dir(workspace_root, config.cwd.as_deref())?;
        let workspace_key = canonical_workspace_key(workspace_root);
        let run_id = NEXT_RUN_ID.fetch_add(1, Ordering::Relaxed);
        let control = ProcessControl::new(run_id);
        register_workspace_process(workspace_key.clone(), control.clone());

        self.logs.clear();
        self.logs.push_line(
            &format!("$ {} ({})", config.command_summary(), cwd.display()),
            false,
        );
        self.notice = None;
        self.pending_ready_url = None;
        self.ready_emitted = false;
        self.status = RunStatus::Starting {
            name: config.name.clone(),
            pid: None,
        };

        let (tx, rx) = mpsc::channel();
        let thread_control = control.clone();
        let thread_ctx = ctx.clone();
        let expected_url = config.expected_url();
        let spawn_result = std::thread::Builder::new()
            .name("pui-dev-server".into())
            .spawn(move || {
                run_supervisor(
                    cwd,
                    workspace_key,
                    run_id,
                    config,
                    expected_url,
                    thread_control,
                    tx,
                    thread_ctx,
                );
            });
        if let Err(err) = spawn_result {
            unregister_workspace_process(&canonical_workspace_key(workspace_root), run_id);
            self.status = RunStatus::Exited {
                name: self
                    .selected_config()
                    .map(|c| c.name.clone())
                    .unwrap_or_default(),
                code: None,
                error: Some(format!("Cannot spawn supervisor thread: {err}")),
            };
            return Err(format!("Cannot spawn supervisor thread: {err}"));
        }
        self.active = Some(ActiveRun {
            name: self
                .selected_config()
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "dev".into()),
            control,
            rx,
        });
        Ok(())
    }

    pub(super) fn stop(&mut self) {
        if let Some(active) = self.active.take() {
            active.control.stop();
            self.logs.push_line("[dev-server stopped]", false);
        }
        self.pending_ready_url = None;
        if matches!(
            self.status,
            RunStatus::Starting { .. } | RunStatus::Running { .. }
        ) {
            self.status = RunStatus::Stopped;
        }
    }

    /// Polls supervisor output and returns a newly ready `http://localhost:<port>` URL
    /// once when the dev server becomes ready.
    pub(super) fn poll(&mut self) -> Option<String> {
        let mut ready_to_navigate = None;
        let mut finished = false;
        let snapshot = self.active.as_ref().map(|active| {
            let events: Vec<WorkerEvent> = active.rx.try_iter().collect();
            (active.name.clone(), events)
        });
        if let Some((active_name, events)) = snapshot {
            for event in events {
                match event {
                    WorkerEvent::Started { pid } => {
                        self.status = RunStatus::Running {
                            name: active_name.clone(),
                            pid,
                            url: None,
                        };
                    }
                    WorkerEvent::Chunk { stderr, data } => {
                        let lines = self.logs.push_chunk(&data, stderr);
                        if !self.ready_emitted {
                            for line in &lines {
                                if let Some(url) = extract_localhost_url(line) {
                                    self.record_ready_url(&url, &mut ready_to_navigate);
                                    break;
                                }
                            }
                        }
                    }
                    WorkerEvent::Ready { url } => {
                        if !self.ready_emitted {
                            self.record_ready_url(&url, &mut ready_to_navigate);
                        }
                    }
                    WorkerEvent::Done {
                        exit_code,
                        error,
                        stopped,
                    } => {
                        let tail = self.logs.flush_partials();
                        if !self.ready_emitted {
                            for line in &tail {
                                if let Some(url) = extract_localhost_url(line) {
                                    self.record_ready_url(&url, &mut ready_to_navigate);
                                    break;
                                }
                            }
                        }
                        if stopped {
                            self.status = RunStatus::Stopped;
                        } else {
                            if let Some(err) = &error {
                                self.logs.push_line(err, true);
                                self.logs_open = true;
                            } else if exit_code.is_some_and(|code| code != 0) {
                                self.logs.push_line(
                                    &format!(
                                        "[process exited with code {}]",
                                        exit_code.unwrap_or(-1)
                                    ),
                                    true,
                                );
                                self.logs_open = true;
                            }
                            self.status = RunStatus::Exited {
                                name: active_name.clone(),
                                code: exit_code,
                                error,
                            };
                        }
                        finished = true;
                    }
                }
            }
        }
        if finished {
            self.active = None;
        }
        ready_to_navigate.or_else(|| self.pending_ready_url.take())
    }

    fn record_ready_url(&mut self, url: &str, out: &mut Option<String>) {
        self.ready_emitted = true;
        if let RunStatus::Running {
            url: current_url, ..
        } = &mut self.status
        {
            *current_url = Some(url.to_owned());
        }
        *out = Some(url.to_owned());
    }
}

#[allow(clippy::too_many_arguments)]
fn run_supervisor(
    cwd: PathBuf,
    workspace_key: PathBuf,
    run_id: u64,
    config: ServerConfig,
    expected_url: Option<String>,
    control: ProcessControl,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
) {
    if control.cancel.load(Ordering::Acquire) {
        unregister_workspace_process(&workspace_key, run_id);
        let _ = tx.send(WorkerEvent::Done {
            exit_code: None,
            error: None,
            stopped: true,
        });
        ctx.request_repaint();
        return;
    }

    let mut cmd = if let Some(shell_cmd) = &config.shell_command {
        #[cfg(unix)]
        {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", shell_cmd]);
            c
        }
        #[cfg(windows)]
        {
            let mut c = Command::new("cmd");
            c.args(["/C", shell_cmd]);
            c
        }
    } else {
        let mut c = Command::new(&config.executable);
        c.args(&config.args);
        c
    };

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    if let Some(path) = crate::rpc::child_path() {
        cmd.env("PATH", path);
    }
    cmd.env("BROWSER", "none");
    cmd.current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            unregister_workspace_process(&workspace_key, run_id);
            let _ = tx.send(WorkerEvent::Done {
                exit_code: None,
                error: Some(format!("Cannot start '{}': {error}", config.name)),
                stopped: false,
            });
            ctx.request_repaint();
            return;
        }
    };

    let pid = child.id();
    control.pgid.store(pid as i32, Ordering::Release);
    if control.cancel.load(Ordering::Acquire) {
        terminate_process_group(&mut child);
        unregister_workspace_process(&workspace_key, run_id);
        let _ = tx.send(WorkerEvent::Done {
            exit_code: None,
            error: None,
            stopped: true,
        });
        ctx.request_repaint();
        return;
    }

    let _ = tx.send(WorkerEvent::Started { pid });
    ctx.request_repaint();

    let stdout_handle = child.stdout.take().map(|out| {
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || stream_pipe(out, false, tx, ctx))
    });
    let stderr_handle = child.stderr.take().map(|err| {
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || stream_pipe(err, true, tx, ctx))
    });

    let expected_port = expected_url.as_deref().and_then(port_from_url);
    let mut probed_ready = false;
    let mut last_probe = Instant::now() - Duration::from_millis(250);

    let (exit_code, error, stopped) = loop {
        if control.cancel.load(Ordering::Acquire) {
            terminate_process_group(&mut child);
            break (None, None, true);
        }
        if !probed_ready
            && let (Some(url), Some(port)) = (expected_url.as_ref(), expected_port)
            && last_probe.elapsed() >= Duration::from_millis(180)
        {
            last_probe = Instant::now();
            if loopback_port_listening(port) {
                probed_ready = true;
                let _ = tx.send(WorkerEvent::Ready { url: url.clone() });
                ctx.request_repaint();
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break (status.code(), None, false),
            Ok(None) => std::thread::sleep(Duration::from_millis(45)),
            Err(err) => {
                terminate_process_group(&mut child);
                break (None, Some(format!("Dev server wait failed: {err}")), false);
            }
        }
    };

    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
    if let Some(h) = stderr_handle {
        let _ = h.join();
    }
    unregister_workspace_process(&workspace_key, run_id);
    let _ = tx.send(WorkerEvent::Done {
        exit_code,
        error,
        stopped,
    });
    ctx.request_repaint();
}

/// Tracks recorded workspace edits per user-initiated run and schedules at most
/// one automatic preview reload + bounded verification turn per user submission.
#[derive(Default)]
pub(super) struct AutoVerifyTracker {
    pub(super) enabled: bool,
    baseline_edit_count: usize,
    baseline_captured: bool,
    used_this_user_turn: bool,
    pending: Option<PendingVerification>,
    reload_count: u64,
}

#[derive(Clone, Debug)]
struct PendingVerification {
    key: String,
    url: String,
    changed_files: Vec<String>,
    started_at: Instant,
    baseline_error_count: usize,
}

impl AutoVerifyTracker {
    pub(super) fn on_user_submit(&mut self, messages: &[protocol::Message]) {
        self.used_this_user_turn = false;
        self.pending = None;
        self.baseline_edit_count = completed_edit_paths(messages).len();
        self.baseline_captured = true;
    }

    pub(super) fn on_turn_start(&mut self, messages: &[protocol::Message]) {
        if !self.baseline_captured {
            self.baseline_edit_count = completed_edit_paths(messages).len();
            self.baseline_captured = true;
        }
    }

    pub(super) fn reset(&mut self) {
        self.baseline_edit_count = 0;
        self.baseline_captured = false;
        self.used_this_user_turn = false;
        self.pending = None;
    }

    #[cfg(test)]
    pub(super) fn reload_count(&self) -> u64 {
        self.reload_count
    }

    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn on_settled(
        &mut self,
        key: &str,
        url: &str,
        messages: &[protocol::Message],
        current_error_count: usize,
    ) -> bool {
        let all_edits = completed_edit_paths(messages);
        let start = self.baseline_edit_count.min(all_edits.len());
        let mut changed = Vec::new();
        for path in &all_edits[start..] {
            if !changed.contains(path) {
                changed.push(path.clone());
            }
        }
        // Always advance baseline so older edits do not re-trigger on a later settle.
        self.baseline_edit_count = all_edits.len();
        self.baseline_captured = true;

        if !self.enabled
            || self.used_this_user_turn
            || changed.is_empty()
            || !super::local_preview_url(url)
        {
            return false;
        }
        self.used_this_user_turn = true;
        self.reload_count = self.reload_count.saturating_add(1);
        self.pending = Some(PendingVerification {
            key: key.to_owned(),
            url: url.to_owned(),
            changed_files: changed.into_iter().take(MAX_AUTO_VERIFY_FILES).collect(),
            started_at: Instant::now(),
            baseline_error_count: current_error_count,
        });
        true
    }

    pub(super) fn poll_ready(
        &mut self,
        page_info: impl FnOnce(&str) -> (bool, Option<String>, Vec<String>),
    ) -> Option<String> {
        let pending = self.pending.as_ref()?;
        let (loading, page_error, console_errors) = page_info(&pending.key);
        if loading && pending.started_at.elapsed() < Duration::from_millis(650) {
            return None;
        }
        let pending = self.pending.take()?;
        Some(build_verification_prompt(
            &pending,
            page_error.as_deref(),
            &console_errors,
        ))
    }
}

fn completed_edit_paths(messages: &[protocol::Message]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|m| &m.tools)
        .flat_map(|t| std::iter::once(t).chain(t.children.iter()))
        .filter(|t| {
            t.finished
                && !t.failed
                && matches!(t.name.as_str(), "edit" | "write")
                && !t.path.is_empty()
        })
        .map(|t| t.path.clone())
        .collect()
}

fn sanitize_prompt_fragment(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max_chars)
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn build_verification_prompt(
    pending: &PendingVerification,
    page_error: Option<&str>,
    console_errors: &[String],
) -> String {
    let files = pending
        .changed_files
        .iter()
        .map(|f| sanitize_prompt_fragment(f, 120))
        .collect::<Vec<_>>()
        .join(", ");
    let new_errors: Vec<String> = console_errors
        .iter()
        .skip(pending.baseline_error_count.min(console_errors.len()))
        .take(MAX_AUTO_VERIFY_ERRORS)
        .map(|e| sanitize_prompt_fragment(e, 180))
        .collect();

    if let Some(err) = page_error {
        let clean_err = sanitize_prompt_fragment(err, 180);
        format!(
            "[Auto-verify] Reloaded {} after edits to [{}]. Page load reported an error: \"{}\". Check the preview/dev server and fix any regression if caused by these edits.",
            pending.url, files, clean_err
        )
    } else if !new_errors.is_empty() {
        format!(
            "[Auto-verify] Reloaded {} after edits to [{}]. Console errors observed ({}): {}. Inspect the preview and fix if caused by your recent changes.",
            pending.url,
            files,
            new_errors.len(),
            new_errors.join(" | ")
        )
    } else {
        format!(
            "[Auto-verify] Reloaded {} after edits to [{}]. Briefly verify the rendered preview and console for regressions before concluding.",
            pending.url, files
        )
    }
}

pub(super) fn show_logs_drawer(ui: &mut egui::Ui, manager: &mut Manager) {
    if !manager.logs_open {
        return;
    }
    let colors = theme::palette(ui.ctx());
    egui::TopBottomPanel::bottom(ui.make_persistent_id("browser-dev-server-logs"))
        .resizable(true)
        .default_height(150.0)
        .height_range(84.0..=300.0)
        .frame(egui::Frame::new().fill(colors.code_bg).inner_margin(10))
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Server logs").size(12.0).strong());
                match manager.status() {
                    RunStatus::Running { name, pid, url } => {
                        let detail = if let Some(u) = url {
                            format!("{name} · pid {pid} · {u}")
                        } else {
                            format!("{name} · pid {pid}")
                        };
                        ui.label(RichText::new(detail).size(11.0).color(colors.green));
                    }
                    RunStatus::Starting { name, .. } => {
                        ui.label(
                            RichText::new(format!("{name} · starting…"))
                                .size(11.0)
                                .color(colors.amber),
                        );
                    }
                    RunStatus::Exited {
                        name,
                        code: Some(code),
                        ..
                    } if *code != 0 => {
                        ui.label(
                            RichText::new(format!("{name} · exited ({code})"))
                                .size(11.0)
                                .color(colors.red),
                        );
                    }
                    RunStatus::Exited { name, error: Some(_), .. } => {
                        ui.label(
                            RichText::new(format!("{name} · failed"))
                                .size(11.0)
                                .color(colors.red),
                        );
                    }
                    _ => {
                        ui.label(theme::small(ui, "Stopped"));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if chrome::icon_button(ui, Icon::Close, "Hide server logs", false).clicked() {
                        manager.logs_open = false;
                    }
                    if ui
                        .add(egui::Button::new(theme::small(ui, "Clear")).frame(false))
                        .on_hover_text("Clear buffered server logs")
                        .clicked()
                    {
                        manager.clear_logs();
                    }
                });
            });
            ui.label(theme::small(
                ui,
                "Bounded ring buffer (≤ 256 lines / ≤ 64 KiB) · process group stops cleanly on Stop or exit.",
            ));
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("browser-dev-server-log-lines")
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if manager.logs().lines().is_empty() {
                        ui.label(theme::small(ui, "No dev server output yet."));
                    }
                    for entry in manager.logs().lines() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&entry.text)
                                    .monospace()
                                    .size(11.5)
                                    .color(if entry.stderr {
                                        colors.amber
                                    } else {
                                        colors.code_text
                                    }),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pui-dev-server-test-{tag}-{}-{}",
            std::process::id(),
            NEXT_RUN_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_pui_and_claude_launch_json_and_rejects_unsafe_cwd_or_remote_urls() {
        let json = r#"{
            "version": "0.0.1",
            "configurations": [
                {
                    "name": "web",
                    "runtimeExecutable": "npm",
                    "runtimeArgs": ["run", "dev", "--", "--port", "5173"],
                    "port": 5173,
                    "cwd": "${workspaceFolder}/apps/web",
                    "url": "http://localhost:5173"
                },
                {
                    "name": "api",
                    "command": "cargo run --bin server",
                    "port": "8080",
                    "url": "https://evil.example.com/phish"
                },
                {
                    "name": "escape",
                    "command": "npm",
                    "args": ["start"],
                    "cwd": "../../etc"
                }
            ]
        }"#;
        let parsed = parse_launch_json(json, ConfigSource::ClaudeLaunch);
        assert_eq!(parsed.len(), 2, "unsafe parent-dir cwd must be rejected");
        assert_eq!(parsed[0].name, "web");
        assert_eq!(parsed[0].executable, "npm");
        assert_eq!(parsed[0].args, vec!["run", "dev", "--", "--port", "5173"]);
        assert_eq!(parsed[0].port, Some(5173));
        assert_eq!(parsed[0].cwd.as_deref(), Some("apps/web"));
        assert_eq!(parsed[0].url.as_deref(), Some("http://localhost:5173"));
        assert_eq!(parsed[0].source, ConfigSource::ClaudeLaunch);

        assert_eq!(parsed[1].name, "api");
        assert_eq!(parsed[1].executable, "cargo");
        assert_eq!(parsed[1].args, vec!["run", "--bin", "server"]);
        assert_eq!(parsed[1].port, Some(8080));
        assert!(
            parsed[1].url.is_none(),
            "non-loopback URLs in launch.json must never auto-navigate"
        );
        assert_eq!(
            parsed[1].expected_url().as_deref(),
            Some("http://localhost:8080")
        );
    }

    #[test]
    fn auto_detects_package_json_scripts_and_one_click_saves_to_pui_launch() {
        let dir = temp_workspace("pkg-detect");
        fs::write(dir.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{
                "name": "demo-app",
                "scripts": {
                    "dev": "vite --port 4173",
                    "start": "next start",
                    "preview": "vite preview",
                    "lint": "eslint ."
                }
            }"#,
        )
        .unwrap();

        let mut mgr = Manager::default();
        mgr.sync_workspace(&dir);
        assert_eq!(mgr.configs().len(), 3);
        assert_eq!(mgr.configs()[0].name, "dev");
        assert_eq!(mgr.configs()[0].executable, "pnpm");
        assert_eq!(mgr.configs()[0].args, vec!["run", "dev"]);
        assert_eq!(mgr.configs()[0].port, Some(4173));
        assert_eq!(mgr.configs()[0].source, ConfigSource::PackageJson);
        assert_eq!(mgr.configs()[1].name, "start");
        assert_eq!(mgr.configs()[1].port, Some(3000));
        assert_eq!(mgr.configs()[2].name, "preview");

        let saved_path = mgr.save_selected_to_pui_launch().unwrap();
        assert!(saved_path.ends_with(".pui/launch.json"));
        assert_eq!(mgr.configs().len(), 1);
        assert_eq!(mgr.configs()[0].name, "dev");
        assert_eq!(mgr.configs()[0].source, ConfigSource::PuiLaunch);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ring_buffer_enforces_256_line_and_64_kib_bounds_and_strips_ansi_for_url_detection() {
        let mut ring = LogRing::default();
        let vite_line = "  \x1b[32m➜\x1b[39m  \x1b[1mLocal\x1b[22m:   \x1b[36mhttp://localhost:\x1b[1m5173\x1b[22m/\x1b[39m\n";
        let lines = ring.push_chunk(vite_line, false);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            extract_localhost_url(&lines[0]).as_deref(),
            Some("http://localhost:5173/")
        );
        assert_eq!(
            extract_localhost_url("Listening on http://0.0.0.0:3000/app").as_deref(),
            Some("http://localhost:3000/app")
        );
        assert!(extract_localhost_url("Remote https://example.com:3000").is_none());

        for i in 0..400 {
            ring.push_chunk(&format!("line-{i}: {}\n", "x".repeat(300)), false);
        }
        assert!(ring.lines().len() <= MAX_LOG_LINES);
        assert!(ring.total_bytes() <= MAX_LOG_BYTES);
    }

    #[cfg(unix)]
    #[test]
    fn supervised_process_group_captures_ready_url_and_kills_background_children_on_stop() {
        let dir = temp_workspace("proc-group");
        let pid_file = dir.join("bg-child.pid");
        let ctx = egui::Context::default();
        let mut mgr = Manager::default();
        mgr.sync_workspace(&dir);

        let script = format!(
            "sleep 60 & echo $! > '{}'; echo 'Server listening at http://127.0.0.1:4567/ready'; wait",
            pid_file.display()
        );
        let cfg = ServerConfig {
            name: "test-server".into(),
            executable: "/bin/sh".into(),
            args: vec!["-c".into(), script],
            shell_command: None,
            port: None,
            cwd: None,
            url: None,
            source: ConfigSource::PuiLaunch,
        };
        mgr.start_config(&ctx, &dir, cfg).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut detected = None;
        while Instant::now() < deadline {
            if let Some(url) = mgr.poll() {
                detected = Some(url);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(detected.as_deref(), Some("http://127.0.0.1:4567/ready"));

        while !pid_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let bg_pid: i32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        mgr.stop();
        let stop_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < stop_deadline {
            let alive = unsafe { libc::kill(bg_pid, 0) == 0 };
            if !alive {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let still_alive = unsafe { libc::kill(bg_pid, 0) == 0 };
        assert!(
            !still_alive,
            "background grandchild pid {bg_pid} must be killed with process group"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_verify_triggers_once_per_user_turn_on_recorded_edits_and_includes_errors() {
        let mut tracker = AutoVerifyTracker {
            enabled: true,
            ..Default::default()
        };
        let initial_msgs: Vec<protocol::Message> = Vec::new();
        tracker.on_user_submit(&initial_msgs);
        assert!(
            !tracker.on_settled(
                "http://localhost:5173",
                "http://localhost:5173",
                &initial_msgs,
                0
            ),
            "no recorded edits should not trigger auto-verify"
        );

        let mut edit_tool = protocol::Tool {
            name: "edit".into(),
            finished: true,
            ..Default::default()
        };
        edit_tool
            .set_args(&serde_json::json!({"path": "src/App.tsx", "oldText": "a", "newText": "b"}));
        let edited_msgs = vec![protocol::Message {
            tools: vec![edit_tool],
            ..Default::default()
        }];
        assert!(
            !tracker.on_settled(
                "https://example.com",
                "https://example.com",
                &edited_msgs,
                0
            ),
            "non-localhost preview must never trigger auto-verify"
        );
        // Reset baseline to simulate edits happening on a localhost preview.
        tracker.on_user_submit(&initial_msgs);
        assert!(tracker.on_settled(
            "http://localhost:5173",
            "http://localhost:5173",
            &edited_msgs,
            0
        ));
        assert_eq!(tracker.reload_count(), 1);
        let prompt = tracker
            .poll_ready(|_| {
                (
                    false,
                    None,
                    vec!["Uncaught TypeError: Cannot read properties of undefined".into()],
                )
            })
            .unwrap();
        assert!(prompt.contains("http://localhost:5173"));
        assert!(prompt.contains("src/App.tsx"));
        assert!(prompt.contains("Uncaught TypeError"));

        // Second settle without a new user turn must NOT loop!
        let mut write_tool = protocol::Tool {
            name: "write".into(),
            finished: true,
            ..Default::default()
        };
        write_tool.set_args(&serde_json::json!({"path": "src/Fix.tsx", "content": "ok"}));
        let more_edits = vec![
            edited_msgs[0].clone(),
            protocol::Message {
                tools: vec![write_tool],
                ..Default::default()
            },
        ];
        assert!(
            !tracker.on_settled(
                "http://localhost:5173",
                "http://localhost:5173",
                &more_edits,
                0
            ),
            "auto-verify must be capped at 1 automatic pass per user turn"
        );
    }
}
