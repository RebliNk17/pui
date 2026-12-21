//! Curated in-app Marketplace Catalog for 1-click installation of MCP Servers,
//! Skills, Hook Packs, and Agent Personas into Pui.
use crate::{
    agent_profiles::{self, AgentProfile, ProfileOrigin},
    hooks::{HookEvent, HookRule, HookScope, HooksStore},
};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogKind {
    All,
    Mcp,
    Skill,
    Hook,
    Persona,
}

impl CatalogKind {
    pub const ALL: [Self; 5] = [Self::All, Self::Mcp, Self::Skill, Self::Hook, Self::Persona];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Mcp => "MCP Servers",
            Self::Skill => "Skills",
            Self::Hook => "Hook Packs",
            Self::Persona => "Agent Personas",
        }
    }
}

#[derive(Clone, Debug)]
pub enum CatalogPayload {
    McpHttp {
        server_name: &'static str,
        url: &'static str,
    },
    McpStdio {
        server_name: &'static str,
        command: &'static str,
        args: &'static [&'static str],
    },
    Skill {
        skill_name: &'static str,
        skill_md: &'static str,
    },
    Hook {
        rule_id: &'static str,
        event: HookEvent,
        matcher: &'static str,
        command: &'static str,
    },
    Persona {
        name: &'static str,
        access: &'static str,
        prompt: &'static str,
    },
}

#[derive(Clone, Debug)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub category: CatalogKind,
    pub badge: &'static str,
    pub payload: CatalogPayload,
}

