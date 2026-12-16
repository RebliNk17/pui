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

    pub fn short(self) -> &'static str {
        match self {
            Self::Understand => "UND",
            Self::Plan => "PLN",
            Self::Design => "DSN",
            Self::Build => "BLD",
            Self::Evaluate => "EVL",
            Self::Secure => "SEC",
            Self::Release => "REL",
            Self::Operate => "OPS",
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

    pub fn is_mutating(self) -> bool {
        matches!(self, Self::Build | Self::Release)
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
    #[serde(default)]
    pub constraints: String,
    #[serde(default)]
    pub non_goals: String,
    #[serde(default)]
    pub acceptance_criteria: Vec<AcceptanceCriterion>,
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
            constraints: String::new(),
            non_goals: String::new(),
            acceptance_criteria: Vec::new(),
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
        }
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
