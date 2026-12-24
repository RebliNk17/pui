//! Cached, read-only Jira ticket status and Atlassian MCP discovery.
//! Detects Jira tickets from chat prose (`ALTM-14666` or `https://.../browse/ALTM-14666`),
//! git branch names (`altm-14666-temporal-db-tls`), and Atlassian MCP tool calls/outputs.
use crate::{
    icons::{self, Icon},
    protocol::{Message, Tool},
    rpc, theme,
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REFRESH_INTERVAL: Duration = Duration::from_secs(45);
const MAX_IN_FLIGHT: usize = 3;
type SharedCache = Arc<Mutex<Cache>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub key: String,
    pub url: String,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Status {
    pub summary: String,
    #[serde(default)]
    pub description: String,
    pub status: String,
    pub issue_type: String,
    pub priority: String,
    pub assignee: String,
    pub url: Option<String>,
    pub updated_at: Option<i64>,
    pub error: Option<String>,
}

impl Status {
    fn is_done(&self) -> bool {
        matches!(
            self.status.to_ascii_lowercase().as_str(),
            "done" | "closed" | "resolved" | "completed" | "cancelled" | "canceled"
        )
    }

    fn needs_refresh(&self) -> bool {
        !self.is_done() || self.error.is_some() || self.status.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct AtlassianConfig {
    pub server_name: String,
    pub base_url: Option<String>,
    pub mcp_url: Option<String>,
    pub oauth_token: Option<String>,
    pub username: Option<String>,
    pub api_token: Option<String>,
    pub ca_bundle: Option<String>,
}

#[derive(Default)]
pub struct Jira {
    pub tickets: Vec<Ticket>,
    pub results: BTreeMap<String, Status>,
    pub config: Option<AtlassianConfig>,
    cache: Option<SharedCache>,
    revision: Option<(u64, String)>,
}

#[derive(Clone, Deserialize, Serialize)]
struct CachedStatus {
    status: Status,
    checked_at: i64,
}

#[derive(Default)]
struct Cache {
    entries: BTreeMap<String, CachedStatus>,
    in_flight: BTreeSet<String>,
    config: Option<AtlassianConfig>,
    config_checked_at: Option<Instant>,
}

impl Cache {
    fn due(&self, key: &str, now: i64) -> bool {
        !self.in_flight.contains(key)
            && self.entries.get(key).is_none_or(|entry| {
                (entry.checked_at == i64::MIN || entry.status.needs_refresh())
                    && !(0..REFRESH_INTERVAL.as_millis() as i64)
                        .contains(&now.saturating_sub(entry.checked_at))
            })
    }

    fn schedule(&mut self, mut tickets: Vec<&Ticket>, now: i64) -> Vec<String> {
        tickets.retain(|t| self.due(&t.key, now));
        tickets.sort_by_key(|t| self.entries.get(&t.key).map(|entry| entry.checked_at));
        let keys: Vec<_> = tickets
            .into_iter()
            .take(MAX_IN_FLIGHT.saturating_sub(self.in_flight.len()))
            .map(|t| t.key.clone())
            .collect();
        self.in_flight.extend(keys.iter().cloned());
        keys
    }

    fn record(&mut self, key: String, mut status: Status, now: i64) {
        if let Some(previous) = self.entries.get(&key) {
            if status.error.is_some() && !previous.status.status.is_empty() {
                status = Status {
                    error: status.error,
                    ..previous.status.clone()
                };
            } else {
                if status.summary.is_empty() && !previous.status.summary.is_empty() {
                    status.summary = previous.status.summary.clone();
                }
                if status.status.is_empty() && !previous.status.status.is_empty() {
                    status.status = previous.status.status.clone();
                }
                if status.issue_type.is_empty() && !previous.status.issue_type.is_empty() {
                    status.issue_type = previous.status.issue_type.clone();
                }
                if status.priority.is_empty() && !previous.status.priority.is_empty() {
                    status.priority = previous.status.priority.clone();
                }
                if status.assignee.is_empty() && !previous.status.assignee.is_empty() {
                    status.assignee = previous.status.assignee.clone();
                }
                if status.url.is_none() && previous.status.url.is_some() {
                    status.url = previous.status.url.clone();
                }
            }
        }
        self.entries.insert(
            key,
            CachedStatus {
                status,
                checked_at: now,
            },
        );
    }

    fn refresh(&mut self, tickets: &[Ticket]) {
        for t in tickets {
            if let Some(entry) = self.entries.get_mut(&t.key) {
                entry.checked_at = i64::MIN;
            }
        }
    }
}

fn shared_cache(ctx: &egui::Context) -> SharedCache {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(egui::Id::new("jira-status-service"), || {
            Arc::new(Mutex::new(Cache::default()))
        })
        .clone()
    })
}

/// Rejects common technical/standard acronyms so e.g. `CVE-2026`, `UTF-8`, `SHA-256`,
/// `HTTP-504`, `RFC-3339`, or `PR-100` are never mistaken for Jira ticket keys.
fn is_excluded_prefix(prefix: &str) -> bool {
    matches!(
        prefix,
        "CVE"
            | "CWE"
            | "GHSA"
            | "UTF"
            | "SHA"
            | "AES"
            | "RSA"
            | "TLS"
            | "SSL"
            | "SSH"
            | "HTTP"
            | "HTTPS"
            | "TCP"
            | "UDP"
            | "DNS"
            | "ISO"
            | "RFC"
            | "IEEE"
            | "ANSI"
            | "POSIX"
            | "ARM"
            | "AMD"
            | "X86"
            | "CPU"
            | "GPU"
            | "RAM"
            | "ROM"
            | "USB"
            | "PCI"
            | "MAC"
            | "WIN"
            | "IOS"
            | "OSX"
            | "API"
            | "SDK"
            | "CLI"
            | "GUI"
            | "URL"
            | "URI"
            | "URN"
            | "SQL"
            | "HTML"
            | "CSS"
            | "XML"
            | "JSON"
            | "YAML"
            | "TOML"
            | "CSV"
            | "TSV"
            | "PDF"
            | "PNG"
            | "JPG"
            | "JPEG"
            | "GIF"
            | "SVG"
            | "WEBP"
            | "MP4"
            | "MP3"
            | "WAV"
            | "ZIP"
            | "TAR"
            | "GZIP"
            | "ZSTD"
            | "JWT"
            | "OIDC"
            | "SAML"
            | "LDAP"
            | "CORS"
            | "CSRF"
            | "XSS"
            | "OWASP"
            | "FIFO"
            | "LIFO"
            | "UUID"
            | "ULID"
            | "BASE"
            | "INT"
            | "UINT"
            | "FLOAT"
            | "PEP"
            | "EIP"
            | "BIP"
            | "MIP"
            | "PR"
            | "MR"
            | "PID"
            | "UID"
            | "GID"
            | "EOF"
            | "EOL"
            | "TTL"
            | "QPS"
            | "RPS"
            | "SLA"
            | "SLO"
            | "SLI"
            | "VPC"
            | "IAM"
            | "EKS"
            | "GKE"
            | "AKS"
            | "EC2"
            | "RDS"
            | "S3"
            | "GCS"
            | "K8S"
    )
}

/// Validates and normalizes an uppercase Jira key (`PROJ-123` / `ALTM-14666`).
pub fn parse_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c: char| {
        matches!(
            c,
            '*' | '`'
                | '_'
                | '~'
                | '('
                | ')'
                | '['
                | ']'
                | '<'
                | '>'
                | '"'
                | '\''
                | ','
                | '.'
                | ';'
                | ':'
                | '!'
                | '?'
        )
    });
    let (prefix, number_str) = trimmed.split_once('-')?;
    if !(2..=10).contains(&prefix.len())
        || !prefix.bytes().next()?.is_ascii_uppercase()
        || !prefix
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        || is_excluded_prefix(prefix)
    {
        return None;
    }
    if !(1..=7).contains(&number_str.len())
        || number_str.starts_with('0')
        || !number_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(format!("{prefix}-{number_str}"))
}

