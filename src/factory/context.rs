//! Pillar 2: Shared Engineering Context Layer — persistent architecture, policies,
//! decision records (ADRs), service ownership, and reusable capability recipes
//! that compound across every factory run.
use super::intent::Capability;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionRecord {
    pub id: String,
    pub title: String,
    pub rationale: String,
    pub recorded_at: u64,
    #[serde(default)]
    pub source_run_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceEntry {
    pub name: String,
    pub owner: String,
    pub path_prefix: String,
    #[serde(default)]
    pub runbook: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityRecipe {
    /// Additional instructions appended when this capability runs.
    #[serde(default)]
    pub instructions: String,
    /// Optional model override (`provider/id` or model id) for this capability.
    #[serde(default)]
    pub model_override: Option<String>,
    /// Optional timeout override in seconds.
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// Shared Engineering Context Pack scoped to a repository (or global default).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ContextPack {
    pub repo_key: String,
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub policies: String,
    #[serde(default)]
    pub decisions: Vec<DecisionRecord>,
    #[serde(default)]
    pub services: Vec<ServiceEntry>,
    #[serde(default)]
    pub default_checks: Vec<String>,
    #[serde(default)]
    pub capability_recipes: BTreeMap<Capability, CapabilityRecipe>,
    #[serde(default)]
    pub last_scanned_at: Option<u64>,
    #[serde(default)]
    pub synced_to_repo_at: Option<u64>,
}

impl ContextPack {
    pub fn for_repo(repo: &Path) -> Self {
        Self {
            repo_key: repo.display().to_string(),
            policies: default_policies_template(),
            architecture: starter_architecture(),
            capability_recipes: Capability::ALL
                .into_iter()
                .map(|cap| {
                    (
                        cap,
                        CapabilityRecipe {
                            instructions: starter_stage(cap).into(),
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            ..Default::default()
        }
    }

    pub fn add_decision(
        &mut self,
        title: impl Into<String>,
        rationale: impl Into<String>,
        run_id: Option<String>,
        now: u64,
    ) {
        let next = self.decisions.len() + 1;
        self.decisions.push(DecisionRecord {
            id: format!("ADR-{next:03}"),
            title: title.into(),
            rationale: rationale.into(),
            recorded_at: now,
            source_run_id: run_id,
        });
        if self.decisions.len() > 200 {
            let drain = self.decisions.len() - 200;
            self.decisions.drain(0..drain);
        }
    }

    /// Compiles a bounded, high-signal engineering context bundle injected into
    /// every factory capability prompt so knowledge compounds across runs.
    pub fn compile_prompt_bundle(&self, capability: Capability, max_chars: usize) -> String {
        let mut out = String::new();
        // Reserve space for the requested stage before potentially long repository notes.
        if let Some(recipe) = self.capability_recipes.get(&capability)
            && !recipe.instructions.trim().is_empty()
        {
            out.push_str(&format!("## {} Capability Recipe\n", capability.label()));
            out.push_str(recipe.instructions.trim());
            out.push_str("\n\n");
        }
        if !self.architecture.trim().is_empty() {
            out.push_str("## Shared Architecture Context\n");
            out.push_str(self.architecture.trim());
            out.push_str("\n\n");
        }
        if !self.policies.trim().is_empty() {
            out.push_str("## Engineering Policies & Standards\n");
            out.push_str(self.policies.trim());
            out.push_str("\n\n");
        }
        if !self.services.is_empty() {
            out.push_str("## Service Ownership\n");
            for svc in self.services.iter().take(12) {
                out.push_str(&format!(
                    "- **{}** (`{}`) — Owner: {}",
                    svc.name, svc.path_prefix, svc.owner
                ));
                if !svc.runbook.trim().is_empty() {
                    out.push_str(&format!(" · Runbook: {}", svc.runbook.trim()));
                }
                out.push('\n');
            }
            out.push('\n');
        }
        if !self.decisions.is_empty() {
            out.push_str("## Recent Architecture Decisions (ADRs)\n");
            for adr in self.decisions.iter().rev().take(8) {
                out.push_str(&format!(
                    "- **{} {}**: {}\n",
                    adr.id, adr.title, adr.rationale
                ));
            }
            out.push('\n');
        }
        truncate_utf8(&out, max_chars)
    }

    /// Opt-in save to `<repo>/.pui/factory/` so teams can version-control context via Git.
    pub fn save_to_repo(&mut self, repo: &Path, now: u64) -> Result<PathBuf, String> {
        let dir = repo.join(".pui").join("factory");
        fs::create_dir_all(&dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
        fs::write(dir.join("architecture.md"), &self.architecture)
            .map_err(|e| format!("Failed to write architecture.md: {e}"))?;
        fs::write(dir.join("policies.md"), &self.policies)
            .map_err(|e| format!("Failed to write policies.md: {e}"))?;
        let meta = RepoContextMeta {
            decisions: self.decisions.clone(),
            services: self.services.clone(),
            default_checks: self.default_checks.clone(),
            capability_recipes: self.capability_recipes.clone(),
        };
        let json = serde_json::to_string_pretty(&meta)
            .map_err(|e| format!("Failed to serialize context.json: {e}"))?;
        fs::write(dir.join("context.json"), json)
            .map_err(|e| format!("Failed to write context.json: {e}"))?;
        self.synced_to_repo_at = Some(now);
        Ok(dir)
    }

    /// Opt-in load from `<repo>/.pui/factory/`.
    pub fn load_from_repo(&mut self, repo: &Path) -> Result<bool, String> {
        let dir = repo.join(".pui").join("factory");
        if !dir.is_dir() {
            return Ok(false);
        }
        // Validate all supplied files before replacing any locally edited fields.
        let read_optional = |name: &str| -> Result<Option<String>, String> {
            let path = dir.join(name);
            match fs::read_to_string(&path) {
                Ok(raw) => Ok(Some(raw)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(err) => Err(format!("Cannot read {}: {err}", path.display())),
            }
        };
        let architecture = read_optional("architecture.md")?;
        let policies = read_optional("policies.md")?;
        let meta = read_optional("context.json")?
            .map(|raw| serde_json::from_str::<RepoContextMeta>(&raw))
            .transpose()
            .map_err(|e| format!("Invalid {}: {e}", dir.join("context.json").display()))?;
        if let Some(arch) = architecture {
            self.architecture = arch;
        }
        if let Some(policies) = policies {
            self.policies = policies;
        }
        if let Some(meta) = meta {
            self.decisions = meta.decisions;
            self.services = meta.services;
            self.default_checks = meta.default_checks;
            self.capability_recipes = meta.capability_recipes;
        }
        Ok(true)
    }
}

#[derive(Serialize, Deserialize)]
struct RepoContextMeta {
    #[serde(default)]
    decisions: Vec<DecisionRecord>,
    #[serde(default)]
    services: Vec<ServiceEntry>,
    #[serde(default)]
    default_checks: Vec<String>,
    #[serde(default)]
    capability_recipes: BTreeMap<Capability, CapabilityRecipe>,
}

/// Full Markdown is kept in the task; worker input is bounded independently.
pub const BRIEF_PROMPT_LIMIT: usize = 8000;

pub fn default_worker_brief() -> String {
    "### Work from the brief\nRead the objective, acceptance criteria and supplied design documents before planning. Ask for clarification if they disagree.\n\n### Keep changes reviewable\n- Follow existing module boundaries and coding conventions.\n- Verify each acceptance criterion with a focused check.\n- Report files changed, check results and outstanding risks.".into()
}

pub fn starter_architecture() -> String {
    "### Repository topology\nDescribe the modules, their boundaries and public interfaces. Record where task state belongs and which components present it.".into()
}

pub fn starter_stage(cap: Capability) -> &'static str {
    match cap {
        Capability::Understand => {
            "Read the brief and supplied design documents. Identify assumptions, missing inputs and acceptance criteria."
        }
        Capability::Plan => {
            "Break the objective into verifiable steps. Name the files and checks for each step."
        }
        Capability::Design => {
            "Follow the supplied HLD and LLD. Record trade-offs and ask before changing a public interface."
        }
        Capability::Build => {
            "Keep domain logic separate from presentation. Follow existing conventions and add tests for changed behavior."
        }
        Capability::Evaluate => {
            "Evaluate the frozen candidate against each acceptance criterion. Report exact results and unmet requirements."
        }
        Capability::Secure => {
            "Review the changed code for exposed credentials, access-control mistakes and protected-path changes. Report specific findings."
        }
        Capability::Release => {
            "Release only the verified candidate. Keep approval tied to that candidate and request separate consent for a push."
        }
        Capability::Operate => {
            "Observe post-release checks and document regressions. Never repeat a host action with an unknown outcome."
        }
    }
}

pub fn default_policies_template() -> String {
    "- Keep diffs minimal, scoped strictly to the executable intent, and preserve unrelated changes.\n\
     - Never commit secrets, API keys, credentials, or bypass tests/linters.\n\
     - Update or add automated tests covering every acceptance criterion.\n\
     - Document architectural trade-offs concisely so they can be captured in the Decision Log."
        .into()
}

/// Fast, bounded, read-only repository scanner that builds an initial Architecture
/// summary and detects executable build/test/lint checks.
pub fn scan_repository(repo: &Path) -> (String, Vec<String>) {
    if !repo.is_dir() {
        return (String::new(), Vec::new());
    }
    let mut summary = String::new();
    let repo_name = repo
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repository");
    summary.push_str(&format!("## Repository: `{repo_name}`\n\n"));
    summary.push_str(&format!("- **Path**: `{}`\n", repo.display()));

    let mut top_dirs = Vec::new();
    let mut top_files = Vec::new();
    if let Ok(entries) = fs::read_dir(repo) {
        for entry in entries.flatten().take(80) {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && name != ".github" {
                continue;
            }
            if matches!(
                name.as_str(),
                "target" | "node_modules" | "dist" | "build" | ".git" | "__pycache__"
            ) {
                continue;
            }
            if entry.path().is_dir() {
                top_dirs.push(name);
            } else {
                top_files.push(name);
            }
        }
    }
    top_dirs.sort();
    top_files.sort();
    if !top_dirs.is_empty() {
        summary.push_str(&format!(
            "- **Top-level folders**: `{}`\n",
            top_dirs.join("`, `")
        ));
    }

    let mut checks = Vec::new();
    let mut stack = Vec::new();
    if repo.join("Cargo.toml").is_file() {
        stack.push("Rust (Cargo)");
        checks.push("cargo test --offline".into());
        checks.push("cargo clippy --all-targets -- -D warnings".into());
    }
    if repo.join("package.json").is_file() {
        stack.push("Node/TypeScript");
        if let Ok(raw) = fs::read_to_string(repo.join("package.json"))
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(scripts) = val.get("scripts").and_then(|s| s.as_object())
        {
            if scripts.contains_key("test") {
                checks.push("npm test".into());
            }
            if scripts.contains_key("typecheck") {
                checks.push("npm run typecheck".into());
            } else if scripts.contains_key("build") {
                checks.push("npm run build".into());
            }
            if scripts.contains_key("lint") {
                checks.push("npm run lint".into());
            }
        }
    }
    if repo.join("pyproject.toml").is_file() || repo.join("pytest.ini").is_file() {
        stack.push("Python");
        checks.push("pytest".into());
    }
    if repo.join("go.mod").is_file() {
        stack.push("Go");
        checks.push("go test ./...".into());
    }
    if repo.join("k8s").is_dir() || repo.join("helm").is_dir() {
        stack.push("Kubernetes/Helm");
    }
    if !stack.is_empty() {
        summary.push_str(&format!("- **Detected stack**: {}\n", stack.join(", ")));
    }

    for doc_name in ["AGENTS.md", "CLAUDE.md", "README.md"] {
        let p = repo.join(doc_name);
        if p.is_file()
            && let Ok(raw) = fs::read_to_string(&p)
        {
            // Keep complete lines cleanly so rendered Markdown never cuts mid-word.
            let mut clean_lines = Vec::new();
            let mut chars = 0usize;
            for line in raw.trim().lines() {
                if chars + line.len() > 850 && !clean_lines.is_empty() {
                    break;
                }
                clean_lines.push(line);
                chars += line.len() + 1;
            }
            let excerpt = clean_lines.join("\n");
            if !excerpt.is_empty() {
                summary.push_str(&format!(
                    "\n### Guidelines from `{doc_name}`\n\n{excerpt}\n"
                ));
                break;
            }
        }
    }

    (truncate_utf8(&summary, 3200), checks)
}

pub(crate) fn truncate_utf8(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_owned();
    }
    let mut out: String = input.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
