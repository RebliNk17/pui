//! Deterministic Lifecycle Hooks Engine (PreToolUse, PostToolUse, UserPromptSubmit,
//! Stop, SessionStart, Notification) with `.claude/settings.json` import, bounded
//! execution, JSON stdin payload, and live run history.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_OUTPUT_BYTES: u64 = 8 * 1024;
const MAX_HISTORY: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum HookEvent {
    PreToolUse,
    PostToolUse,
    UserPromptSubmit,
    Stop,
    SessionStart,
    Notification,
}

impl HookEvent {
    pub const ALL: [Self; 6] = [
        Self::PreToolUse,
        Self::PostToolUse,
        Self::UserPromptSubmit,
        Self::Stop,
        Self::SessionStart,
        Self::Notification,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::Stop => "Stop",
            Self::SessionStart => "SessionStart",
            Self::Notification => "Notification",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::PreToolUse => {
                "Before a tool runs (exit code 2 blocks the call with stderr reason)."
            }
            Self::PostToolUse => {
                "After a tool finishes (great for auto-formatters like rustfmt/prettier)."
            }
            Self::UserPromptSubmit => "When you send a prompt to the agent.",
            Self::Stop => "When an agent turn settles cleanly.",
            Self::SessionStart => "When a chat connects or starts.",
            Self::Notification => "When Pui emits a completion or attention alert.",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookScope {
    #[default]
    Global,
    Repo(PathBuf),
}

impl HookScope {
    pub fn label(&self) -> String {
        match self {
            Self::Global => "Global".into(),
            Self::Repo(p) => p
                .file_name()
                .and_then(|s| s.to_str())
                .map(|n| format!("Repo · {n}"))
                .unwrap_or_else(|| "Repo".into()),
        }
    }

    pub fn applies_to(&self, cwd: &Path) -> bool {
        match self {
            Self::Global => true,
            Self::Repo(root) => cwd.starts_with(root),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HookRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub event: HookEvent,
    /// Pipe-separated tool names or `*` (e.g. `edit|write`, `bash`, `*`).
    #[serde(default = "default_matcher")]
    pub tool_matcher: String,
    pub command: String,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub scope: HookScope,
}

fn default_matcher() -> String {
    "*".into()
}

fn default_timeout() -> u64 {
    15
}

impl HookRule {
    pub fn matches(&self, event: HookEvent, tool_name: Option<&str>, cwd: &Path) -> bool {
        if !self.enabled || self.event != event || !self.scope.applies_to(cwd) {
            return false;
        }
        let matcher = self.tool_matcher.trim();
        if matcher.is_empty() || matcher == "*" {
            return true;
        }
        let Some(tool) = tool_name else {
            return true;
        };
        let lower_tool = tool.to_ascii_lowercase();
        matcher
            .split('|')
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .any(|p| p == "*" || lower_tool == p || lower_tool.contains(&p))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HookPayload {
    pub event: HookEvent,
    pub cwd: PathBuf,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HookRunRecord {
    pub id: String,
    pub hook_id: String,
    pub hook_name: String,
    pub event: HookEvent,
    #[serde(default)]
    pub tool_name: Option<String>,
    pub exit_code: i32,
    pub blocked: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub ran_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HooksStore {
    #[serde(default)]
    pub rules: Vec<HookRule>,
    #[serde(default)]
    pub history: Vec<HookRunRecord>,
}

pub fn default_store_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("pui").join("hooks-v1").join("hooks.json"))
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl HooksStore {
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create hooks dir {}: {e}", parent.display()))?;
        }
        let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|e| format!("Cannot encode hooks: {e}"))?;
        fs::write(&tmp, bytes).map_err(|e| format!("Cannot write hooks temp file: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("Cannot finalize hooks file: {e}"))
    }

    pub fn matching_rules(
        &self,
        event: HookEvent,
        tool_name: Option<&str>,
        cwd: &Path,
    ) -> Vec<HookRule> {
        self.rules
            .iter()
            .filter(|r| r.matches(event, tool_name, cwd))
            .cloned()
            .collect()
    }

    pub fn record_run(&mut self, rec: HookRunRecord) {
        self.history.insert(0, rec);
        if self.history.len() > MAX_HISTORY {
            self.history.truncate(MAX_HISTORY);
        }
    }

    pub fn add_rule(&mut self, rule: HookRule) {
        if let Some(slot) = self.rules.iter_mut().find(|r| r.id == rule.id) {
            *slot = rule;
        } else {
            self.rules.push(rule);
        }
    }

    /// Imports Claude Code-compatible hook entries from `.claude/settings.json`
    /// or `.pui/hooks.json` without duplicating existing commands.
    pub fn import_from_claude_settings(
        &mut self,
        settings_path: &Path,
        scope: HookScope,
    ) -> Result<usize, String> {
        let raw = fs::read_to_string(settings_path)
            .map_err(|e| format!("Cannot read {}: {e}", settings_path.display()))?;
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid JSON in {}: {e}", settings_path.display()))?;
        let Some(hooks_obj) = val.get("hooks").and_then(|h| h.as_object()) else {
            return Ok(0);
        };
        let mut imported = 0usize;
        for event in HookEvent::ALL {
            let Some(entries) = hooks_obj.get(event.label()).and_then(|e| e.as_array()) else {
                continue;
            };
            for entry in entries {
                let matcher = entry
                    .get("matcher")
                    .and_then(|m| m.as_str())
                    .unwrap_or("*")
                    .to_owned();
                let commands: Vec<String> = entry
                    .get("hooks")
                    .and_then(|h| h.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h.get("command").and_then(|c| c.as_str()).map(str::to_owned))
                    .collect();
                for cmd in commands {
                    if cmd.trim().is_empty() {
                        continue;
                    }
                    let exists = self
                        .rules
                        .iter()
                        .any(|r| r.event == event && r.command == cmd && r.tool_matcher == matcher);
                    if !exists {
                        self.rules.push(HookRule {
                            id: format!("hook-{}", &uuid::Uuid::new_v4().to_string()[..8]),
                            name: format!("Imported {} ({})", event.label(), matcher),
                            enabled: true,
                            event,
                            tool_matcher: matcher.clone(),
                            command: cmd,
                            timeout_secs: 15,
                            scope: scope.clone(),
                        });
                        imported += 1;
                    }
                }
            }
        }
        Ok(imported)
    }
}

/// Curated 1-click hook presets covering the most common Claude Code hook workflows.
pub fn builtin_presets() -> Vec<HookRule> {
    vec![
        HookRule {
            id: "preset-rustfmt".into(),
            name: "Rust Auto-Format (rustfmt on edit)".into(),
            enabled: true,
            event: HookEvent::PostToolUse,
            tool_matcher: "edit|write".into(),
            command: r#"case "$PUI_HOOK_PATH" in *.rs) rustfmt "$PUI_HOOK_PATH" ;; esac"#.into(),
            timeout_secs: 15,
            scope: HookScope::Global,
        },
        HookRule {
            id: "preset-prettier".into(),
            name: "JS/TS Auto-Format (Prettier on edit)".into(),
            enabled: true,
            event: HookEvent::PostToolUse,
            tool_matcher: "edit|write".into(),
            command: r#"case "$PUI_HOOK_PATH" in *.ts|*.tsx|*.js|*.jsx|*.json|*.css) npx --no-install prettier --write "$PUI_HOOK_PATH" ;; esac"#.into(),
            timeout_secs: 20,
            scope: HookScope::Global,
        },
        HookRule {
            id: "preset-secret-guard".into(),
            name: "Secret Leak Guard (block private keys on write)".into(),
            enabled: true,
            event: HookEvent::PreToolUse,
            tool_matcher: "edit|write".into(),
            command: r#"if grep -qE 'BEGIN (RSA |OPENSSH |EC )?PRIVATE KEY|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{20,}' "$PUI_HOOK_PATH" 2>/dev/null; then echo "Secret pattern detected in $PUI_HOOK_PATH" >&2; exit 2; fi"#.into(),
            timeout_secs: 10,
            scope: HookScope::Global,
        },
        HookRule {
            id: "preset-stop-audit".into(),
            name: "Append Turn Summary to Local Log on Stop".into(),
            enabled: true,
            event: HookEvent::Stop,
            tool_matcher: "*".into(),
            command: r#"printf '%s\t%s\t%s\n' "$(date -u +%FT%TZ)" "$PUI_HOOK_CWD" "$PUI_HOOK_EVENT" >> "$HOME/.pui-hook-audit.log""#.into(),
            timeout_secs: 5,
            scope: HookScope::Global,
        },
    ]
}

/// Executes a single hook rule with JSON payload on stdin and `PUI_HOOK_*` environment
/// variables, enforcing a hard timeout and bounded output capture.
pub fn execute_hook(rule: &HookRule, payload: &HookPayload) -> HookRunRecord {
    let start = Instant::now();
    let ran_at = now_secs();
    let timeout = Duration::from_secs(rule.timeout_secs.clamp(1, 120));
    let cwd = if payload.cwd.is_dir() {
        payload.cwd.clone()
    } else {
        std::env::temp_dir()
    };

    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", &rule.command]);
        c
    } else {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &rule.command]);
        c
    };
    if let Some(path) = crate::rpc::child_path() {
        cmd.env("PATH", path);
    }
    cmd.current_dir(&cwd)
        .env("PUI_HOOK_EVENT", rule.event.label())
        .env("PUI_HOOK_CWD", cwd.to_string_lossy().to_string())
        .env("PUI_HOOK_TOOL", payload.tool_name.as_deref().unwrap_or(""))
        .env("PUI_HOOK_PATH", payload.file_path.as_deref().unwrap_or(""))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let Ok(mut child) = cmd.spawn() else {
        return HookRunRecord {
            id: format!("hrun-{}", &uuid::Uuid::new_v4().to_string()[..8]),
            hook_id: rule.id.clone(),
            hook_name: rule.name.clone(),
            event: rule.event,
            tool_name: payload.tool_name.clone(),
            exit_code: -1,
            blocked: false,
            duration_ms: start.elapsed().as_millis() as u64,
            stdout: String::new(),
            stderr: "Failed to spawn hook shell process".into(),
            ran_at,
        };
    };

    if let Some(mut stdin) = child.stdin.take() {
        let body = json!({
            "event": rule.event.label(),
            "cwd": cwd.display().to_string(),
            "tool_name": payload.tool_name,
            "file_path": payload.file_path,
            "summary": payload.summary,
        })
        .to_string();
        let _ = stdin.write_all(body.as_bytes());
    }

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stdout {
            let _ = s.take(MAX_OUTPUT_BYTES).read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stderr {
            let _ = s.take(MAX_OUTPUT_BYTES).read_to_end(&mut buf);
        }
        buf
    });

    let deadline = start + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };

    let out_str = String::from_utf8_lossy(&out_reader.join().unwrap_or_default())
        .trim()
        .chars()
        .take(1200)
        .collect::<String>();
    let mut err_str = String::from_utf8_lossy(&err_reader.join().unwrap_or_default())
        .trim()
        .chars()
        .take(1200)
        .collect::<String>();
    if status.is_none() {
        err_str = format!("Hook timed out after {}s\n{err_str}", timeout.as_secs());
    }
    let exit_code = status.and_then(|s| s.code()).unwrap_or(-1);
    let blocked = rule.event == HookEvent::PreToolUse && exit_code == 2;

    HookRunRecord {
        id: format!("hrun-{}", &uuid::Uuid::new_v4().to_string()[..8]),
        hook_id: rule.id.clone(),
        hook_name: rule.name.clone(),
        event: rule.event,
        tool_name: payload.tool_name.clone(),
        exit_code,
        blocked,
        duration_ms: start.elapsed().as_millis() as u64,
        stdout: out_str,
        stderr: err_str,
        ran_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_matcher_and_execution_support_env_stdin_and_exit2_blocking() {
        let tmp = std::env::temp_dir().join(format!("pui-hooks-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();

        let rule = HookRule {
            id: "h-1".into(),
            name: "Block test".into(),
            enabled: true,
            event: HookEvent::PreToolUse,
            tool_matcher: "edit|write".into(),
            command: r#"echo "blocked $PUI_HOOK_TOOL on $PUI_HOOK_PATH" >&2; exit 2"#.into(),
            timeout_secs: 5,
            scope: HookScope::Repo(tmp.clone()),
        };
        assert!(rule.matches(HookEvent::PreToolUse, Some("edit"), &tmp));
        assert!(!rule.matches(HookEvent::PreToolUse, Some("bash"), &tmp));
        assert!(!rule.matches(HookEvent::PostToolUse, Some("edit"), &tmp));

        let payload = HookPayload {
            event: HookEvent::PreToolUse,
            cwd: tmp.clone(),
            tool_name: Some("edit".into()),
            file_path: Some("src/main.rs".into()),
            summary: None,
        };
        let rec = execute_hook(&rule, &payload);
        assert_eq!(rec.exit_code, 2);
        assert!(rec.blocked);
        assert!(rec.stderr.contains("blocked edit on src/main.rs"));

        // Claude settings import
        let claude_json = tmp.join("settings.json");
        fs::write(
            &claude_json,
            r#"{"hooks":{"PostToolUse":[{"matcher":"edit","hooks":[{"type":"command","command":"echo ok"}]}]}}"#,
        )
        .unwrap();
        let mut store = HooksStore::default();
        assert_eq!(
            store
                .import_from_claude_settings(&claude_json, HookScope::Global)
                .unwrap(),
            1
        );
        // Re-importing is idempotent.
        assert_eq!(
            store
                .import_from_claude_settings(&claude_json, HookScope::Global)
                .unwrap(),
            0
        );
        let save_path = tmp.join("hooks.json");
        store.save_to(&save_path).unwrap();
        let reloaded = HooksStore::load_from(&save_path);
        assert_eq!(reloaded.rules.len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }
}