/// Parses a Jira browse URL (`https://<domain>.atlassian.net/browse/ALTM-14666` or `.../jira/.../ALTM-14666`).
pub fn parse_url(url: &str) -> Option<Ticket> {
    let trimmed = url
        .trim()
        .trim_end_matches(['.', ',', ')', ']', ';', '"', '\'']);
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return None;
    }
    if let Some((base, rest)) = trimmed.split_once("/browse/") {
        let key_part = rest
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let key = parse_key(&key_part)?;
        return Some(Ticket {
            url: format!("{base}/browse/{key}"),
            key,
        });
    }
    if trimmed.contains(".atlassian.net/")
        && let Some(idx) = trimmed.find("selectedIssue=")
    {
        let after = &trimmed[idx + "selectedIssue=".len()..];
        let key_part = after
            .split(['&', '#', '/', ' '])
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let key = parse_key(&key_part)?;
        let host_end = trimmed.find(".atlassian.net/")? + ".atlassian.net".len();
        let base = &trimmed[..host_end];
        return Some(Ticket {
            url: format!("{base}/browse/{key}"),
            key,
        });
    }
    None
}

/// Extracts a Jira ticket key from a Git branch name (e.g. `altm-14666-temporal-db-tls` -> `ALTM-14666`).
pub fn extract_from_branch(branch: &str) -> Option<String> {
    for segment in branch.split(['/', '_', ' ']) {
        let parts: Vec<&str> = segment.split('-').collect();
        for window in parts.windows(2) {
            let candidate = format!("{}-{}", window[0].to_ascii_uppercase(), window[1]);
            if let Some(key) = parse_key(&candidate) {
                return Some(key);
            }
        }
    }
    None
}

/// Discovers Atlassian MCP server configuration from Pui's managed `pi-agent/mcp.json`,
/// `.pi/mcp.json`, `.mcp.json`, or `~/.pi/agent/mcp.json`, along with OAuth tokens from `mcp-auth.json`.
pub fn detect_atlassian_config(cwd: Option<&Path>) -> Option<AtlassianConfig> {
    let mut paths = Vec::new();
    if let Some(cwd) = cwd {
        paths.push(cwd.join(".pi").join("mcp.json"));
        paths.push(cwd.join(".mcp.json"));
    }
    if let Some(data_dir) = dirs::data_dir() {
        paths.push(data_dir.join("pui").join("pi-agent").join("mcp.json"));
    }
    if let Some(home) = dirs::home_dir() {
        paths.push(
            home.join("Library")
                .join("Application Support")
                .join("pui")
                .join("pi-agent")
                .join("mcp.json"),
        );
        paths.push(home.join(".pi").join("agent").join("mcp.json"));
        paths.push(home.join(".claude.json"));
    }

    detect_atlassian_in(paths, load_atlassian_oauth_token().map(|(token, _)| token))
}

fn detect_atlassian_in(
    paths: Vec<std::path::PathBuf>,
    oauth_token: Option<String>,
) -> Option<AtlassianConfig> {
    let mut fallback_base_url: Option<String> = None;
    let mut fallback_cfg: Option<AtlassianConfig> = None;

    for path in paths {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(servers) = val.get("mcpServers").and_then(Value::as_object) else {
            continue;
        };
        // First pass: capture any configured JIRA_URL / CONFLUENCE_URL even on disabled entries
        // so OAuth HTTP `atlassian` entries know the default cloudId/site domain.
        for (_name, cfg) in servers {
            if let Some(env) = cfg.get("env").and_then(Value::as_object) {
                if let Some(jira_url) = env.get("JIRA_URL").and_then(Value::as_str) {
                    let trimmed = jira_url.trim().trim_end_matches('/');
                    if !trimmed.is_empty() {
                        fallback_base_url.get_or_insert_with(|| trimmed.to_owned());
                    }
                } else if let Some(conf) = env.get("CONFLUENCE_URL").and_then(Value::as_str) {
                    let trimmed = conf.trim().trim_end_matches('/').trim_end_matches("/wiki");
                    if !trimmed.is_empty() {
                        fallback_base_url.get_or_insert_with(|| trimmed.to_owned());
                    }
                }
            }
        }
        for (name, cfg) in servers {
            let enabled = cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let lower = name.to_ascii_lowercase();
            let env = cfg.get("env").and_then(Value::as_object);
            let has_jira_env =
                env.is_some_and(|e| e.contains_key("JIRA_URL") || e.contains_key("CONFLUENCE_URL"));
            let url_str = cfg.get("url").and_then(Value::as_str).unwrap_or_default();
            let is_atlassian = lower.contains("atlassian")
                || lower.contains("jira")
                || has_jira_env
                || url_str.contains("atlassian");
            if !is_atlassian {
                continue;
            }
            let mut base_url = env
                .and_then(|e| e.get("JIRA_URL"))
                .and_then(Value::as_str)
                .map(|s| s.trim().trim_end_matches('/').to_owned());
            if base_url.is_none()
                && let Some(conf) = env
                    .and_then(|e| e.get("CONFLUENCE_URL"))
                    .and_then(Value::as_str)
            {
                let trimmed = conf.trim().trim_end_matches('/').trim_end_matches("/wiki");
                if !trimmed.is_empty() {
                    base_url = Some(trimmed.to_owned());
                }
            }
            if base_url.is_none() {
                base_url = fallback_base_url.clone();
            }
            let mcp_url = (!url_str.trim().is_empty()).then(|| url_str.trim().to_owned());
            let username = env
                .and_then(|e| {
                    e.get("JIRA_USERNAME")
                        .or_else(|| e.get("CONFLUENCE_USERNAME"))
                })
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            let api_token = env
                .and_then(|e| {
                    e.get("JIRA_API_TOKEN")
                        .or_else(|| e.get("CONFLUENCE_API_TOKEN"))
                })
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            let mut ca_bundle = env
                .and_then(|e| {
                    e.get("SSL_CERT_FILE")
                        .or_else(|| e.get("REQUESTS_CA_BUNDLE"))
                })
                .and_then(Value::as_str)
                .map(str::to_owned);
            if ca_bundle
                .as_deref()
                .is_some_and(|p| !Path::new(p).is_file())
                && let Some(args) = cfg.get("args").and_then(Value::as_array)
            {
                for arg in args.iter().filter_map(Value::as_str) {
                    if let Some((host, _)) = arg.split_once(':')
                        && host.ends_with(".pem")
                        && Path::new(host).is_file()
                    {
                        ca_bundle = Some(host.to_owned());
                        break;
                    }
                }
            }
            let built = AtlassianConfig {
                server_name: name.clone(),
                base_url,
                mcp_url,
                oauth_token: oauth_token.clone(),
                username,
                api_token,
                ca_bundle,
            };
            if enabled {
                return Some(built);
            }
            if fallback_cfg.is_none() {
                fallback_cfg = Some(built);
            }
        }
    }
    fallback_cfg
}

