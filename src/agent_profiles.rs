//! Custom Agent Personas / Subagent Profiles — reads & writes Claude Code-compatible
//! `.claude/agents/*.md`, `.pi/agents/*.md`, and global `~/.pi/agent/agents/*.md`
//! Markdown files with YAML frontmatter (`name`, `description`, `model`, `access`, `tools`).
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileOrigin {
    Builtin,
    Global,
    RepoClaude,
    RepoPi,
}

impl ProfileOrigin {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Builtin => "Built-in",
            Self::Global => "Global",
            Self::RepoClaude => ".claude/agents",
            Self::RepoPi => ".pi/agents",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentProfile {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub model: Option<String>,
    /// `read-only` | `workspace` | `worktree`
    #[serde(default = "default_access")]
    pub access: String,
    #[serde(default)]
    pub tools: Vec<String>,
    pub system_prompt: String,
    pub origin: ProfileOrigin,
    #[serde(default)]
    pub path: Option<PathBuf>,
}

fn default_access() -> String {
    "read-only".into()
}

impl AgentProfile {
    pub fn to_markdown(&self) -> String {
        let mut out = String::from("---\n");
        out.push_str(&format!("name: {}\n", self.name.trim()));
        if !self.description.trim().is_empty() {
            out.push_str(&format!("description: {}\n", self.description.trim()));
        }
        if let Some(m) = self.model.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!("model: {}\n", m.trim()));
        }
        out.push_str(&format!("access: {}\n", self.access.trim()));
        if !self.tools.is_empty() {
            out.push_str(&format!("tools: {}\n", self.tools.join(", ")));
        }
        out.push_str("---\n\n");
        out.push_str(self.system_prompt.trim());
        out.push('\n');
        out
    }

    pub fn compose_task_prompt(&self, user_task: &str) -> String {
        let mut out = format!("# Agent Persona: {}\n", self.name);
        if !self.description.is_empty() {
            out.push_str(&format!("_{}_\n\n", self.description));
        }
        if !self.tools.is_empty() {
            out.push_str(&format!(
                "**Preferred tool scope**: {}\n\n",
                self.tools.join(", ")
            ));
        }
        out.push_str(self.system_prompt.trim());
        out.push_str("\n\n---\n\n## Assigned Task\n");
        out.push_str(user_task.trim());
        out
    }
}

pub fn parse_profile_markdown(
    raw: &str,
    origin: ProfileOrigin,
    path: PathBuf,
) -> Option<AgentProfile> {
    let trimmed = raw.trim_start();
    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("agent")
        .to_owned();
    let (front, body) = if let Some(rest) = trimmed.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            (&rest[..end], rest[end + 4..].trim())
        } else {
            ("", trimmed)
        }
    } else if let Some(rest) = trimmed.strip_prefix("---\r\n") {
        if let Some(end) = rest.find("\r\n---") {
            (&rest[..end], rest[end + 5..].trim())
        } else {
            ("", trimmed)
        }
    } else {
        ("", trimmed)
    };

    let mut name = fallback_name;
    let mut description = String::new();
    let mut model = None;
    let mut access = "read-only".to_owned();
    let mut tools = Vec::new();

    for line in front.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches('"').trim_matches('\'');
        match key.as_str() {
            "name" if !val.is_empty() => name = val.to_owned(),
            "description" => description = val.to_owned(),
            "model" if !val.is_empty() => model = Some(val.to_owned()),
            "access" if matches!(val, "read-only" | "workspace" | "worktree") => {
                access = val.to_owned();
            }
            "tools" => {
                tools = val
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|t| t.trim().trim_matches('"').trim_matches('\'').to_owned())
                    .filter(|t| !t.is_empty())
                    .collect();
            }
            _ => {}
        }
    }
    if body.is_empty() && description.is_empty() {
        return None;
    }
    Some(AgentProfile {
        name,
        description,
        model,
        access,
        tools,
        system_prompt: body.to_owned(),
        origin,
        path: Some(path),
    })
}