pub fn catalog() -> Vec<CatalogEntry> {
    vec![
        // MCP Servers
        CatalogEntry {
            id: "mcp-atlassian",
            title: "Atlassian (Jira & Confluence)",
            summary: "Official Streamable HTTP MCP server with OAuth sign-in for Jira issues and Confluence pages.",
            category: CatalogKind::Mcp,
            badge: "OAuth HTTP",
            payload: CatalogPayload::McpHttp {
                server_name: "atlassian",
                url: "https://mcp.atlassian.com/v2/mcp",
            },
        },
        CatalogEntry {
            id: "mcp-linear",
            title: "Linear",
            summary: "Official Linear MCP connector for reading/updating issues, cycles, and project roadmaps.",
            category: CatalogKind::Mcp,
            badge: "OAuth HTTP",
            payload: CatalogPayload::McpHttp {
                server_name: "linear",
                url: "https://mcp.linear.app/mcp",
            },
        },
        CatalogEntry {
            id: "mcp-sentry",
            title: "Sentry",
            summary: "Inspect production exceptions, stack traces, and release regressions directly inside chat.",
            category: CatalogKind::Mcp,
            badge: "OAuth HTTP",
            payload: CatalogPayload::McpHttp {
                server_name: "sentry",
                url: "https://mcp.sentry.dev/mcp",
            },
        },
        CatalogEntry {
            id: "mcp-context7",
            title: "Context7 Docs",
            summary: "Pull up-to-date, version-accurate library documentation and code examples on demand.",
            category: CatalogKind::Mcp,
            badge: "HTTP",
            payload: CatalogPayload::McpHttp {
                server_name: "context7",
                url: "https://mcp.context7.com/mcp",
            },
        },
        CatalogEntry {
            id: "mcp-playwright",
            title: "Playwright Browser MCP",
            summary: "Headless Playwright automation server for E2E verification, DOM inspection, and accessibility trees.",
            category: CatalogKind::Mcp,
            badge: "npx stdio",
            payload: CatalogPayload::McpStdio {
                server_name: "playwright",
                command: "npx",
                args: &["-y", "@playwright/mcp@latest"],
            },
        },
        CatalogEntry {
            id: "mcp-sequential-thinking",
            title: "Sequential Thinking",
            summary: "Structured multi-step reasoning scratchpad server for complex architectural analysis.",
            category: CatalogKind::Mcp,
            badge: "npx stdio",
            payload: CatalogPayload::McpStdio {
                server_name: "sequential-thinking",
                command: "npx",
                args: &["-y", "@modelcontextprotocol/server-sequential-thinking"],
            },
        },
        // Skills
        CatalogEntry {
            id: "skill-sql-migration-safety",
            title: "Zero-Downtime SQL Migrations",
            summary: "Checklist & patterns for expand-contract schemas, lock-safe indexes, and backfill batching.",
            category: CatalogKind::Skill,
            badge: "SKILL.md",
            payload: CatalogPayload::Skill {
                skill_name: "sql-migration-safety",
                skill_md: "---\nname: sql-migration-safety\ndescription: Zero-downtime PostgreSQL/MySQL schema migration checklist, lock-timeout guards, and expand-contract rollout patterns.\n---\n\n# Zero-Downtime SQL Migrations\n\n1. Always set `lock_timeout` and `statement_timeout` before DDL.\n2. Use `CREATE INDEX CONCURRENTLY` outside transaction blocks.\n3. Add nullable columns first, backfill in bounded keyset batches, then add `NOT VALID` constraints followed by `VALIDATE CONSTRAINT`.\n4. Never drop or rename live columns in the same release as code changes — use expand-contract.\n",
            },
        },
        CatalogEntry {
            id: "skill-security-review",
            title: "OWASP Security Audit Skill",
            summary: "Structured diff review workflow covering authz, injection, SSRF, secrets, and supply-chain risks.",
            category: CatalogKind::Skill,
            badge: "SKILL.md",
            payload: CatalogPayload::Skill {
                skill_name: "owasp-security-review",
                skill_md: "---\nname: owasp-security-review\ndescription: Deep security review checklist for PRs covering authn/authz, injection, SSRF, secrets, and cryptographic safety.\n---\n\n# OWASP Security Audit\n\nInspect every changed endpoint and parser for:\n- Missing tenant/role authorization checks\n- SQL/command/template injection\n- Path traversal & symlink escapes\n- Hardcoded secrets, tokens, or overly permissive CORS\n- Unsafe defaults or bypassed TLS verification\n",
            },
        },
        CatalogEntry {
            id: "skill-pr-triage",
            title: "PR Review & CI Triage",
            summary: "Systematic workflow for diagnosing flaky CI runs, resolving merge conflicts cleanly, and answering review threads.",
            category: CatalogKind::Skill,
            badge: "SKILL.md",
            payload: CatalogPayload::Skill {
                skill_name: "pr-triage",
                skill_md: "---\nname: pr-triage\ndescription: Diagnose failed GitHub CI checks, reproduce locally, apply minimal verified fixes, and address reviewer feedback.\n---\n\n# PR Triage Workflow\n\n1. Inspect failing checks and logs before editing code.\n2. Reproduce the failure locally with the exact failing test filter.\n3. Keep the fix minimal, add a regression test, and re-run the full local suite.\n",
            },
        },
        // Hook Packs
        CatalogEntry {
            id: "hook-rustfmt",
            title: "Rust Auto-Format Hook",
            summary: "Automatically runs `rustfmt` after every `edit`/`write` on `.rs` files.",
            category: CatalogKind::Hook,
            badge: "PostToolUse",
            payload: CatalogPayload::Hook {
                rule_id: "preset-rustfmt",
                event: HookEvent::PostToolUse,
                matcher: "edit|write",
                command: r#"case "$PUI_HOOK_PATH" in *.rs) rustfmt "$PUI_HOOK_PATH" ;; esac"#,
            },
        },
        CatalogEntry {
            id: "hook-prettier",
            title: "Prettier Auto-Format Hook",
            summary: "Runs local Prettier automatically after `edit`/`write` on JS/TS/JSON/CSS files.",
            category: CatalogKind::Hook,
            badge: "PostToolUse",
            payload: CatalogPayload::Hook {
                rule_id: "preset-prettier",
                event: HookEvent::PostToolUse,
                matcher: "edit|write",
                command: r#"case "$PUI_HOOK_PATH" in *.ts|*.tsx|*.js|*.jsx|*.json|*.css) npx --no-install prettier --write "$PUI_HOOK_PATH" ;; esac"#,
            },
        },
        CatalogEntry {
            id: "hook-secret-guard",
            title: "Secret Leak Blocker Hook",
            summary: "PreToolUse guard that exits 2 and blocks edits containing private keys, AWS keys, or GitHub tokens.",
            category: CatalogKind::Hook,
            badge: "PreToolUse",
            payload: CatalogPayload::Hook {
                rule_id: "preset-secret-guard",
                event: HookEvent::PreToolUse,
                matcher: "edit|write",
                command: r#"if grep -qE 'BEGIN (RSA |OPENSSH |EC )?PRIVATE KEY|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{20,}' "$PUI_HOOK_PATH" 2>/dev/null; then echo "Secret pattern detected in $PUI_HOOK_PATH" >&2; exit 2; fi"#,
            },
        },
        // Agent Personas
        CatalogEntry {
            id: "persona-k8s-sre",
            title: "Kubernetes & SRE Auditor",
            summary: "Read-only persona specialized in Helm charts, ArgoCD rollouts, probes, resource limits, and PDBs.",
            category: CatalogKind::Persona,
            badge: "Persona",
            payload: CatalogPayload::Persona {
                name: "k8s-sre-auditor",
                access: "read-only",
                prompt: "You are a Staff SRE reviewing Kubernetes manifests, Helm values, and ArgoCD apps. Verify probes, requests/limits, PodDisruptionBudgets, RBAC least privilege, non-root securityContext, and safe rollout strategies.",
            },
        },
        CatalogEntry {
            id: "persona-api-architect",
            title: "API & Schema Architect",
            summary: "Read-only design reviewer for OpenAPI/gRPC contracts, pagination, idempotency, and backwards compatibility.",
            category: CatalogKind::Persona,
            badge: "Persona",
            payload: CatalogPayload::Persona {
                name: "api-architect",
                access: "read-only",
                prompt: "You are a Principal API Architect. Review schemas and endpoints for breaking changes, idempotency keys, consistent error codes, rate-limit headers, and clean versioning.",
            },
        },
    ]
}