fn load_atlassian_oauth_token() -> Option<(String, String)> {
    let mut auth_paths = Vec::new();
    if let Some(data_dir) = dirs::data_dir() {
        auth_paths.push(data_dir.join("pui").join("pi-agent").join("mcp-auth.json"));
    }
    if let Some(home) = dirs::home_dir() {
        auth_paths.push(
            home.join("Library")
                .join("Application Support")
                .join("pui")
                .join("pi-agent")
                .join("mcp-auth.json"),
        );
        auth_paths.push(home.join(".pi").join("agent").join("mcp-auth.json"));
    }
    for path in auth_paths {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(obj) = val.as_object() else {
            continue;
        };
        for (key, entry) in obj {
            let server_url = entry
                .get("serverUrl")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !key.to_ascii_lowercase().contains("atlassian")
                && !server_url.to_ascii_lowercase().contains("atlassian")
            {
                continue;
            }
            if let Some(tok) = entry
                .get("tokens")
                .and_then(|t| t.get("access_token"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                return Some((tok.trim().to_owned(), server_url.to_owned()));
            }
        }
    }
    None
}

pub fn ticket_url_for(key: &str, base_url: Option<&str>) -> String {
    let base = base_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("https://atlassian.net");
    format!("{}/browse/{key}", base.trim_end_matches('/'))
}

fn scan_text_for_tickets(
    text: &str,
    default_base: Option<&str>,
    found: &mut BTreeMap<String, Ticket>,
) {
    // 1. Explicit browse URLs
    for (index, _) in text.match_indices("https://") {
        let token = text[index..]
            .split(|c: char| c.is_whitespace() || "<>\"'`)]},;!?".contains(c))
            .next()
            .unwrap_or_default();
        if let Some(ticket) = parse_url(token) {
            found.insert(ticket.key.clone(), ticket);
        }
    }
    // 2. Bare or bold/code ticket keys (`ALTM-14666`, `**ALTM-14666**`, `(ALTM-14666)`)
    for word in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '(' | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | '"'
                    | '\''
                    | '`'
                    | '*'
                    | '_'
                    | ','
                    | '.'
                    | ';'
                    | ':'
                    | '!'
                    | '?'
                    | '/'
                    | '\\'
                    | '|'
            )
    }) {
        if let Some(key) = parse_key(word) {
            found.entry(key.clone()).or_insert_with(|| Ticket {
                url: ticket_url_for(&key, default_base),
                key,
            });
        }
    }
}

/// Parses Jira issue metadata from Atlassian MCP tool calls and JSON/text outputs.
fn extract_from_tool(
    tool: &Tool,
    default_base: Option<&str>,
    found: &mut BTreeMap<String, Ticket>,
    statuses: &mut BTreeMap<String, Status>,
) {
    for child in &tool.children {
        extract_from_tool(child, default_base, found, statuses);
    }
    let lower_name = tool.name.to_ascii_lowercase();
    let is_jira_tool = lower_name.contains("jira")
        || lower_name.contains("atlassian")
        || (lower_name == "codemode"
            && (tool.code.contains("jira") || tool.output.contains("jira")));
    if !is_jira_tool {
        return;
    }
    if !tool.args.is_empty()
        && let Ok(args) = serde_json::from_str::<Value>(&tool.args)
    {
        for field in ["issue_key", "issueIdOrKey", "key", "issue"] {
            if let Some(raw_key) = args.get(field).and_then(Value::as_str)
                && let Some(key) = parse_key(&raw_key.to_ascii_uppercase())
            {
                found.entry(key.clone()).or_insert_with(|| Ticket {
                    url: ticket_url_for(&key, default_base),
                    key,
                });
            }
        }
    }
    if tool.output.is_empty() || tool.failed {
        return;
    }
    parse_jira_json_blob(&tool.output, default_base, found, statuses);
}

fn parse_jira_json_blob(
    raw: &str,
    default_base: Option<&str>,
    found: &mut BTreeMap<String, Ticket>,
    statuses: &mut BTreeMap<String, Status>,
) {
    let trimmed = raw.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        visit_jira_value(&val, default_base, found, statuses);
        return;
    }
    // Codemode or prefixed output may contain JSON lines/objects.
    for line in trimmed.lines() {
        let l = line.trim();
        if (l.starts_with('{') || l.starts_with('['))
            && let Ok(val) = serde_json::from_str::<Value>(l)
        {
            visit_jira_value(&val, default_base, found, statuses);
        }
    }
}

