//! Pillar 4: Governed Execution — autonomy continuum enforcement, blast-radius
//! & protected-path guards, per-capability permissions, and cost controls.
use super::{
    assurance::{AssuranceScorecard, DiffSummary},
    intent::{AutonomyMode, Capability, Intent, RiskTier},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionScope {
    ReadOnly,
    WorktreeWrite,
    ReleaseGated,
}

impl PermissionScope {
    pub fn required(capability: Capability) -> Self {
        match capability {
            Capability::Build => Self::WorktreeWrite,
            Capability::Release => Self::ReleaseGated,
            _ => Self::ReadOnly,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::WorktreeWrite => "Isolated worktree",
            Self::ReleaseGated => "Release gated",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GovernancePolicy {
    /// Opt-in replay of a verified read-only review; never permission to replay a host job.
    #[serde(default)]
    pub auto_restart_readonly_worker: bool,
    #[serde(default)]
    pub recover_on_relaunch: bool,
    #[serde(default = "default_recovery_limit")]
    pub recovery_retry_limit: u8,
    #[serde(default = "default_lanes")]
    pub max_concurrent_lanes: usize,
    #[serde(default)]
    pub default_autonomy: AutonomyMode,
    #[serde(default = "default_run_budget")]
    pub default_run_budget_usd: f64,
    #[serde(default = "default_daily_budget")]
    pub daily_budget_usd: f64,
    #[serde(default = "default_max_files")]
    pub max_files_changed: usize,
    #[serde(default = "default_max_lines")]
    pub max_diff_lines: usize,
    #[serde(default = "default_protected_globs")]
    pub protected_path_globs: Vec<String>,
    #[serde(default = "default_true")]
    pub escalate_on_protected_paths: bool,
    #[serde(default = "default_true")]
    pub escalate_on_high_security_finding: bool,
    #[serde(default = "default_true")]
    pub require_human_on_critical_risk: bool,
    #[serde(default = "default_capability_permissions")]
    pub capability_permissions: BTreeMap<Capability, PermissionScope>,
}

fn default_recovery_limit() -> u8 {
    2
}

fn default_lanes() -> usize {
    2
}
fn default_run_budget() -> f64 {
    8.0
}
fn default_daily_budget() -> f64 {
    50.0
}
fn default_max_files() -> usize {
    40
}
fn default_max_lines() -> usize {
    2500
}
fn default_true() -> bool {
    true
}

pub fn default_protected_globs() -> Vec<String> {
    vec![
        ".github/workflows/**".into(),
        "terraform/**".into(),
        "k8s/**".into(),
        "helm/**".into(),
        "**/prod/**".into(),
        "**/production/**".into(),
        ".env*".into(),
        "**/secrets*".into(),
    ]
}

pub fn default_capability_permissions() -> BTreeMap<Capability, PermissionScope> {
    let mut map = BTreeMap::new();
    for cap in Capability::ALL {
        map.insert(cap, PermissionScope::required(cap));
    }
    map
}

impl Default for GovernancePolicy {
    fn default() -> Self {
        Self {
            auto_restart_readonly_worker: false,
            recover_on_relaunch: false,
            recovery_retry_limit: default_recovery_limit(),
            max_concurrent_lanes: default_lanes(),
            default_autonomy: AutonomyMode::GateOnRelease,
            default_run_budget_usd: default_run_budget(),
            daily_budget_usd: default_daily_budget(),
            max_files_changed: default_max_files(),
            max_diff_lines: default_max_lines(),
            protected_path_globs: default_protected_globs(),
            escalate_on_protected_paths: true,
            escalate_on_high_security_finding: true,
            require_human_on_critical_risk: true,
            capability_permissions: default_capability_permissions(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateDecision {
    AutoProceed,
    RequireHuman { reason: String },
    Block { reason: String },
}

impl GovernancePolicy {
    pub fn allows_stage(&self, capability: Capability) -> bool {
        self.capability_permissions.get(&capability) == Some(&PermissionScope::required(capability))
    }

    pub fn matched_protected_paths(&self, changed_files: &[String]) -> Vec<String> {
        changed_files
            .iter()
            .filter(|path| {
                self.protected_path_globs
                    .iter()
                    .any(|glob| glob_matches(glob, path))
            })
            .cloned()
            .collect()
    }

    /// Evaluates whether the factory can automatically enter `next_capability` or must
    /// pause for deliberate human judgment (or hard-block on budget/policy violation).
    pub fn evaluate_gate(
        &self,
        intent: &Intent,
        next_capability: Capability,
        scorecard: &AssuranceScorecard,
        diff: &DiffSummary,
        run_spend_usd: f64,
        daily_spend_usd: f64,
    ) -> GateDecision {
        // 1. Hard budget guardrails always enforce before launching another stage.
        if run_spend_usd >= intent.budget_usd {
            return GateDecision::RequireHuman {
                reason: format!(
                    "Run spend (${run_spend_usd:.2}) reached intent budget cap (${:.2}). Approve to go past the cap for this step, or cancel the run.",
                    intent.budget_usd
                ),
            };
        }
        if daily_spend_usd >= self.daily_budget_usd {
            return GateDecision::RequireHuman {
                reason: format!(
                    "Daily factory spend (${daily_spend_usd:.2}) reached the daily limit (${:.2}). Approve to continue this step anyway.",
                    self.daily_budget_usd
                ),
            };
        }

        // 2. Blast-radius & protected-path guardrails before Release.
        if next_capability == Capability::Release {
            if self.escalate_on_protected_paths {
                let protected = self.matched_protected_paths(&diff.changed_files);
                if !protected.is_empty() {
                    return GateDecision::RequireHuman {
                        reason: format!(
                            "Diff modifies protected path(s): {}. Human sign-off required before Release.",
                            protected.join(", ")
                        ),
                    };
                }
            }
            if diff.files_changed > self.max_files_changed
                || diff.lines_added + diff.lines_removed > self.max_diff_lines
            {
                return GateDecision::RequireHuman {
                    reason: format!(
                        "Blast-radius threshold exceeded ({} files, +{} -{} lines vs policy max {} files / {} lines).",
                        diff.files_changed,
                        diff.lines_added,
                        diff.lines_removed,
                        self.max_files_changed,
                        self.max_diff_lines
                    ),
                };
            }
            if self.escalate_on_high_security_finding && scorecard.has_high_or_critical_security() {
                return GateDecision::RequireHuman {
                    reason: "High or Critical security finding detected in Evidence Pack. Remediate or record an audited override before Release.".into(),
                };
            }
            if !scorecard.release_ready() {
                return GateDecision::RequireHuman {
                    reason: "One or more Assurance gates have not passed yet. Review the Evidence Pack before Release.".into(),
                };
            }
        }

        // 3. Critical risk always requires human sign-off before Build and Release.
        if self.require_human_on_critical_risk
            && intent.risk_tier == RiskTier::Critical
            && matches!(next_capability, Capability::Build | Capability::Release)
        {
            return GateDecision::RequireHuman {
                reason: format!(
                    "Critical risk tier requires human approval before entering {}.",
                    next_capability.label()
                ),
            };
        }

        // 4. Autonomy Continuum policy per intent.
        match intent.autonomy {
            AutonomyMode::StageGated => {
                if matches!(next_capability, Capability::Build | Capability::Release) {
                    return GateDecision::RequireHuman {
                        reason: format!(
                            "Stage-gated autonomy: review prior artifacts before {}.",
                            next_capability.label()
                        ),
                    };
                }
            }
            AutonomyMode::GateOnRelease => {
                if next_capability == Capability::Release {
                    return GateDecision::RequireHuman {
                        reason: "Gate on Release: Evidence Pack & Assurance Scorecard ready for final release sign-off.".into(),
                    };
                }
            }
            AutonomyMode::RiskTiered => {
                match intent.risk_tier {
                    RiskTier::Low => {}
                    RiskTier::Medium => {
                        if next_capability == Capability::Release {
                            return GateDecision::RequireHuman {
                            reason: "Risk-tiered autonomy (Medium): confirm Release with Evidence Pack.".into(),
                        };
                        }
                    }
                    RiskTier::High | RiskTier::Critical => {
                        if matches!(next_capability, Capability::Build | Capability::Release) {
                            return GateDecision::RequireHuman {
                                reason: format!(
                                    "Risk-tiered autonomy ({}): human gate before {}.",
                                    intent.risk_tier.label(),
                                    next_capability.label()
                                ),
                            };
                        }
                    }
                }
            }
            AutonomyMode::Autonomous => {}
        }

        GateDecision::AutoProceed
    }
}

/// Lightweight glob matcher supporting `*`, `**`, and `?` for protected-path policies.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let norm_path = path.trim_start_matches("./").replace('\\', "/");
    let norm_pat = pattern.trim_start_matches("./").replace('\\', "/");
    glob_inner(norm_pat.as_bytes(), norm_path.as_bytes())
}

fn glob_inner(pat: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize, bool)> = None;
    while t < text.len() {
        if p + 1 < pat.len() && pat[p] == b'*' && pat[p + 1] == b'*' {
            let mut next_p = p + 2;
            if next_p < pat.len() && pat[next_p] == b'/' {
                next_p += 1;
            }
            if glob_inner(&pat[next_p..], &text[t..]) {
                return true;
            }
            t += 1;
            continue;
        }
        if p < pat.len() && pat[p] == b'*' {
            star = Some((p + 1, t, false));
            p += 1;
            continue;
        }
        if p < pat.len() && (pat[p] == b'?' || pat[p] == text[t]) {
            p += 1;
            t += 1;
            continue;
        }
        if let Some((sp, st, is_double)) = star {
            if !is_double && text[st] == b'/' {
                return false;
            }
            let next_t = st + 1;
            star = Some((sp, next_t, is_double));
            p = sp;
            t = next_t;
            continue;
        }
        return false;
    }
    while p < pat.len() {
        if pat[p] == b'*' || (pat[p] == b'/' && p > 0 && pat[p - 1] == b'*') {
            p += 1;
        } else {
            break;
        }
    }
    p == pat.len()
}