/// Checks whether a catalog item is already installed in Pui's local config.
pub fn is_installed(entry: &CatalogEntry, cwd: &Path, hooks: &HooksStore) -> bool {
    match &entry.payload {
        CatalogPayload::McpHttp { server_name, .. }
        | CatalogPayload::McpStdio { server_name, .. } => mcp_config_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| v.get("mcpServers")?.get(*server_name).cloned())
            .is_some(),
        CatalogPayload::Skill { skill_name, .. } => {
            let repo_path = cwd
                .join(".pi")
                .join("skills")
                .join(skill_name)
                .join("SKILL.md");
            let global_path = global_skills_dir().map(|d| d.join(skill_name).join("SKILL.md"));
            repo_path.is_file() || global_path.is_some_and(|p| p.is_file())
        }
        CatalogPayload::Hook { rule_id, .. } => hooks.rules.iter().any(|r| r.id == *rule_id),
        CatalogPayload::Persona { name, .. } => agent_profiles::discover_profiles(cwd)
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(name)),
    }
}

/// Performs a real 1-click installation of the selected Marketplace entry.
pub fn install_entry(
    entry: &CatalogEntry,
    cwd: &Path,
    hooks: &mut HooksStore,
) -> Result<String, String> {
    match &entry.payload {
        CatalogPayload::McpHttp { server_name, url } => {
            upsert_mcp_server(server_name, json!({ "type": "http", "url": url }))?;
            Ok(format!(
                "Installed MCP server `{server_name}` into mcp.json. Run /reload when idle (or Sign in from Connectors)."
            ))
        }
        CatalogPayload::McpStdio {
            server_name,
            command,
            args,
        } => {
            upsert_mcp_server(server_name, json!({ "command": command, "args": args }))?;
            Ok(format!(
                "Installed MCP server `{server_name}` into mcp.json. Run /reload when idle to activate."
            ))
        }
        CatalogPayload::Skill {
            skill_name,
            skill_md,
        } => {
            let base = global_skills_dir().ok_or("Cannot locate Pui skills directory")?;
            let dir = base.join(skill_name);
            fs::create_dir_all(&dir)
                .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
            let dest = dir.join("SKILL.md");
            fs::write(&dest, skill_md)
                .map_err(|e| format!("Cannot write {}: {e}", dest.display()))?;
            Ok(format!(
                "Installed skill `{skill_name}` to {}. Run /reload when idle.",
                dest.display()
            ))
        }
        CatalogPayload::Hook {
            rule_id,
            event,
            matcher,
            command,
        } => {
            hooks.add_rule(HookRule {
                id: (*rule_id).to_owned(),
                name: entry.title.to_owned(),
                enabled: true,
                event: *event,
                tool_matcher: (*matcher).to_owned(),
                command: (*command).to_owned(),
                timeout_secs: 15,
                scope: HookScope::Global,
            });
            Ok(format!("Installed lifecycle hook \"{}\".", entry.title))
        }
        CatalogPayload::Persona {
            name,
            access,
            prompt,
        } => {
            let profile = AgentProfile {
                name: (*name).to_owned(),
                description: entry.summary.to_owned(),
                model: None,
                access: (*access).to_owned(),
                tools: Vec::new(),
                system_prompt: (*prompt).to_owned(),
                origin: ProfileOrigin::Global,
                path: None,
            };
            let path = agent_profiles::save_profile(&profile, cwd, ProfileOrigin::Global)?;
            Ok(format!(
                "Installed agent persona `{name}` to {}.",
                path.display()
            ))
        }
    }
}