fn visit_jira_value(
    val: &Value,
    default_base: Option<&str>,
    found: &mut BTreeMap<String, Ticket>,
    statuses: &mut BTreeMap<String, Status>,
) {
    match val {
        Value::Object(map) => {
            if let Some(key_str) = map.get("key").and_then(Value::as_str)
                && let Some(key) = parse_key(key_str)
            {
                let fields = map.get("fields");
                let summary = map
                    .get("summary")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        fields
                            .and_then(|f| f.get("summary"))
                            .and_then(Value::as_str)
                    })
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let description = map
                    .get("description")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        fields
                            .and_then(|f| f.get("description"))
                            .and_then(Value::as_str)
                    })
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let status = map
                    .get("status")
                    .and_then(|s| s.as_str().or_else(|| s.get("name").and_then(Value::as_str)))
                    .or_else(|| {
                        fields.and_then(|f| f.get("status")).and_then(|s| {
                            s.as_str().or_else(|| s.get("name").and_then(Value::as_str))
                        })
                    })
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let issue_type = map
                    .get("issue_type")
                    .or_else(|| map.get("issuetype"))
                    .and_then(|t| t.as_str().or_else(|| t.get("name").and_then(Value::as_str)))
                    .or_else(|| {
                        fields
                            .and_then(|f| f.get("issuetype").or_else(|| f.get("issue_type")))
                            .and_then(|t| {
                                t.as_str().or_else(|| t.get("name").and_then(Value::as_str))
                            })
                    })
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let priority = map
                    .get("priority")
                    .and_then(|p| p.as_str().or_else(|| p.get("name").and_then(Value::as_str)))
                    .or_else(|| {
                        fields.and_then(|f| f.get("priority")).and_then(|p| {
                            p.as_str().or_else(|| p.get("name").and_then(Value::as_str))
                        })
                    })
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let assignee = map
                    .get("assignee")
                    .and_then(|a| {
                        a.as_str().or_else(|| {
                            a.get("displayName")
                                .or_else(|| a.get("display_name"))
                                .or_else(|| a.get("name"))
                                .and_then(Value::as_str)
                        })
                    })
                    .or_else(|| {
                        fields.and_then(|f| f.get("assignee")).and_then(|a| {
                            a.as_str().or_else(|| {
                                a.get("displayName")
                                    .or_else(|| a.get("display_name"))
                                    .or_else(|| a.get("name"))
                                    .and_then(Value::as_str)
                            })
                        })
                    })
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let url = map
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                    .map(str::to_owned)
                    .or_else(|| {
                        map.get("self")
                            .and_then(Value::as_str)
                            .and_then(|self_url| {
                                let idx = self_url.find("/rest/api/")?;
                                Some(format!("{}/browse/{key}", &self_url[..idx]))
                            })
                    })
                    .or_else(|| default_base.map(|b| ticket_url_for(&key, Some(b))));

                let resolved_url = url
                    .clone()
                    .unwrap_or_else(|| ticket_url_for(&key, default_base));
                found.insert(
                    key.clone(),
                    Ticket {
                        key: key.clone(),
                        url: resolved_url,
                    },
                );
                if !summary.is_empty() || !status.is_empty() {
                    statuses.insert(
                        key,
                        Status {
                            summary,
                            description,
                            status: if status.is_empty() {
                                "Open".into()
                            } else {
                                status
                            },
                            issue_type,
                            priority,
                            assignee,
                            url,
                            updated_at: None,
                            error: None,
                        },
                    );
                }
            }
            for child in map.values() {
                if let Value::String(s) = child
                    && (s.starts_with('{') || s.starts_with('['))
                    && let Ok(nested) = serde_json::from_str::<Value>(s)
                {
                    visit_jira_value(&nested, default_base, found, statuses);
                } else {
                    visit_jira_value(child, default_base, found, statuses);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                visit_jira_value(item, default_base, found, statuses);
            }
        }
        _ => {}
    }
}

pub fn referenced(
    messages: &[Message],
    branch: &str,
    default_base: Option<&str>,
) -> (Vec<Ticket>, BTreeMap<String, Status>) {
    let mut found = BTreeMap::new();
    let mut statuses = BTreeMap::new();
    if let Some(branch_key) = extract_from_branch(branch) {
        found.insert(
            branch_key.clone(),
            Ticket {
                url: ticket_url_for(&branch_key, default_base),
                key: branch_key,
            },
        );
    }
    for message in messages
        .iter()
        .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
    {
        scan_text_for_tickets(&message.text, default_base, &mut found);
        for tool in &message.tools {
            extract_from_tool(tool, default_base, &mut found, &mut statuses);
        }
    }
    (found.into_values().collect(), statuses)
}

