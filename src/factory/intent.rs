//! Pillar 1: Executable Intent — machine-readable specifications, acceptance criteria,
//! autonomy policies, and reusable SDLC blueprints.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The 8 reusable SDLC capabilities from Gartner's AI Software Factory model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Understand,
    Plan,
    Design,
    Build,
    Evaluate,
    Secure,
    Release,
    Operate,
}

impl Capability {
    pub const ALL: [Self; 8] = [
        Self::Understand,
        Self::Plan,
        Self::Design,
        Self::Build,
        Self::Evaluate,
        Self::Secure,
        Self::Release,
        Self::Operate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Understand => "Understand",
            Self::Plan => "Plan",
            Self::Design => "Design",
            Self::Build => "Build",
            Self::Evaluate => "Evaluate",
            Self::Secure => "Secure",
            Self::Release => "Release",
            Self::Operate => "Operate",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Understand => {
                "Inspect repo, shared context, dependencies, and clarify executable intent."
            }
            Self::Plan => {
                "Decompose work into concrete steps, blast-radius estimates, and frozen checks."
            }
            Self::Design => {
                "Produce architecture, interface contracts, and ADR updates before coding."
            }
            Self::Build => "Implement code and tests inside an isolated Git worktree.",
            Self::Evaluate => {
                "Run frozen checks plus independent holdout/acceptance verification against the diff."
            }
            Self::Secure => {
                "Audit diff for secrets, policy violations, protected paths, and security risks."
            }
            Self::Release => {
                "Commit verified branch, open/update PR, bind Auto-fix, or apply back safely."
            }
            Self::Operate => {
                "Monitor post-release CI/smoke signals and trigger remediation on regressions."
            }
        }
    }

    /// Default worker access mode for governed execution.
    pub fn default_access(self) -> &'static str {
        match self {
            Self::Build | Self::Release => "worktree",
            Self::Understand
            | Self::Plan
            | Self::Design
            | Self::Evaluate
            | Self::Secure
            | Self::Operate => "read-only",
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    Low,
    #[default]
    Medium,
    High,
    Critical,
}

impl RiskTier {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Critical];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Critical => "Critical",
        }
    }
}

/// Autonomy Continuum from Gartner's Software Factory model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    /// Pause for human review after Plan and again before Release.
    StageGated,
    /// Flow autonomously through Understand -> Secure; pause at Release with Evidence Pack.
    #[default]
    GateOnRelease,
    /// Low-risk flows end-to-end without pausing; Medium+ pauses at Release; High/Critical pauses at Plan + Release.
    RiskTiered,
    /// Full autonomous flow unless governance/security/budget guardrails force escalation.
    Autonomous,
}