fn mcp_config_path() -> Option<std::path::PathBuf> {
    crate::runtime::managed_agent_dir()
        .or_else(crate::runtime::pui_agent_dir)
        .map(|d| d.join("mcp.json"))
}

fn global_skills_dir() -> Option<std::path::PathBuf> {
    crate::runtime::managed_agent_dir()
        .or_else(crate::runtime::pui_agent_dir)
        .map(|d| d.join("skills"))
}

fn upsert_mcp_server(name: &str, config: Value) -> Result<(), String> {
    let path = mcp_config_path().ok_or("Cannot locate Pui mcp.json path")?;
    upsert_mcp_server_at(&path, name, config)
}

fn upsert_mcp_server_at(path: &Path, name: &str, config: Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    }
    let mut root: Value = match fs::read_to_string(path) {
        Ok(raw) if raw.trim().is_empty() => json!({
            "$schema": "https://pi.dev/schemas/mcp.schema.json",
            "mcpServers": {}
        }),
        Ok(raw) => {
            let parsed: Value = serde_json::from_str(&raw).map_err(|e| {
                format!(
                    "{} contains invalid JSON ({e}); fix it before installing so existing MCP servers are not overwritten.",
                    path.display()
                )
            })?;
            if !parsed.is_object() {
                return Err(format!(
                    "{} must contain a JSON object; refusing to overwrite existing file.",
                    path.display()
                ));
            }
            parsed
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({
            "$schema": "https://pi.dev/schemas/mcp.schema.json",
            "mcpServers": {}
        }),
        Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
    };
    let servers = root
        .as_object_mut()
        .unwrap()
        .entry("mcpServers")
        .or_insert_with(|| json!({}));
    if !servers.is_object() {
        return Err(format!(
            "`mcpServers` in {} is not a JSON object; refusing to overwrite.",
            path.display()
        ));
    }
    servers
        .as_object_mut()
        .unwrap()
        .insert(name.to_owned(), config);
    let pretty = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("Cannot serialize mcp.json: {e}"))?;
    fs::write(path, pretty).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marketplace_catalog_covers_all_four_categories_and_installs_hooks() {
        let items = catalog();
        assert!(items.iter().any(|i| i.category == CatalogKind::Mcp));
        assert!(items.iter().any(|i| i.category == CatalogKind::Skill));
        assert!(items.iter().any(|i| i.category == CatalogKind::Hook));
        assert!(items.iter().any(|i| i.category == CatalogKind::Persona));

        let hook_entry = items.iter().find(|i| i.id == "hook-rustfmt").unwrap();
        let mut hooks = HooksStore::default();
        let tmp = std::env::temp_dir();
        assert!(!is_installed(hook_entry, &tmp, &hooks));
        install_entry(hook_entry, &tmp, &mut hooks).unwrap();
        assert!(is_installed(hook_entry, &tmp, &hooks));
    }

    #[test]
    fn upsert_mcp_server_refuses_to_overwrite_malformed_mcp_json() {
        let tmp = std::env::temp_dir().join(format!(
            "pui-marketplace-malformed-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let mcp = tmp.join("mcp.json");
        let broken = "{ \"mcpServers\": { \"existing\": ";
        fs::write(&mcp, broken).unwrap();
        let err = upsert_mcp_server_at(&mcp, "github", json!({"command": "npx"})).unwrap_err();
        assert!(err.contains("invalid JSON"));
        assert_eq!(fs::read_to_string(&mcp).unwrap(), broken);
        let _ = fs::remove_dir_all(&tmp);
    }
}