impl Jira {
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        cwd: &Path,
        branch: &str,
        messages: &[Message],
        revision: u64,
        demo: bool,
    ) {
        let cache = self.cache.get_or_insert_with(|| shared_cache(ctx)).clone();
        if !demo {
            let mut cached = cache.lock().unwrap();
            let needs_cfg = cached
                .config_checked_at
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(15));
            if needs_cfg {
                cached.config = detect_atlassian_config(Some(cwd));
                cached.config_checked_at = Some(Instant::now());
            }
            self.config = cached.config.clone();
        } else if self.config.is_none() {
            self.config = Some(AtlassianConfig {
                server_name: "atlassian".into(),
                base_url: Some("https://chainalysis.atlassian.net".into()),
                mcp_url: Some("https://mcp.atlassian.com/v2/mcp".into()),
                oauth_token: None,
                username: None,
                api_token: None,
                ca_bundle: None,
            });
        }

        let base_url = self.config.as_ref().and_then(|c| c.base_url.as_deref());
        let rev_key = (revision, branch.to_owned());
        let changed = self.revision.as_ref() != Some(&rev_key);
        if changed {
            self.revision = Some(rev_key);
            let (tickets, extracted) = referenced(messages, branch, base_url);
            self.tickets = tickets;
            if !extracted.is_empty() {
                let now = chrono::Utc::now().timestamp_millis();
                let mut cached = cache.lock().unwrap();
                for (k, st) in extracted {
                    cached.record(k.clone(), st.clone(), now);
                    self.results.insert(k, st);
                }
            }
        }

        if self.tickets.is_empty() {
            self.results.clear();
            ctx.data_mut(|d| {
                d.insert_temp(
                    egui::Id::new("jira-ticket-urls"),
                    BTreeMap::<String, String>::new(),
                );
                d.insert_temp(
                    egui::Id::new("jira-status-cache"),
                    BTreeMap::<String, Status>::new(),
                );
            });
            return;
        }

        if !demo {
            let mut cached = cache.lock().unwrap();
            for ticket in &self.tickets {
                if let Some(entry) = cached.entries.get(&ticket.key) {
                    self.results
                        .insert(ticket.key.clone(), entry.status.clone());
                }
            }
            if let Some(cfg) = self.config.clone().filter(|c| {
                (c.mcp_url.is_some() && c.oauth_token.is_some())
                    || (c.base_url.is_some() && c.username.is_some() && c.api_token.is_some())
            }) {
                let now = chrono::Utc::now().timestamp_millis();
                let refs: Vec<&Ticket> = self.tickets.iter().collect();
                for key in cached.schedule(refs, now) {
                    let cache = cache.clone();
                    let ctx = ctx.clone();
                    let cfg = cfg.clone();
                    std::thread::spawn(move || {
                        let status = fetch_from_jira_rest(&key, &cfg);
                        let mut cached = cache.lock().unwrap();
                        cached.record(key.clone(), status, chrono::Utc::now().timestamp_millis());
                        cached.in_flight.remove(&key);
                        drop(cached);
                        ctx.request_repaint();
                    });
                }
            }
        }

        let url_map: BTreeMap<String, String> = self
            .tickets
            .iter()
            .map(|t| {
                let url = self
                    .results
                    .get(&t.key)
                    .and_then(|s| s.url.clone())
                    .unwrap_or_else(|| t.url.clone());
                (t.key.clone(), url)
            })
            .collect();
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("jira-ticket-urls"), url_map);
            d.insert_temp(egui::Id::new("jira-status-cache"), self.results.clone());
        });
    }

    pub fn show(&mut self, ui: &mut egui::Context, panel_ui: &mut egui::Ui) -> Option<String> {
        let _ = ui;
        let colors = theme::palette(panel_ui.ctx());
        let mut ask_agent_to_sync = None;
        if self.tickets.is_empty() {
            panel_ui.label(theme::small(
                panel_ui,
                "No Jira tickets detected in this session.",
            ));
            return None;
        }
        panel_ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.spacing_mut().interact_size.y = 20.0;
            if let Some(cfg) = &self.config {
                let (sub_rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 18.0),
                    egui::Sense::hover(),
                );
                // Align dot center with the card chevron (`x = sub_rect.left() + 7.0`)
                // and text left edge with the card title (`x = sub_rect.left() + 20.0`).
                let dot_center = egui::pos2(sub_rect.left() + 7.0, sub_rect.center().y);
                ui.painter().circle_filled(dot_center, 3.0, colors.green);
                let host = cfg
                    .base_url
                    .as_deref()
                    .and_then(|u| {
                        u.strip_prefix("https://")
                            .or_else(|| u.strip_prefix("http://"))
                    })
                    .unwrap_or(&cfg.server_name);
                let sub_text = format!("Atlassian MCP · {} ({host})", cfg.server_name);
                let mut sub_job = egui::text::LayoutJob::simple_singleline(
                    sub_text,
                    egui::FontId::proportional(10.0),
                    colors.muted,
                );
                sub_job.wrap.max_width = (sub_rect.width() - 20.0).max(20.0);
                sub_job.wrap.max_rows = 1;
                sub_job.wrap.break_anywhere = true;
                let sub_galley = ui.painter().layout_job(sub_job);
                ui.painter().galley(
                    egui::pos2(
                        sub_rect.left() + 20.0,
                        sub_rect.center().y - sub_galley.size().y * 0.5,
                    ),
                    sub_galley,
                    colors.muted,
                );
                ui.add_space(2.0);
            }
            for ticket in &self.tickets {
                let status = self.results.get(&ticket.key);
                ticket_row(ui, ticket, status);
            }
            ui.add_space(5.0);
            ui.separator();
            let done_count = self
                .tickets
                .iter()
                .filter(|t| self.results.get(&t.key).is_some_and(Status::is_done))
                .count();
            ui.horizontal(|ui| {
                let summary = format!("{} ticket(s) · {done_count} done", self.tickets.len());
                ui.label(theme::small(ui, summary).size(10.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::labeled_button(ui, Icon::Refresh, "Refresh", true).clicked() {
                        if let Some(cache) = &self.cache {
                            cache.lock().unwrap().refresh(&self.tickets);
                            ui.ctx().request_repaint();
                        }
                        if self.config.as_ref().is_some_and(|c| c.api_token.is_none())
                            && let Some(first) = self.tickets.first()
                        {
                            ask_agent_to_sync = Some(first.key.clone());
                        }
                    }
                });
            });
        });
        ask_agent_to_sync
    }
}

fn status_badge_color(status: &str, colors: &theme::Palette) -> egui::Color32 {
    let lower = status.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "done" | "closed" | "resolved" | "completed" | "released"
    ) {
        colors.green
    } else if lower.contains("progress")
        || lower.contains("review")
        || lower.contains("testing")
        || lower.contains("active")
    {
        colors.accent
    } else if lower.contains("block") || lower.contains("fail") || lower.contains("reject") {
        colors.red
    } else {
        colors.muted
    }
}