impl AutonomyMode {
    pub const ALL: [Self; 4] = [
        Self::GateOnRelease,
        Self::StageGated,
        Self::RiskTiered,
        Self::Autonomous,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::StageGated => "Stage-gated",
            Self::GateOnRelease => "Gate on Release",
            Self::RiskTiered => "Risk-tiered",
            Self::Autonomous => "Autonomous",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::StageGated => "Human sign-off after Plan and before Release on every run.",
            Self::GateOnRelease => {
                "Autonomous Understand → Secure; human sign-off at Release with full Evidence Pack."
            }
            Self::RiskTiered => {
                "Low-risk ships autonomously; Medium gates Release; High/Critical gates Plan & Release."
            }
            Self::Autonomous => {
                "End-to-end zero-touch unless security, blast-radius, or budget guards escalate."
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerSource {
    #[default]
    Manual,
    Ticket(String),
    FailedCi(String),
    Vulnerability(String),
    Scheduled(String),
    Maintenance,
}

impl TriggerSource {
    pub fn label(&self) -> String {
        match self {
            Self::Manual => "Manual".into(),
            Self::Ticket(url) if !url.is_empty() => format!("Ticket · {url}"),
            Self::Ticket(_) => "Ticket".into(),
            Self::FailedCi(ctx) if !ctx.is_empty() => format!("Failed CI · {ctx}"),
            Self::FailedCi(_) => "Failed CI".into(),
            Self::Vulnerability(id) if !id.is_empty() => format!("CVE · {id}"),
            Self::Vulnerability(_) => "Vulnerability".into(),
            Self::Scheduled(name) if !name.is_empty() => format!("Scheduled · {name}"),
            Self::Scheduled(_) => "Scheduled".into(),
            Self::Maintenance => "Maintenance".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptanceCriterion {
    pub id: String,
    pub description: String,
    /// Optional exact shell command executed deterministically by the host during Evaluate.
    #[serde(default)]
    pub command: Option<String>,
    /// Holdout criteria are hidden from the Build agent and checked only during Evaluate.
    #[serde(default)]
    pub holdout: bool,
    #[serde(default)]
    pub verified: Option<bool>,
    #[serde(default)]
    pub evidence: Option<String>,
}

impl AcceptanceCriterion {
    pub fn new(
        id: impl Into<String>,
        description: impl Into<String>,
        command: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            description: description.into(),
            command: command.filter(|c| !c.trim().is_empty()),
            holdout: false,
            verified: None,
            evidence: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentStatus {
    #[default]
    Draft,
    Queued,
    Running,
    NeedsHuman,
    Shipped,
    Failed,
    Cancelled,
}

impl IntentStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::NeedsHuman => "Needs human",
            Self::Shipped => "Shipped",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

/// Reusable SDLC workflow blueprint combining capabilities from the 8-capability network.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blueprint {
    pub id: String,
    pub name: String,
    pub description: String,
    pub capabilities: Vec<Capability>,
    pub default_risk: RiskTier,
    pub default_autonomy: AutonomyMode,
    #[serde(default)]
    pub default_checks: Vec<String>,
    #[serde(default)]
    pub builtin: bool,
}

pub fn builtin_blueprints() -> Vec<Blueprint> {
    vec![
        Blueprint {
            id: "feature-delivery".into(),
            name: "Feature Delivery".into(),
            description: "End-to-end delivery from requirement through design, isolated build, assurance, security audit, and PR release.".into(),
            capabilities: vec![
                Capability::Understand,
                Capability::Plan,
                Capability::Design,
                Capability::Build,
                Capability::Evaluate,
                Capability::Secure,
                Capability::Release,
            ],
            default_risk: RiskTier::Medium,
            default_autonomy: AutonomyMode::GateOnRelease,
            default_checks: vec![],
            builtin: true,
        },
        Blueprint {
            id: "bug-incident".into(),
            name: "Bug & Incident Remediation".into(),
            description: "Fast root-cause investigation, regression test + fix, verification, security audit, release, and post-release smoke check.".into(),
            capabilities: vec![
                Capability::Understand,
                Capability::Build,
                Capability::Evaluate,
                Capability::Secure,
                Capability::Release,
                Capability::Operate,
            ],
            default_risk: RiskTier::Medium,
            default_autonomy: AutonomyMode::GateOnRelease,
            default_checks: vec![],
            builtin: true,
        },
        Blueprint {
            id: "security-remediation".into(),
            name: "Security & CVE Remediation".into(),
            description: "Pre-audit threat scope, patch vulnerability, verify tests & non-regression, re-audit security, and release.".into(),
            capabilities: vec![
                Capability::Understand,
                Capability::Secure,
                Capability::Build,
                Capability::Evaluate,
                Capability::Secure,
                Capability::Release,
            ],
            default_risk: RiskTier::High,
            default_autonomy: AutonomyMode::GateOnRelease,
            default_checks: vec![],
            builtin: true,
        },
        Blueprint {
            id: "app-modernization".into(),
            name: "Application Modernization".into(),
            description: "Legacy analysis, migration design + ADR, incremental transformation, full assurance & security validation, and release.".into(),
            capabilities: vec![
                Capability::Understand,
                Capability::Plan,
                Capability::Design,
                Capability::Build,
                Capability::Evaluate,
                Capability::Secure,
                Capability::Release,
            ],
            default_risk: RiskTier::High,
            default_autonomy: AutonomyMode::StageGated,
            default_checks: vec![],
            builtin: true,
        },
        Blueprint {
            id: "maintenance-deps".into(),
            name: "Maintenance & Dependencies".into(),
            description: "Low-friction dependency bumps, lint/deprecation cleanup, and doc synchronization with automated verification.".into(),
            capabilities: vec![
                Capability::Understand,
                Capability::Build,
                Capability::Evaluate,
                Capability::Secure,
                Capability::Release,
            ],
            default_risk: RiskTier::Low,
            default_autonomy: AutonomyMode::GateOnRelease,
            default_checks: vec![],
            builtin: true,
        },
    ]
}

/// Machine-readable Executable Intent entering the Software Factory.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Intent {
    pub id: String,
    pub title: String,
    pub objective: String,
    /// None means no snapshot was recorded; Some("") is a deliberately empty brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factory_default_brief: Option<String>,
    #[serde(default)]
    pub constraints: String,
    #[serde(default)]
    pub non_goals: String,
    #[serde(default)]
    pub acceptance_criteria: Vec<AcceptanceCriterion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<super::attachments::Attachment>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub design_rules: String,
    pub repo: PathBuf,
    #[serde(default)]
    pub environment_id: Option<String>,
    pub blueprint_id: String,
    #[serde(default)]
    pub risk_tier: RiskTier,
    #[serde(default)]
    pub autonomy: AutonomyMode,
    #[serde(default)]
    pub trigger: TriggerSource,
    /// Priority 1 (highest) .. 4 (lowest).
    #[serde(default = "default_priority")]
    pub priority: u8,
    #[serde(default = "default_budget")]
    pub budget_usd: f64,
    #[serde(default = "default_max_repairs")]
    pub max_repairs: u8,
    /// Whether to open a GitHub PR on Release (vs keeping verified branch/worktree).
    #[serde(default = "default_true")]
    pub open_pr_on_release: bool,
    /// Whether to bind PR Auto-fix after opening the PR.
    #[serde(default)]
    pub enable_pr_autofix: bool,
    /// Optional post-release smoke/health check command run during Operate.
    #[serde(default)]
    pub operate_command: Option<String>,
    #[serde(default)]
    pub status: IntentStatus,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub active_run_id: Option<String>,
    /// Inert source link for a reviewed Factory follow-up (never a launch dependency).
    #[serde(default)]
    pub follow_up_of: Option<String>,
    /// Chat intake provenance without retaining the session path or copying its transcript.
    #[serde(default)]
    pub from_session: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prerequisites: Vec<super::handoffs::TaskLink>,
    /// A desired start mode, never permission to launch on its own.
    #[serde(default)]
    pub auto_handoff: bool,
}

fn default_priority() -> u8 {
    2
}

fn default_budget() -> f64 {
    8.0
}

fn default_max_repairs() -> u8 {
    2
}

fn default_true() -> bool {
    true
}

impl Intent {
    pub fn new(
        title: impl Into<String>,
        objective: impl Into<String>,
        repo: PathBuf,
        blueprint_id: impl Into<String>,
        now: u64,
    ) -> Self {
        Self {
            id: format!("intent-{}", &uuid::Uuid::new_v4().to_string()[..8]),
            title: title.into(),
            objective: objective.into(),
            factory_default_brief: None,
            constraints: String::new(),
            non_goals: String::new(),
            acceptance_criteria: Vec::new(),
            attachments: Vec::new(),
            design_rules: String::new(),
            repo,
            environment_id: None,
            blueprint_id: blueprint_id.into(),
            risk_tier: RiskTier::Medium,
            autonomy: AutonomyMode::GateOnRelease,
            trigger: TriggerSource::Manual,
            priority: 2,
            budget_usd: 8.0,
            max_repairs: 2,
            open_pr_on_release: true,
            enable_pr_autofix: false,
            operate_command: None,
            status: IntentStatus::Draft,
            created_at: now,
            updated_at: now,
            active_run_id: None,
            follow_up_of: None,
            from_session: false,
            prerequisites: Vec::new(),
            auto_handoff: false,
        }
    }

    pub fn waiting_on_tasks(&self) -> bool {
        self.prerequisites.iter().any(|link| !link.met)
    }

    pub fn executable_checks(&self) -> Vec<(String, String)> {
        self.acceptance_criteria
            .iter()
            .filter_map(|c| {
                c.command
                    .as_deref()
                    .map(str::trim)
                    .filter(|cmd| !cmd.is_empty())
                    .map(|cmd| (c.id.clone(), cmd.to_owned()))
            })
            .collect()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty() {
            return Err("Intent title cannot be empty.".into());
        }
        if self.objective.trim().is_empty() {
            return Err("Intent objective cannot be empty.".into());
        }
        if self.repo.as_os_str().is_empty() {
            return Err("Target repository path is required.".into());
        }
        if !(0.1..=500.0).contains(&self.budget_usd) {
            return Err("Budget cap must be between $0.10 and $500.00.".into());
        }
        Ok(())
    }
}

/// Structured output produced by the 1-click "Structure with AI" Intent Refiner.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredIntent {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub objective: String,
    #[serde(default)]
    pub constraints: String,
    #[serde(default)]
    pub non_goals: String,
    #[serde(default)]
    pub blueprint_id: Option<String>,
    #[serde(default)]
    pub risk_tier: Option<RiskTier>,
    #[serde(default)]
    pub trigger_ticket: Option<String>,
    #[serde(default)]
    pub acceptance_criteria: Vec<String>,
    #[serde(default)]
    pub frozen_checks: Vec<String>,
    #[serde(default)]
    pub holdout_scenarios: Vec<String>,
}

/// Builds a read-only Pi prompt that inspects the repo (and any referenced Jira/GitHub
/// ticket via available tools/MCP) to synthesize a complete Executable Intent JSON object.
pub fn build_intent_refiner_prompt(
    raw_input: &str,
    context_bundle: &str,
    default_checks: &[String],
    blueprints: &[Blueprint],
) -> String {
    let bp_list: Vec<String> = blueprints
        .iter()
        .map(|b| format!("- `{}`: {}", b.id, b.description))
        .collect();
    let checks_hint = if default_checks.is_empty() {
        "(none configured yet — inspect the repo to pick exact local build/test/lint commands)"
            .to_owned()
    } else {
        default_checks.join(", ")
    };

    format!(
        "# Pui Software Factory — Executable Intent Refiner (Read-Only)\n\n\
         Turn the user's rough request or Jira/GitHub ticket below into a crisp, complete, machine-readable Executable Intent.\n\
         If the input references a Jira key (e.g. `ALTM-12345`), GitHub issue/PR URL, or local file path, inspect it using your available read-only tools (MCP, `gh`, `read`, `rg`) before finalizing the spec.\n\n\
         ## Raw User Input / Ticket\n{}\n\n\
         ## Shared Engineering Context\n{}\n\n\
         ## Known Default Repo Checks\n{}\n\n\
         ## Available Blueprints\n{}\n\n\
         ## Output Format (STRICT)\n\
         Respond with a single fenced ```json code block matching this exact schema (no trailing commentary after the closing fence):\n\
         ```json\n\
         {{\n\
           \"title\": \"Short imperative title (<= 80 chars)\",\n\
           \"objective\": \"Clear, unambiguous technical specification with exact files/behaviors\",\n\
           \"constraints\": \"Hard constraints, invariants, compatibility requirements\",\n\
           \"non_goals\": \"Explicit scope exclusions so the Build agent stays focused\",\n\
           \"blueprint_id\": \"feature-delivery | bug-incident | security-remediation | app-modernization | maintenance-deps\",\n\
           \"risk_tier\": \"low | medium | high | critical\",\n\
           \"trigger_ticket\": \"Optional Jira key or GitHub issue URL if referenced, else null\",\n\
           \"acceptance_criteria\": [\"Concrete verifiable requirement 1\", \"Concrete verifiable requirement 2\"],\n\
           \"frozen_checks\": [\"exact local test/lint/build command 1\"],\n\
           \"holdout_scenarios\": [\"Adversarial/edge-case verification hidden from Build agent\"]\n\
         }}\n\
         ```\n",
        raw_input.trim(),
        if context_bundle.trim().is_empty() {
            "(no shared context recorded yet)"
        } else {
            context_bundle.trim()
        },
        checks_hint,
        bp_list.join("\n"),
    )
}

/// Extracts and deserializes a `StructuredIntent` from raw LLM output, tolerating
/// fenced ```json blocks or surrounding prose.
pub fn parse_structured_intent(raw: &str) -> Result<StructuredIntent, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("AI refiner returned an empty response.".into());
    }
    if let Ok(parsed) = serde_json::from_str::<StructuredIntent>(trimmed)
        && (!parsed.title.trim().is_empty() || !parsed.objective.trim().is_empty())
    {
        return Ok(parsed);
    }

    // Check fenced ```json ... ``` or ``` ... ``` blocks from last to first.
    let mut search = trimmed;
    let mut fenced_candidates = Vec::new();
    while let Some(start) = search.find("```") {
        let after = &search[start + 3..];
        let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
        let body = &after[body_start..];
        if let Some(end) = body.find("```") {
            fenced_candidates.push(body[..end].trim());
            search = &body[end + 3..];
        } else {
            break;
        }
    }
    for cand in fenced_candidates.into_iter().rev() {
        if let Ok(parsed) = serde_json::from_str::<StructuredIntent>(cand)
            && (!parsed.title.trim().is_empty() || !parsed.objective.trim().is_empty())
        {
            return Ok(parsed);
        }
    }

    // Fallback: locate the outermost `{ ... }` slice.
    if let (Some(open), Some(close)) = (trimmed.find('{'), trimmed.rfind('}'))
        && close > open
        && let Ok(parsed) = serde_json::from_str::<StructuredIntent>(&trimmed[open..=close])
        && (!parsed.title.trim().is_empty() || !parsed.objective.trim().is_empty())
    {
        return Ok(parsed);
    }

    Err("Could not parse structured JSON intent from AI response.".into())
}