pub fn builtin_profiles() -> Vec<AgentProfile> {
    vec![
        AgentProfile {
            name: "security-auditor".into(),
            description: "Read-only threat & vulnerability reviewer for diffs, auth, and secrets.".into(),
            model: None,
            access: "read-only".into(),
            tools: vec!["read".into(), "bash".into()],
            system_prompt: "You are a principal security engineer. Audit the target code/diff for injection, authz/authn bypasses, secret leaks, path traversal, SSRF, unsafe deserialization, and dependency risks. Report concrete file:line findings with severity and minimal fixes.".into(),
            origin: ProfileOrigin::Builtin,
            path: None,
        },
        AgentProfile {
            name: "code-reviewer".into(),
            description: "Senior staff reviewer focused on correctness, edge cases, and maintainability.".into(),
            model: None,
            access: "read-only".into(),
            tools: vec!["read".into(), "bash".into()],
            system_prompt: "You are a senior code reviewer. Inspect the branch diff carefully for bugs, race conditions, error handling gaps, and missing tests. Prioritize high-signal issues over style nitpicks.".into(),
            origin: ProfileOrigin::Builtin,
            path: None,
        },
        AgentProfile {
            name: "test-writer".into(),
            description: "Isolated worktree specialist that writes deterministic unit & regression tests.".into(),
            model: None,
            access: "worktree".into(),
            tools: vec!["read".into(), "edit".into(), "write".into(), "bash".into()],
            system_prompt: "You specialize in high-signal, fast, deterministic automated tests. Cover boundary cases, failure modes, and regressions without weakening assertions or adding flaky sleeps.".into(),
            origin: ProfileOrigin::Builtin,
            path: None,
        },
        AgentProfile {
            name: "perf-profiler".into(),
            description: "Read-only performance engineer identifying allocations, lock contention, and N+1 queries.".into(),
            model: None,
            access: "read-only".into(),
            tools: vec!["read".into(), "bash".into()],
            system_prompt: "You are a systems performance engineer. Identify hot loops, unnecessary clones/allocations, blocking I/O on UI threads, and algorithmic bottlenecks with measurable optimization proposals.".into(),
            origin: ProfileOrigin::Builtin,
            path: None,
        },
        AgentProfile {
            name: "docs-writer".into(),
            description: "Technical writer keeping READMEs, architecture docs, and changelogs accurate.".into(),
            model: None,
            access: "worktree".into(),
            tools: vec!["read".into(), "edit".into(), "write".into()],
            system_prompt: "You write concise, accurate, developer-focused documentation verified directly against source code and CLI behavior. Never invent flags or unverified behavior.".into(),
            origin: ProfileOrigin::Builtin,
            path: None,
        },
    ]
}

pub fn global_agents_dir() -> Option<PathBuf> {
    crate::runtime::managed_agent_dir()
        .or_else(crate::runtime::pui_agent_dir)
        .map(|d| d.join("agents"))
}

/// Discovers all Agent Profiles across repo `.claude/agents`, repo `.pi/agents`,
/// global `agents/`, and built-in starters (repo definitions override globals/built-ins by name).
pub fn discover_profiles(cwd: &Path) -> Vec<AgentProfile> {
    let mut found: Vec<AgentProfile> = Vec::new();
    let mut push_unique = |profile: AgentProfile| {
        if !found
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&profile.name))
        {
            found.push(profile);
        }
    };

    let dirs = [
        (
            cwd.join(".claude").join("agents"),
            ProfileOrigin::RepoClaude,
        ),
        (cwd.join(".pi").join("agents"), ProfileOrigin::RepoPi),
    ];
    for (dir, origin) in dirs {
        scan_dir(&dir, origin, &mut push_unique);
    }
    if let Some(global) = global_agents_dir() {
        scan_dir(&global, ProfileOrigin::Global, &mut push_unique);
    }
    for bp in builtin_profiles() {
        push_unique(bp);
    }
    found
}

fn scan_dir(dir: &Path, origin: ProfileOrigin, push: &mut impl FnMut(AgentProfile)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
        .collect();
    paths.sort();
    for p in paths {
        if let Ok(raw) = fs::read_to_string(&p)
            && let Some(profile) = parse_profile_markdown(&raw, origin.clone(), p)
        {
            push(profile);
        }
    }
}

pub fn save_profile(
    profile: &AgentProfile,
    cwd: &Path,
    target: ProfileOrigin,
) -> Result<PathBuf, String> {
    let slug: String = profile
        .name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        return Err("Persona name must contain at least one letter or digit.".into());
    }
    let dir = match target {
        ProfileOrigin::RepoClaude => cwd.join(".claude").join("agents"),
        ProfileOrigin::RepoPi => cwd.join(".pi").join("agents"),
        ProfileOrigin::Global | ProfileOrigin::Builtin => {
            global_agents_dir().ok_or("Cannot locate global Pui agents directory")?
        }
    };
    fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let path = dir.join(format!("{slug}.md"));
    fs::write(&path, profile.to_markdown())
        .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_profiles_roundtrip_claude_frontmatter_and_repo_overrides_builtin() {
        let tmp = std::env::temp_dir().join(format!("pui-profiles-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();

        let custom = AgentProfile {
            name: "security-auditor".into(),
            description: "Custom org security auditor".into(),
            model: Some("anthropic/claude-sonnet-4-5".into()),
            access: "read-only".into(),
            tools: vec!["read".into(), "bash".into()],
            system_prompt: "Check OWASP Top 10 and company IAM policies.".into(),
            origin: ProfileOrigin::RepoClaude,
            path: None,
        };
        let saved = save_profile(&custom, &tmp, ProfileOrigin::RepoClaude).unwrap();
        assert!(saved.ends_with(".claude/agents/security-auditor.md"));

        let discovered = discover_profiles(&tmp);
        let auditor = discovered
            .iter()
            .find(|p| p.name == "security-auditor")
            .unwrap();
        assert_eq!(auditor.origin, ProfileOrigin::RepoClaude);
        assert_eq!(auditor.description, "Custom org security auditor");
        assert_eq!(
            auditor.model.as_deref(),
            Some("anthropic/claude-sonnet-4-5")
        );
        assert!(
            auditor
                .compose_task_prompt("Audit PR #42")
                .contains("OWASP Top 10")
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