fn ticket_row(ui: &mut egui::Ui, ticket: &Ticket, status: Option<&Status>) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let state_label = status
        .map(|s| s.status.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Jira");
    let summary_text = status
        .map(|s| s.summary.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Click to open in Jira");
    let row_h = if status.is_some_and(|s| !s.summary.is_empty()) {
        38.0
    } else {
        24.0
    };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_h),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Link,
            ui.is_enabled(),
            format!("{} · {state_label} · {summary_text}", ticket.key),
        )
    });
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        if hovered {
            ui.painter().rect_filled(rect, 6, colors.hover);
        }
        let top_y = if row_h > 28.0 {
            rect.top() + 11.0
        } else {
            rect.center().y
        };
        let badge_color = status_badge_color(state_label, colors);
        // Small Jira ticket icon aligned with the card chevron (`x = rect.left() + 7.0`)
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 7.0, top_y),
            egui::Vec2::splat(12.0),
        );
        ui.painter().rect_stroke(
            icon_rect,
            3,
            egui::Stroke::new(1.3, colors.accent),
            egui::StrokeKind::Inside,
        );
        ui.painter()
            .circle_filled(icon_rect.center(), 2.2, colors.accent);

        // Key label aligned with the card header title (`x = rect.left() + 20.0`)
        let key_galley = ui.painter().layout_no_wrap(
            ticket.key.clone(),
            egui::FontId::new(12.0, egui::FontFamily::Name("body-bold".into())),
            if hovered { colors.accent } else { colors.text },
        );
        let key_pos = egui::pos2(rect.left() + 20.0, top_y - key_galley.size().y * 0.5);
        ui.painter()
            .galley(key_pos, key_galley.clone(), colors.text);

        // Status pill flush-right on the row (`rect.right()`)
        let badge_galley = ui.painter().layout_no_wrap(
            state_label.to_owned(),
            egui::FontId::proportional(10.5),
            badge_color,
        );
        let pill_w = badge_galley.size().x + 10.0;
        let pill_rect = egui::Rect::from_min_size(
            egui::pos2(
                (rect.right() - pill_w).max(key_pos.x + key_galley.size().x + 6.0),
                top_y - 9.0,
            ),
            egui::vec2(pill_w, 18.0),
        );
        ui.painter().rect(
            pill_rect,
            5,
            badge_color.gamma_multiply(0.14),
            egui::Stroke::new(0.75, badge_color.gamma_multiply(0.24)),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(
            pill_rect.center() - badge_galley.size() * 0.5,
            badge_galley,
            badge_color,
        );

        // Summary line underneath if available, aligned to `x = rect.left() + 20.0`
        if row_h > 28.0 {
            let sum_y = rect.top() + 26.0;
            let max_w = (rect.width() - 20.0).max(40.0);
            let mut sum_job = egui::text::LayoutJob::simple_singleline(
                summary_text.to_owned(),
                egui::FontId::proportional(11.0),
                colors.muted,
            );
            sum_job.wrap.max_width = max_w;
            sum_job.wrap.max_rows = 1;
            sum_job.wrap.break_anywhere = true;
            let sum_galley = ui.painter().layout_job(sum_job);
            ui.painter().galley(
                egui::pos2(rect.left() + 20.0, sum_y - sum_galley.size().y * 0.5),
                sum_galley,
                colors.muted,
            );
        }
    }
    let target_url = status
        .and_then(|s| s.url.as_deref())
        .unwrap_or(&ticket.url)
        .to_owned();
    if response.clicked() || response.clicked_with_open_in_background() {
        ui.ctx().open_url(egui::OpenUrl {
            url: target_url.clone(),
            new_tab: true,
        });
    }
    response.context_menu(|ui| {
        theme::menu_controls(ui);
        if ui.button("Open in Jira").clicked() {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(target_url.clone()));
            ui.close();
        }
        if ui.button("Copy ticket key").clicked() {
            ui.ctx().copy_text(ticket.key.clone());
            ui.close();
        }
        if ui.button("Copy Jira URL").clicked() {
            ui.ctx().copy_text(target_url.clone());
            ui.close();
        }
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.set_max_width(320.0);
            ui.label(egui::RichText::new(&ticket.key).strong());
            if let Some(st) = status {
                if !st.summary.is_empty() {
                    ui.label(&st.summary);
                }
                let mut meta = Vec::new();
                if !st.status.is_empty() {
                    meta.push(st.status.as_str());
                }
                if !st.issue_type.is_empty() {
                    meta.push(st.issue_type.as_str());
                }
                if !st.priority.is_empty() {
                    meta.push(st.priority.as_str());
                }
                if !st.assignee.is_empty() {
                    meta.push(st.assignee.as_str());
                }
                if !meta.is_empty() {
                    ui.label(theme::small(ui, meta.join(" · ")));
                }
                if let Some(err) = &st.error {
                    ui.label(theme::small(ui, err));
                }
            } else {
                ui.label(theme::small(ui, &target_url));
            }
        })
}

/// Resolves a Jira ticket URL or key (`ALTM-14666`) against the active session's discovered tickets/cache.
pub(crate) fn reference(ctx: &egui::Context, url_or_key: &str) -> Option<(Ticket, Option<Status>)> {
    let ticket = if let Some(parsed) = parse_url(url_or_key) {
        parsed
    } else {
        let key = parse_key(url_or_key)?;
        let url = ctx
            .data(|d| d.get_temp::<BTreeMap<String, String>>(egui::Id::new("jira-ticket-urls")))
            .and_then(|m| m.get(&key).cloned())
            .unwrap_or_else(|| ticket_url_for(&key, None));
        Ticket { key, url }
    };
    let status = ctx
        .data(|d| d.get_temp::<BTreeMap<String, Status>>(egui::Id::new("jira-status-cache")))
        .and_then(|m| m.get(&ticket.key).cloned());
    Some((ticket, status))
}

fn fetch_from_atlassian_mcp(key: &str, cfg: &AtlassianConfig) -> Result<Status, String> {
    let mcp_url = cfg.mcp_url.as_deref().ok_or("Missing Atlassian MCP URL")?;
    let token = cfg
        .oauth_token
        .as_deref()
        .ok_or("Atlassian MCP OAuth token unavailable")?;
    let cloud_id = cfg
        .base_url
        .as_deref()
        .and_then(|u| {
            u.strip_prefix("https://")
                .or_else(|| u.strip_prefix("http://"))
        })
        .map(|u| u.trim_end_matches('/'))
        .filter(|u| !u.is_empty())
        .unwrap_or("chainalysis.atlassian.net");

    let init_payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "pui", "version": "1.1.1"}
        }
    })
    .to_string();

    let run_curl = |args: &[&str]| -> Result<String, String> {
        let mut command = Command::new("curl");
        if let Some(path) = rpc::child_path() {
            command.env("PATH", path);
        }
        command.args(args);
        if let Some(ca) = cfg.ca_bundle.as_deref()
            && Path::new(ca).is_file()
        {
            command.args(["--cacert", ca]);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "curl unavailable for Atlassian MCP")?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Atlassian MCP stdout unavailable")?;
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.take(512 * 1024).read_to_end(&mut bytes);
            bytes
        });
        let start = Instant::now();
        let success = loop {
            if let Some(status) = child.try_wait().map_err(|_| "Atlassian MCP fetch failed")? {
                break status.success();
            }
            if start.elapsed() > Duration::from_secs(12) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(40));
        };
        let bytes = reader.join().map_err(|_| "Atlassian MCP reader failed")?;
        if !success {
            return Err("Atlassian MCP request failed".into());
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };

    let auth_header = format!("Authorization: Bearer {token}");
    let init_out = run_curl(&[
        "-sS",
        "-i",
        "--max-time",
        "10",
        "-H",
        "Content-Type: application/json",
        "-H",
        "Accept: application/json, text/event-stream",
        "-H",
        &auth_header,
        "-d",
        &init_payload,
        mcp_url,
    ])?;

    let session_id = init_out
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("mcp-session-id")
                .then(|| v.trim().to_owned())
        })
        .filter(|s| !s.is_empty())
        .ok_or("Atlassian MCP session initialization failed")?;

    let call_payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "getJiraIssue",
            "arguments": {
                "cloudId": cloud_id,
                "issueIdOrKey": key,
                "view": "compact"
            }
        }
    })
    .to_string();
    let session_header = format!("Mcp-Session-Id: {session_id}");
    let call_out = run_curl(&[
        "-sS",
        "--max-time",
        "10",
        "-H",
        "Content-Type: application/json",
        "-H",
        "Accept: application/json, text/event-stream",
        "-H",
        &auth_header,
        "-H",
        &session_header,
        "-d",
        &call_payload,
        mcp_url,
    ])?;

    let mut found = BTreeMap::new();
    let mut statuses = BTreeMap::new();
    for line in call_out.lines() {
        let trimmed = line.trim();
        let json_part = trimmed
            .strip_prefix("data:")
            .map(str::trim)
            .unwrap_or(trimmed);
        if (json_part.starts_with('{') || json_part.starts_with('['))
            && let Ok(val) = serde_json::from_str::<Value>(json_part)
        {
            visit_jira_value(&val, cfg.base_url.as_deref(), &mut found, &mut statuses);
        }
    }
    statuses
        .remove(key)
        .ok_or_else(|| "Ticket not found or inaccessible".to_owned())
}

/// Queries Atlassian MCP `searchJiraIssuesUsingJql` to discover tickets matching
/// the Software Factory's Jira trigger rule.
pub fn search_jira_issues(
    jql: &str,
    cfg: &AtlassianConfig,
) -> Result<Vec<(Ticket, Status)>, String> {
    if cfg.mcp_url.is_some() && cfg.oauth_token.is_some() {
        let mcp_url = cfg.mcp_url.as_deref().ok_or("Missing Atlassian MCP URL")?;
        let token = cfg
            .oauth_token
            .as_deref()
            .ok_or("Atlassian MCP OAuth token unavailable")?;
        let cloud_id = cfg
            .base_url
            .as_deref()
            .and_then(|u| {
                u.strip_prefix("https://")
                    .or_else(|| u.strip_prefix("http://"))
            })
            .map(|u| u.trim_end_matches('/'))
            .filter(|u| !u.is_empty())
            .unwrap_or("chainalysis.atlassian.net");

        let init_payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "pui", "version": "1.1.1"}
            }
        })
        .to_string();

        let run_curl = |args: &[&str]| -> Result<String, String> {
            let mut command = Command::new("curl");
            if let Some(path) = rpc::child_path() {
                command.env("PATH", path);
            }
            command.args(args);
            if let Some(ca) = cfg.ca_bundle.as_deref()
                && Path::new(ca).is_file()
            {
                command.args(["--cacert", ca]);
            }
            let mut child = command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "curl unavailable for Atlassian MCP")?;
            let stdout = child
                .stdout
                .take()
                .ok_or("Atlassian MCP stdout unavailable")?;
            let reader = std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = stdout.take(512 * 1024).read_to_end(&mut bytes);
                bytes
            });
            let start = Instant::now();
            let success = loop {
                if let Some(status) = child.try_wait().map_err(|_| "Atlassian MCP fetch failed")? {
                    break status.success();
                }
                if start.elapsed() > Duration::from_secs(12) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                std::thread::sleep(Duration::from_millis(40));
            };
            let bytes = reader.join().map_err(|_| "Atlassian MCP reader failed")?;
            if !success {
                return Err("Atlassian MCP request failed".into());
            }
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        };

        let auth_header = format!("Authorization: Bearer {token}");
        let init_out = run_curl(&[
            "-sS",
            "-i",
            "--max-time",
            "10",
            "-H",
            "Content-Type: application/json",
            "-H",
            "Accept: application/json, text/event-stream",
            "-H",
            &auth_header,
            "-d",
            &init_payload,
            mcp_url,
        ])?;

        let session_id = init_out
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("mcp-session-id")
                    .then(|| v.trim().to_owned())
            })
            .filter(|s| !s.is_empty())
            .ok_or("Atlassian MCP session initialization failed")?;

        let call_payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "searchJiraIssuesUsingJql",
                "arguments": {
                    "cloudId": cloud_id,
                    "jql": jql,
                    "maxResults": 10,
                    "view": "compact"
                }
            }
        })
        .to_string();
        let session_header = format!("Mcp-Session-Id: {session_id}");
        let call_out = run_curl(&[
            "-sS",
            "--max-time",
            "10",
            "-H",
            "Content-Type: application/json",
            "-H",
            "Accept: application/json, text/event-stream",
            "-H",
            &auth_header,
            "-H",
            &session_header,
            "-d",
            &call_payload,
            mcp_url,
        ])?;

        let mut found = BTreeMap::new();
        let mut statuses = BTreeMap::new();
        for line in call_out.lines() {
            let trimmed = line.trim();
            let json_part = trimmed
                .strip_prefix("data:")
                .map(str::trim)
                .unwrap_or(trimmed);
            if (json_part.starts_with('{') || json_part.starts_with('['))
                && let Ok(val) = serde_json::from_str::<Value>(json_part)
            {
                visit_jira_value(&val, cfg.base_url.as_deref(), &mut found, &mut statuses);
            }
        }
        let mut results = Vec::new();
        for (key, ticket) in found {
            if let Some(st) = statuses.remove(&key) {
                results.push((ticket, st));
            }
        }
        return Ok(results);
    }
    Err("Atlassian MCP OAuth connection not configured".into())
}

fn fetch_from_jira_rest(key: &str, cfg: &AtlassianConfig) -> Status {
    if cfg.mcp_url.is_some()
        && cfg.oauth_token.is_some()
        && let Ok(st) = fetch_from_atlassian_mcp(key, cfg)
    {
        return st;
    }
    let result = (|| -> Result<Value, String> {
        let base = cfg.base_url.as_deref().ok_or("Missing JIRA_URL")?;
        let user = cfg.username.as_deref().ok_or("Missing JIRA_USERNAME")?;
        let token = cfg.api_token.as_deref().ok_or("Missing JIRA_API_TOKEN")?;
        let endpoint = format!(
            "{}/rest/api/2/issue/{key}?fields=summary,status,issuetype,priority,assignee,updated",
            base.trim_end_matches('/')
        );
        let mut command = Command::new("curl");
        if let Some(path) = rpc::child_path() {
            command.env("PATH", path);
        }
        command.args([
            "-sS",
            "--max-time",
            "10",
            "-H",
            "Accept: application/json",
            "--user",
            &format!("{user}:{token}"),
        ]);
        if let Some(ca) = cfg.ca_bundle.as_deref()
            && Path::new(ca).is_file()
        {
            command.args(["--cacert", ca]);
        }
        command.arg(&endpoint);
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "curl unavailable for Jira status")?;
        let stdout = child.stdout.take().ok_or("Jira stdout unavailable")?;
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.take(512 * 1024).read_to_end(&mut bytes);
            bytes
        });
        let start = Instant::now();
        let success = loop {
            if let Some(status) = child.try_wait().map_err(|_| "Jira fetch failed")? {
                break status.success();
            }
            if start.elapsed() > Duration::from_secs(12) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(40));
        };
        let bytes = reader.join().map_err(|_| "Jira reader failed")?;
        if !success {
            return Err("Jira REST request failed".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Jira JSON response".into())
    })();

    match result {
        Ok(raw) => {
            let mut found = BTreeMap::new();
            let mut statuses = BTreeMap::new();
            visit_jira_value(&raw, cfg.base_url.as_deref(), &mut found, &mut statuses);
            statuses.remove(key).unwrap_or_else(|| Status {
                error: Some("Ticket not found or inaccessible".into()),
                ..Default::default()
            })
        }
        Err(err) => Status {
            error: Some(err),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_valid_jira_keys_urls_branches_and_rejects_technical_acronyms() {
        assert_eq!(parse_key("ALTM-14666"), Some("ALTM-14666".into()));
        assert_eq!(parse_key("**ALTM-14666**"), Some("ALTM-14666".into()));
        assert_eq!(parse_key("(PLAT-42):"), Some("PLAT-42".into()));

        // Technical acronyms must never be treated as Jira keys
        for excluded in [
            "CVE-2026", "UTF-8", "SHA-256", "HTTP-504", "TLS-1", "RFC-3339", "PR-100", "K8S-1",
        ] {
            assert_eq!(parse_key(excluded), None, "{excluded} should be excluded");
        }

        let url = "https://chainalysis.atlassian.net/browse/ALTM-14666";
        let ticket = parse_url(url).expect("valid browse url");
        assert_eq!(ticket.key, "ALTM-14666");
        assert_eq!(ticket.url, url);

        assert_eq!(
            extract_from_branch("altm-14666-temporal-db-tls"),
            Some("ALTM-14666".into())
        );
        assert_eq!(
            extract_from_branch("feat/CORE-891_fix_login"),
            Some("CORE-891".into())
        );
    }

    #[test]
    fn atlassian_mcp_prefers_enabled_server_and_fetches_issue_without_live_credentials() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            for step in 0..2 {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(err)
                            if err.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(err) => panic!("MCP client did not connect: {err}"),
                    }
                };
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                assert!(line.starts_with("POST /mcp HTTP/1."));
                let mut headers = BTreeMap::new();
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    let (name, value) = line.split_once(':').unwrap();
                    headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
                }
                assert_eq!(
                    headers.get("authorization").map(String::as_str),
                    Some("Bearer fixture-token")
                );
                let mut bytes = vec![0; headers["content-length"].parse().unwrap()];
                reader.read_exact(&mut bytes).unwrap();
                let packet: Value = serde_json::from_slice(&bytes).unwrap();
                let (extra, mime, payload) = if step == 0 {
                    assert_eq!(packet["method"], "initialize");
                    (
                        "Mcp-Session-Id: fixture-session\r\n",
                        "application/json",
                        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}".to_owned(),
                    )
                } else {
                    assert_eq!(
                        headers.get("mcp-session-id").map(String::as_str),
                        Some("fixture-session")
                    );
                    assert_eq!(packet["method"], "tools/call");
                    assert_eq!(packet["params"]["name"], "getJiraIssue");
                    assert_eq!(
                        packet["params"]["arguments"]["cloudId"],
                        "fixture.atlassian.net"
                    );
                    assert_eq!(packet["params"]["arguments"]["issueIdOrKey"], "FIX-42");
                    (
                        "",
                        "text/event-stream",
                        format!(
                            "data: {}\n\n",
                            json!({"result":{"key":"FIX-42","fields":{"summary":"Fixture issue","status":{"name":"In Progress"}}}})
                        ),
                    )
                };
                write!(socket, "HTTP/1.1 200 OK\r\n{extra}Content-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
            }
        });
        let dir = std::env::temp_dir().join(format!("pui-jira-config-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("mcp.json");
        let config = json!({"mcpServers": {
            "a_disabled_jira": {"enabled": false, "env": {"JIRA_URL": "https://fixture.atlassian.net/"}},
            "b_enabled_atlassian": {"enabled": true, "url": url}
        }});
        fs::write(&path, config.to_string()).unwrap();
        let chosen = detect_atlassian_in(vec![path.clone()], Some("fixture-token".into())).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
        assert_eq!(chosen.server_name, "b_enabled_atlassian");
        assert_eq!(
            chosen.base_url.as_deref(),
            Some("https://fixture.atlassian.net")
        );
        // No REST credentials: this can only pass if the real MCP client succeeds.
        let issue = fetch_from_jira_rest("FIX-42", &chosen);
        server.join().unwrap();
        assert_eq!(issue.summary, "Fixture issue");
        assert_eq!(issue.status, "In Progress");
        assert!(issue.error.is_none());
    }

    #[test]
    fn extracts_tickets_and_statuses_from_messages_and_atlassian_mcp_tool_outputs() {
        let mut msg = Message {
            role: "assistant".into(),
            text: "Added a comment to **ALTM-14666** (comment ID `584294`) and ignored CVE-2026-38754.".into(),
            ..Default::default()
        };
        msg.tools.push(Tool {
            name: "mcp__mcp_atlassian__jira_get_issue".into(),
            args: json!({"issue_key": "ALTM-14666"}).to_string(),
            output: json!({
                "key": "ALTM-14666",
                "fields": {
                    "summary": "temporal-db TLS: enforce sslmode=require for app and migrator",
                    "status": {"name": "In Progress"},
                    "issuetype": {"name": "Task"},
                    "priority": {"name": "High"},
                    "assignee": {"displayName": "Shai Cohen"}
                }
            })
            .to_string(),
            finished: true,
            ..Default::default()
        });

        let (tickets, statuses) =
            referenced(&[msg], "main", Some("https://chainalysis.atlassian.net"));
        assert_eq!(tickets.len(), 1);
        assert_eq!(tickets[0].key, "ALTM-14666");
        assert_eq!(
            tickets[0].url,
            "https://chainalysis.atlassian.net/browse/ALTM-14666"
        );
        let st = statuses.get("ALTM-14666").expect("extracted status");
        assert_eq!(st.status, "In Progress");
        assert_eq!(
            st.summary,
            "temporal-db TLS: enforce sslmode=require for app and migrator"
        );
        assert_eq!(st.issue_type, "Task");
        assert_eq!(st.priority, "High");
        assert_eq!(st.assignee, "Shai Cohen");
    }
}
