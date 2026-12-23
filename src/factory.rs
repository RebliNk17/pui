//! Pui Software Factory — full implementation of Gartner's 6-pillar AI Software Factory
//! operating model (Executable Intent, Shared Engineering Context, Adaptive 8-Capability
//! Orchestration, Governed Execution, Continuous Evaluation & Assurance, Observability & Control).
pub mod assurance;
pub mod attachments;
pub mod context;
pub mod conversations;
pub mod governance;
pub mod handoffs;
pub mod intent;
pub mod orchestrator;
pub mod telemetry;
pub mod triggers;

use assurance::{AssuranceScorecard, CheckEvidence, DiffSummary, EvidencePack, GateStatus};
use context::ContextPack;
use governance::GovernancePolicy;
use intent::{
    AcceptanceCriterion, AutonomyMode, Blueprint, Capability, Intent, IntentStatus, RiskTier,
    TriggerSource, builtin_blueprints,
};
use orchestrator::{FactoryRun, HumanGate, RunStatus, StageStatus};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use telemetry::{AuditActor, AuditEvent};

const SCHEMA_VERSION: u32 = 1;
const MAX_AUDIT_EVENTS: usize = 500;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FactoryStore {
    #[serde(default = "default_version")]
    pub version: u32,
    /// Markdown guidance only. Never consulted by execution or permission gates.
    #[serde(default = "context::default_worker_brief")]
    pub default_worker_brief: String,
    #[serde(default = "builtin_blueprints")]
    pub blueprints: Vec<Blueprint>,
    #[serde(default)]
    pub intents: Vec<Intent>,
    #[serde(default)]
    pub runs: Vec<FactoryRun>,
    #[serde(default)]
    pub contexts: BTreeMap<String, ContextPack>,
    #[serde(default)]
    pub policy: GovernancePolicy,
    #[serde(default)]
    pub triggers: triggers::TriggerConfig,
    #[serde(default)]
    pub audit: Vec<AuditEvent>,
    #[serde(default)]
    pub conversations: conversations::Conversations,
}

fn default_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for FactoryStore {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            default_worker_brief: context::default_worker_brief(),
            blueprints: builtin_blueprints(),
            intents: Vec::new(),
            runs: Vec::new(),
            contexts: BTreeMap::new(),
            policy: GovernancePolicy::default(),
            triggers: triggers::TriggerConfig::default(),
            audit: Vec::new(),
            conversations: Default::default(),
        }
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn default_store_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("pui").join("factory-v1"))
}

impl FactoryStore {
    /// All intake paths freeze the same Factory guidance at creation, never at dispatch.
    pub fn insert_new_intent(&mut self, mut intent: Intent) {
        intent.factory_default_brief = Some(self.default_worker_brief.clone());
        self.intents.insert(0, intent);
    }

    pub fn load_from(dir: &Path) -> Result<Self, String> {
        let path = dir.join("state.json");
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(format!("Cannot read {}: {err}", path.display())),
        };
        let mut store: Self = serde_json::from_slice(&raw).map_err(|err| {
            format!("Cannot read Factory records: {err}. The original file has not been changed.")
        })?;
        if store.version != SCHEMA_VERSION {
            return Err(format!(
                "Unsupported Factory data version {}. The original file has not been changed.",
                store.version
            ));
        }
        // Launch authority is window-local. In particular, never replay old trigger
        // queues (whose persisted state did not distinguish auto-launch from draft).
        for intent in &mut store.intents {
            attachments::validate(&intent.attachments)?;
            if intent.status == IntentStatus::Queued {
                intent.status = IntentStatus::Draft;
            }
        }
        store.ensure_builtins();
        Ok(store)
    }

    pub fn save_to(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Cannot create factory store {}: {e}", dir.display()))?;
        let tmp = dir.join(format!("state.{}.tmp", uuid::Uuid::new_v4()));
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| format!("Cannot encode factory state: {e}"))?;
        // State may contain private worker-readable excerpts. Publish only a complete, private file.
        use std::io::Write;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut out = options
            .open(&tmp)
            .map_err(|e| format!("Cannot create Factory state: {e}"))?;
        let result = out.write_all(&bytes).and_then(|()| out.sync_all());
        drop(out);
        result
            .and_then(|()| fs::rename(&tmp, dir.join("state.json")))
            .map_err(|e| {
                let _ = fs::remove_file(&tmp);
                format!("Cannot save Factory state: {e}")
            })
    }

    pub fn ensure_builtins(&mut self) {
        for bp in builtin_blueprints() {
            if !self.blueprints.iter().any(|existing| existing.id == bp.id) {
                self.blueprints.push(bp);
            }
        }
    }

    /// Opt-in save of custom blueprints to `<repo>/.pui/factory/blueprints.json`.
    pub fn save_blueprints_to_repo(&self, repo: &Path) -> Result<PathBuf, String> {
        let dir = repo.join(".pui").join("factory");
        fs::create_dir_all(&dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
        let custom: Vec<&Blueprint> = self.blueprints.iter().filter(|b| !b.builtin).collect();
        let json = serde_json::to_string_pretty(&custom)
            .map_err(|e| format!("Failed to serialize blueprints.json: {e}"))?;
        let path = dir.join("blueprints.json");
        fs::write(&path, json).map_err(|e| format!("Failed to write blueprints.json: {e}"))?;
        Ok(path)
    }

    /// Opt-in load of custom blueprints from `<repo>/.pui/factory/blueprints.json`.
    pub fn load_blueprints_from_repo(&mut self, repo: &Path) -> Result<usize, String> {
        let path = repo.join(".pui").join("factory").join("blueprints.json");
        if !path.is_file() {
            return Ok(0);
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        let loaded: Vec<Blueprint> =
            serde_json::from_str(&raw).map_err(|e| format!("Invalid {}: {e}", path.display()))?;
        let mut count = 0usize;
        for mut bp in loaded {
            if bp.id.trim().is_empty() || bp.name.trim().is_empty() || bp.capabilities.is_empty() {
                continue;
            }
            bp.builtin = false;
            if let Some(existing) = self
                .blueprints
                .iter_mut()
                .find(|existing| existing.id == bp.id && !existing.builtin)
            {
                *existing = bp;
                count += 1;
            } else if !self.blueprints.iter().any(|existing| existing.id == bp.id) {
                self.blueprints.push(bp);
                count += 1;
            }
        }
        self.ensure_builtins();
        Ok(count)
    }

    pub fn upsert_custom_blueprint(
        &mut self,
        editing_id: Option<&str>,
        mut bp: Blueprint,
    ) -> Result<String, String> {
        bp.name = bp.name.trim().to_owned();
        bp.description = bp.description.trim().to_owned();
        if bp.name.is_empty() {
            return Err("Blueprint name cannot be empty.".into());
        }
        if bp.capabilities.is_empty() {
            return Err("Add at least one capability to the blueprint sequence.".into());
        }
        if bp.capabilities.len() > 12 {
            return Err("Blueprints may contain at most 12 capability stages.".into());
        }
        let id = if let Some(existing_id) = editing_id {
            existing_id.to_owned()
        } else {
            let mut slug: String = bp
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect();
            while slug.contains("--") {
                slug = slug.replace("--", "-");
            }
            let base = slug.trim_matches('-');
            let base = if base.is_empty() { "custom" } else { base };
            let mut candidate = format!("custom-{base}");
            let mut n = 2usize;
            while self.blueprints.iter().any(|b| b.id == candidate) {
                candidate = format!("custom-{base}-{n}");
                n += 1;
            }
            candidate
        };
        let saved_name = bp.name.clone();
        bp.id = id.clone();
        bp.builtin = false;
        if let Some(slot) = self
            .blueprints
            .iter_mut()
            .find(|existing| existing.id == id && !existing.builtin)
        {
            *slot = bp;
        } else {
            self.blueprints.push(bp);
        }
        self.record_audit(
            AuditActor::Human,
            "blueprint_saved",
            format!("Saved custom blueprint \"{saved_name}\" (`{id}`)"),
            None,
            None,
            None,
        );
        Ok(id)
    }

    pub fn delete_custom_blueprint(&mut self, id: &str) -> bool {
        let before = self.blueprints.len();
        self.blueprints.retain(|b| b.builtin || b.id != id);
        let removed = self.blueprints.len() < before;
        if removed {
            self.record_audit(
                AuditActor::Human,
                "blueprint_deleted",
                format!("Deleted custom blueprint `{id}`"),
                None,
                None,
                None,
            );
        }
        removed
    }

    pub fn blueprint(&self, id: &str) -> Option<&Blueprint> {
        self.blueprints.iter().find(|b| b.id == id)
    }

    pub fn context_for_mut(&mut self, repo: &Path) -> &mut ContextPack {
        let key = repo.display().to_string();
        self.contexts
            .entry(key)
            .or_insert_with(|| ContextPack::for_repo(repo))
    }

    pub fn context_for(&self, repo: &Path) -> Option<&ContextPack> {
        self.contexts.get(&repo.display().to_string())
    }

    pub fn record_audit(
        &mut self,
        actor: AuditActor,
        kind: impl Into<String>,
        summary: impl Into<String>,
        run_id: Option<String>,
        intent_id: Option<String>,
        capability: Option<Capability>,
    ) {
        let kind = kind.into();
        let label = attachments::audit_label(&kind);
        let summary = if let Some(label) = label
            && intent_id.as_ref().is_some_and(|id| {
                self.intents
                    .iter()
                    .any(|i| &i.id == id && !i.attachments.is_empty())
            }) {
            format!("{label} · see the task record for details.")
        } else {
            summary.into()
        };
        self.audit.push(AuditEvent {
            id: format!("ev-{}", &uuid::Uuid::new_v4().to_string()[..8]),
            timestamp: now_secs(),
            run_id,
            intent_id,
            capability,
            actor,
            kind,
            summary,
        });
        if self.audit.len() > MAX_AUDIT_EVENTS {
            let drain = self.audit.len() - MAX_AUDIT_EVENTS;
            self.audit.drain(0..drain);
        }
    }

    /// Rich deterministic demo state for Design Preview & UI testing.
    pub fn demo(repo: PathBuf) -> Self {
        let now = now_secs();
        let mut store = Self::default();
        let ctx = store.context_for_mut(&repo);
        ctx.architecture = format!(
            "Repository: `pui` (`{}`)\nCore Rust desktop workspace + bundled Pi RPC harness + CEF browser.\n\
             Key layers: `src/factory/` (SDLC orchestration), `src/tasks/` (isolated worktrees), `src/app/` (egui UI).",
            repo.display()
        );
        ctx.default_checks = vec![
            "cargo clippy --offline --all-targets -- -D warnings".into(),
            "cargo test --offline --bin pui -- factory".into(),
        ];
        ctx.add_decision(
            "Gate on Release by default",
            "Keep Understand→Secure autonomous in isolated worktrees while pausing before PR merge for human judgment.",
            None,
            now.saturating_sub(7200),
        );

        // Intent 1: Needs human Release approval with full Evidence Pack
        let mut i1 = Intent::new(
            "Migrate webhook retries to bounded exponential backoff",
            "Replace unbounded retry loops in webhook delivery with jittered exponential backoff, dead-letter recording, and metrics.",
            repo.clone(),
            "feature-delivery",
            now.saturating_sub(2400),
        );
        i1.status = IntentStatus::NeedsHuman;
        i1.trigger = TriggerSource::Ticket("ALTM-15402".into());
        i1.acceptance_criteria = vec![
            AcceptanceCriterion::new(
                "AC-1",
                "Retries cap at 5 attempts with jittered backoff and DLQ handoff",
                Some("cargo test --offline -- webhook_backoff".into()),
            ),
            AcceptanceCriterion::new(
                "AC-2",
                "Zero clippy warnings across all targets",
                Some("cargo clippy --offline --all-targets -- -D warnings".into()),
            ),
        ];
        let bp1 = store.blueprint("feature-delivery").unwrap().clone();
        let mut r1 = FactoryRun::from_intent(&i1, &bp1, now.saturating_sub(2100));
        r1.status = RunStatus::NeedsHuman;
        r1.branch = Some("factory/altm-15402-webhook-backoff".into());
        r1.current_stage_idx = 6; // Release
        for s in &mut r1.stages[..6] {
            s.status = StageStatus::Passed;
            s.attempt = 1;
            s.cost_usd = 0.28;
            s.summary = format!("{} completed cleanly", s.capability.label());
        }
        r1.stages[6].status = StageStatus::WaitingHuman;
        r1.total_cost_usd = 1.68;
        r1.evidence = EvidencePack {
            frozen_checks:Some(i1.executable_checks()),
            git_candidate: None,
            checks: vec![
                CheckEvidence {
                    id: "AC-1".into(),
                    command: "cargo test --offline -- webhook_backoff".into(),
                    passed: true,
                    exit_code: 0,
                    duration_ms: 1420,
                    output_excerpt: "test result: ok. 8 passed; 0 failed".into(),
                    ran_at: now.saturating_sub(420),
                },
                CheckEvidence {
                    id: "AC-2".into(),
                    command: "cargo clippy --offline --all-targets -- -D warnings".into(),
                    passed: true,
                    exit_code: 0,
                    duration_ms: 3180,
                    output_excerpt: "Finished dev profile — 0 warnings".into(),
                    ran_at: now.saturating_sub(400),
                },
            ],
            findings: vec![],
            diff: DiffSummary {
                files_changed: 4,
                lines_added: 148,
                lines_removed: 34,
                changed_files: vec![
                    "src/webhooks/retry.rs".into(),
                    "src/webhooks/dlq.rs".into(),
                    "src/webhooks/metrics.rs".into(),
                    "tests/webhook_backoff.rs".into(),
                ],
                protected_files_touched: vec![],
             ..Default::default() },
            evaluator_summary: Some("VERDICT: PASS — All 2 acceptance criteria verified against git diff and test output.".into()),
            security_summary: Some("SECURITY_VERDICT: PASS — No secrets, injection vectors, or policy violations found.".into()),
            scorecard: AssuranceScorecard {
                quality: assurance::DimensionResult { status: GateStatus::Pass, summary: "2/2 frozen checks passed".into() },
                security: assurance::DimensionResult { status: GateStatus::Pass, summary: "Clean diff & security audit passed".into() },
                architecture: assurance::DimensionResult { status: GateStatus::Pass, summary: "Aligned with shared architecture context".into() },
                policy: assurance::DimensionResult { status: GateStatus::Pass, summary: "Within blast-radius & protected-path policy".into() },
                budget: assurance::DimensionResult { status: GateStatus::Pass, summary: "$1.68 / $8.00".into() },
                override_note: None,
            },
        };
        r1.pending_gate = Some(HumanGate {
            capability: Capability::Release,
            reason: "Gate on Release: Evidence Pack & Assurance Scorecard ready for final release sign-off.".into(),
            requested_at: now.saturating_sub(360),
            resolved_at: None,
            approved: None,
            note: None,
        });
        i1.active_run_id = Some(r1.id.clone());

        // Intent 2: Actively running in Build
        let mut i2 = Intent::new(
            "Patch CVE-2026-4119 TLS hostname verification in proxy",
            "Enforce strict SNI + SAN hostname matching on upstream TLS handshakes and add regression tests.",
            repo.clone(),
            "security-remediation",
            now.saturating_sub(900),
        );
        i2.risk_tier = RiskTier::High;
        i2.status = IntentStatus::Running;
        i2.trigger = TriggerSource::Vulnerability("CVE-2026-4119".into());
        let bp2 = store.blueprint("security-remediation").unwrap().clone();
        let mut r2 = FactoryRun::from_intent(&i2, &bp2, now.saturating_sub(620));
        r2.status = RunStatus::Running;
        r2.branch = Some("factory/cve-2026-4119-tls-san".into());
        r2.current_stage_idx = 2; // Build
        r2.stages[0].status = StageStatus::Passed;
        r2.stages[1].status = StageStatus::Passed;
        r2.stages[2].status = StageStatus::Running;
        r2.stages[2].attempt = 1;
        r2.total_cost_usd = 0.74;
        i2.active_run_id = Some(r2.id.clone());

        // Intent 3: Queued
        let mut i3 = Intent::new(
            "Upgrade OpenTelemetry SDK crates to 0.28 and remove deprecated spans",
            "Bump opentelemetry crates, update span attribute APIs, and confirm trace export tests pass.",
            repo.clone(),
            "maintenance-deps",
            now.saturating_sub(300),
        );
        i3.risk_tier = RiskTier::Low;
        i3.autonomy = AutonomyMode::RiskTiered;
        i3.status = IntentStatus::Queued;
        i3.trigger = TriggerSource::Maintenance;

        // Intent 4: Shipped
        let mut i4 = Intent::new(
            "Fix race condition in concurrent worktree cleanup",
            "Serialize branch deletion lock checks so parallel worktree cleanups never contend on git ref locks.",
            repo,
            "bug-incident",
            now.saturating_sub(5400),
        );
        i4.status = IntentStatus::Shipped;
        let bp4 = store.blueprint("bug-incident").unwrap().clone();
        let mut r4 = FactoryRun::from_intent(&i4, &bp4, now.saturating_sub(5300));
        r4.status = RunStatus::Shipped;
        r4.finished_at = Some(now.saturating_sub(4200));
        r4.pr_url = Some("https://github.com/acme/pui/pull/412".into());
        r4.total_cost_usd = 1.12;
        for s in &mut r4.stages {
            s.status = StageStatus::Passed;
            s.attempt = 1;
        }
        r4.current_stage_idx = r4.stages.len();
        i4.active_run_id = Some(r4.id.clone());

        store.intents = vec![i1, i2, i3, i4];
        store.runs = vec![r1, r2, r4];
        store.record_audit(
            AuditActor::System,
            "gate_requested",
            "Run paused at Release gate with 5/5 assurance dimensions passing",
            Some(store.runs[0].id.clone()),
            Some(store.intents[0].id.clone()),
            Some(Capability::Release),
        );
        store.record_audit(
            AuditActor::Agent,
            "stage_started",
            "Build capability running in isolated worktree for CVE-2026-4119",
            Some(store.runs[1].id.clone()),
            Some(store.intents[1].id.clone()),
            Some(Capability::Build),
        );
        store.record_audit(
            AuditActor::Human,
            "release_approved",
            "Approved Release for PR #412 (worktree cleanup race fix)",
            Some(store.runs[2].id.clone()),
            Some(store.intents[3].id.clone()),
            Some(Capability::Release),
        );
        store
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn governance_enforces_autonomy_continuum_protected_paths_and_budget() {
        let policy = GovernancePolicy::default();
        let mut intent = Intent::new(
            "Update API handler",
            "Add pagination support",
            PathBuf::from("/tmp/repo"),
            "feature-delivery",
            1000,
        );
        let mut passing_score = AssuranceScorecard::default();
        passing_score.quality.status = GateStatus::Pass;
        passing_score.security.status = GateStatus::Pass;
        passing_score.architecture.status = GateStatus::Pass;
        passing_score.policy.status = GateStatus::Pass;
        passing_score.budget.status = GateStatus::Pass;

        let clean_diff = DiffSummary {
            files_changed: 3,
            lines_added: 80,
            lines_removed: 12,
            changed_files: vec!["src/api.rs".into()],
            protected_files_touched: vec![],
            ..Default::default()
        };

        // GateOnRelease: auto-proceeds through Build, pauses at Release.
        assert_eq!(
            policy.evaluate_gate(
                &intent,
                Capability::Build,
                &passing_score,
                &clean_diff,
                1.0,
                2.0
            ),
            governance::GateDecision::AutoProceed
        );
        assert!(matches!(
            policy.evaluate_gate(
                &intent,
                Capability::Release,
                &passing_score,
                &clean_diff,
                1.0,
                2.0
            ),
            governance::GateDecision::RequireHuman { .. }
        ));

        // Autonomous + Low risk auto-proceeds through Release ONLY when clean.
        intent.autonomy = AutonomyMode::Autonomous;
        intent.risk_tier = RiskTier::Low;
        assert_eq!(
            policy.evaluate_gate(
                &intent,
                Capability::Release,
                &passing_score,
                &clean_diff,
                1.0,
                2.0
            ),
            governance::GateDecision::AutoProceed
        );

        // Protected path escalates even in Autonomous mode.
        let prod_diff = DiffSummary {
            files_changed: 1,
            lines_added: 10,
            lines_removed: 2,
            changed_files: vec![".github/workflows/deploy.yml".into()],
            protected_files_touched: vec![".github/workflows/deploy.yml".into()],
            ..Default::default()
        };
        assert!(matches!(
            policy.evaluate_gate(&intent, Capability::Release, &passing_score, &prod_diff, 1.0, 2.0),
            governance::GateDecision::RequireHuman { reason } if reason.contains("protected path")
        ));

        // Budget cap escalates immediately before launching another stage.
        assert!(matches!(
            policy.evaluate_gate(&intent, Capability::Build, &passing_score, &clean_diff, 8.0, 8.0),
            governance::GateDecision::RequireHuman { reason } if reason.contains("budget cap")
        ));
    }

    #[test]
    fn deterministic_security_scanner_catches_leaked_keys_and_protected_paths() {
        let policy = GovernancePolicy::default();
        let diff = DiffSummary {
            files_changed: 2,
            lines_added: 5,
            lines_removed: 0,
            changed_files: vec!["src/config.rs".into(), "k8s/prod/deploy.yaml".into()],
            protected_files_touched: vec![],
            ..Default::default()
        };
        let patch = "+++ b/src/config.rs\n+const TOKEN: &str = \"ghp_1234567890abcdef\";\n";
        let findings = assurance::scan_diff_for_security(patch, &diff, &policy);
        assert!(findings.iter().any(
            |f| f.severity == assurance::Severity::Critical && f.category == "Secret exposure"
        ));
        assert!(
            findings.iter().any(|f| f.category == "Protected path"
                && f.path.as_deref() == Some("k8s/prod/deploy.yaml"))
        );
    }

    #[test]
    fn orchestrator_loops_back_to_build_on_evaluate_failure_until_repair_budget_exhausted() {
        let policy = GovernancePolicy::default();
        let mut intent = Intent::new(
            "Fix parser",
            "Handle empty input",
            PathBuf::from("/tmp/repo"),
            "feature-delivery",
            1000,
        );
        intent.max_repairs = 1;
        let bp = builtin_blueprints()
            .into_iter()
            .find(|b| b.id == "feature-delivery")
            .unwrap();
        let mut run = FactoryRun::from_intent(&intent, &bp, 1000);
        // Simulate Evaluate (idx 4) failing after Build (idx 3).
        run.current_stage_idx = 4;
        run.stages[4].status = StageStatus::Failed;
        run.stages[4].error = Some("unit test failed".into());

        assert!(matches!(
            orchestrator::decide_next_action(&run, &intent, &policy, 0.0, false),
            orchestrator::NextAction::RepairInBuild { build_idx: 3, .. }
        ));

        // Once repair budget is exhausted, escalate cleanly to human.
        run.repairs_used = 1;
        assert!(matches!(
            orchestrator::decide_next_action(&run, &intent, &policy, 0.0, false),
            orchestrator::NextAction::PauseForHuman { stage_idx: 4, .. }
        ));
    }

    #[test]
    fn a_clean_diff_and_green_checks_do_not_claim_a_review_took_place() {
        let mut pack = EvidencePack::default();
        pack.diff.changed_files.push("src/lib.rs".into());
        pack.checks.push(CheckEvidence {
            id: "test".into(),
            command: "fixture".into(),
            passed: true,
            exit_code: 0,
            duration_ms: 1,
            output_excerpt: String::new(),
            ran_at: 1,
        });
        let policy = GovernancePolicy::default();
        let waiting = assurance::compute_scorecard(&pack, &policy, 8.0, 0.0, None, None);
        assert_eq!(waiting.quality.status, GateStatus::Pending);
        assert_eq!(waiting.security.status, GateStatus::Pending);
        assert!(!waiting.release_ready());
        let passed = assurance::compute_scorecard(&pack, &policy, 8.0, 0.0, Some(true), Some(true));
        assert!(passed.release_ready());
    }

    #[test]
    fn security_intake_guides_build_without_replacing_the_final_audit() {
        let intent = Intent::new(
            "Review evidence",
            "Check the requested findings",
            "/fixture".into(),
            "security-remediation",
            0,
        );
        let bp = builtin_blueprints()
            .into_iter()
            .find(|bp| bp.id == intent.blueprint_id)
            .unwrap();
        let mut run = FactoryRun::from_intent(&intent, &bp, 0);
        run.current_stage_idx = 1;
        let intake = orchestrator::build_capability_prompt(&intent, &run, Capability::Secure, "");
        assert!(intake.contains("not that the repository is clean"));
        assert!(intake.contains("Do not require a remediation diff"));
        run.stages[1].status = orchestrator::StageStatus::Passed;
        run.stages[1].artifact = "Confirmed finding: sensitive values are printed in logs".into();
        run.current_stage_idx = 2;
        let build = orchestrator::build_capability_prompt(&intent, &run, Capability::Build, "");
        assert!(build.contains("Confirmed finding: sensitive values are printed in logs"));
        run.current_stage_idx = 4;
        let audit = orchestrator::build_capability_prompt(&intent, &run, Capability::Secure, "");
        assert!(audit.contains("Review the frozen diff"));
        assert!(!audit.contains("not that the repository is clean"));
    }

    #[test]
    fn holdout_criteria_are_hidden_from_build_prompt_but_visible_to_evaluate() {
        let mut intent = Intent::new(
            "Rate limiter",
            "Add token bucket limiter",
            PathBuf::from("/tmp/repo"),
            "feature-delivery",
            1000,
        );
        let mut holdout = AcceptanceCriterion::new("H-1", "Secret burst scenario", None);
        holdout.holdout = true;
        intent
            .acceptance_criteria
            .push(AcceptanceCriterion::new("AC-1", "Basic limit", None));
        intent.acceptance_criteria.push(holdout);

        let bp = builtin_blueprints()
            .into_iter()
            .find(|b| b.id == "feature-delivery")
            .unwrap();
        let mut run = FactoryRun::from_intent(&intent, &bp, 1000);
        run.evidence.checks.push(CheckEvidence {
            id: "H-1".into(),
            command: "private-holdout-check".into(),
            passed: false,
            exit_code: 1,
            duration_ms: 30,
            output_excerpt: "Hidden fixture output".into(),
            ran_at: 1000,
        });
        for cap in Capability::ALL
            .into_iter()
            .filter(|c| *c != Capability::Evaluate)
        {
            let prompt = orchestrator::build_capability_prompt(&intent, &run, cap, "");
            assert!(prompt.contains("Basic limit"));
            assert!(!prompt.contains("Secret burst scenario"));
            assert!(!prompt.contains("private-holdout-check"));
            assert!(!prompt.contains("Hidden fixture output"));
        }

        let eval_prompt =
            orchestrator::build_capability_prompt(&intent, &run, Capability::Evaluate, "");
        assert!(eval_prompt.contains("Secret burst scenario"));
        assert!(eval_prompt.contains("[HOLDOUT]"));
    }

    #[test]
    fn context_pack_persists_to_repo_and_store_roundtrips_atomically() {
        let tmp = std::env::temp_dir().join(format!("pui-factory-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();

        let (arch, checks) = context::scan_repository(&tmp);
        assert!(arch.contains("Rust (Cargo)"));
        assert!(checks.iter().any(|c| c.contains("cargo test")));

        let mut store = FactoryStore::default();
        let pack = store.context_for_mut(&tmp);
        pack.architecture = arch;
        pack.default_checks = checks;
        pack.add_decision("Use SQLite", "Zero external deps", None, 1234);
        pack.save_to_repo(&tmp, 1234).unwrap();

        let mut reloaded_pack = ContextPack::for_repo(&tmp);
        assert!(reloaded_pack.load_from_repo(&tmp).unwrap());
        assert_eq!(reloaded_pack.decisions.len(), 1);
        assert_eq!(reloaded_pack.decisions[0].id, "ADR-001");

        let store_dir = tmp.join("store");
        store.save_to(&store_dir).unwrap();
        let reloaded = FactoryStore::load_from(&store_dir).unwrap();
        assert!(reloaded.blueprint("feature-delivery").is_some());
        assert!(reloaded.context_for(&tmp).is_some());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pr_and_scheduled_triggers_enqueue_deduplicated_intents_and_record_audit() {
        let mut store = FactoryStore::default();
        store.triggers.pr_ci_failures_enabled = true;
        store.triggers.pr_auto_launch = true;

        let pr_sig = triggers::PrFailureSignal {
            repo: "acme/infra".into(),
            number: 1067,
            url: "https://github.com/acme/infra/pull/1067".into(),
            cwd: PathBuf::from("/tmp/infra"),
            head_branch: "fix/ci".into(),
            failed_checks: vec!["unit-tests (FAILURE)".into()],
            has_conflict: false,
            changes_requested: false,
            fingerprint: "ci:unit-tests".into(),
        };
        store.default_worker_brief = "PR guidance".into();
        let first = triggers::handle_pr_signal(&mut store, &pr_sig, 2000).unwrap();
        assert_eq!(
            store.intents[0].factory_default_brief.as_deref(),
            Some("PR guidance")
        );
        assert!(first.auto_launch);
        assert_eq!(store.intents.len(), 1);
        assert!(store.intents[0].title.contains("PR #1067"));

        // Duplicate poll with same fingerprint must NOT enqueue a second intent.
        assert!(triggers::handle_pr_signal(&mut store, &pr_sig, 2030).is_none());
        assert_eq!(store.intents.len(), 1);

        // Scheduled monitor matching rule enqueues once per firing timestamp.
        store
            .triggers
            .scheduled_rules
            .push(triggers::ScheduledTriggerRule {
                id: "rule-1".into(),
                enabled: true,
                job_id: None,
                job_name_filter: "cve".into(),
                blueprint_id: "security-remediation".into(),
                risk_tier: RiskTier::High,
                autonomy: AutonomyMode::GateOnRelease,
                auto_launch: false,
                budget_usd: 10.0,
                trigger_count: 0,
                last_triggered_at: None,
            });
        let job_sig = triggers::ScheduledJobSignal {
            job_id: "job-99".into(),
            job_name: "Nightly CVE scanner".into(),
            is_monitor: true,
            cwd: PathBuf::from("/tmp/infra"),
            message: "Patch newly detected CVE".into(),
            output_excerpt: "CVE-2026-9999 detected in openssl".into(),
            fired_at: 3000,
        };
        store.default_worker_brief = "Job guidance".into();
        let sched = triggers::handle_scheduled_signal(&mut store, &job_sig, 3000).unwrap();
        assert_eq!(
            store.intents[0].factory_default_brief.as_deref(),
            Some("Job guidance")
        );
        assert!(!sched.auto_launch);
        assert_eq!(store.intents.len(), 2);
        assert_eq!(store.intents[0].blueprint_id, "security-remediation");
        assert_eq!(store.triggers.scheduled_rules[0].trigger_count, 1);

        // Same firing timestamp deduplicates.
        assert!(triggers::handle_scheduled_signal(&mut store, &job_sig, 3005).is_none());
        assert_eq!(store.intents.len(), 2);

        // Jira ticket status trigger: moving a ticket to "In Progress" enqueues & auto-launches once.
        store.triggers.jira.enabled = true;
        store.triggers.jira.project_key = "ALTM".into();
        store.triggers.jira.trigger_statuses = "In Progress, Ready for Dev".into();
        store.triggers.jira.auto_launch = true;

        let jira_todo = triggers::JiraTicketSignal {
            key: "ALTM-15900".into(),
            summary: "Add PostgreSQL TLS enforcement".into(),
            description: "Enforce sslmode=require across app and migrator".into(),
            status: "To Do".into(),
            issue_type: "Task".into(),
            priority: "High".into(),
            url: "https://chainalysis.atlassian.net/browse/ALTM-15900".into(),
            cwd: PathBuf::from("/tmp/infra"),
        };
        assert!(triggers::handle_jira_signal(&mut store, &jira_todo, 4000).is_none());

        let mut jira_in_progress = jira_todo;
        jira_in_progress.status = "In Progress".into();
        store.default_worker_brief.clear();
        let jira_out = triggers::handle_jira_signal(&mut store, &jira_in_progress, 4010).unwrap();
        assert_eq!(store.intents[0].factory_default_brief.as_deref(), Some(""));
        assert!(jira_out.auto_launch);
        assert_eq!(store.intents.len(), 3);
        assert_eq!(
            store.intents[0].title,
            "ALTM-15900: Add PostgreSQL TLS enforcement"
        );
        assert_eq!(
            store.intents[0].trigger,
            TriggerSource::Ticket("ALTM-15900".into())
        );
        assert_eq!(store.triggers.jira.trigger_count, 1);

        // Repeated poll while still in "In Progress" does not duplicate.
        assert!(triggers::handle_jira_signal(&mut store, &jira_in_progress, 4040).is_none());
        assert_eq!(store.intents.len(), 3);
    }

    #[test]
    fn structured_intent_parser_extracts_fenced_json_and_builds_refiner_prompt() {
        let prompt = intent::build_intent_refiner_prompt(
            "ALTM-15402: Add rate limiter",
            "Rust service",
            &["cargo test --offline".into()],
            &builtin_blueprints(),
        );
        assert!(prompt.contains("ALTM-15402"));
        assert!(prompt.contains("holdout_scenarios"));
        assert!(prompt.contains("cargo test --offline"));

        let llm_reply = "I inspected the repo and ticket.\n\n```json\n{\n\
            \"title\": \"Add token-bucket rate limiter\",\n\
            \"objective\": \"Enforce per-tenant rate limits on /v1/events.\",\n\
            \"constraints\": \"Zero new runtime dependencies\",\n\
            \"non_goals\": \"Distributed Redis state\",\n\
            \"blueprint_id\": \"feature-delivery\",\n\
            \"risk_tier\": \"medium\",\n\
            \"trigger_ticket\": \"ALTM-15402\",\n\
            \"acceptance_criteria\": [\"Return 429 with Retry-After\"],\n\
            \"frozen_checks\": [\"cargo test --offline -- rate_limit\"],\n\
            \"holdout_scenarios\": [\"Burst 500 concurrent requests without panic\"]\n\
        }\n```\n";
        let parsed = intent::parse_structured_intent(llm_reply).unwrap();
        assert_eq!(parsed.title, "Add token-bucket rate limiter");
        assert_eq!(parsed.blueprint_id.as_deref(), Some("feature-delivery"));
        assert_eq!(parsed.risk_tier, Some(RiskTier::Medium));
        assert_eq!(parsed.trigger_ticket.as_deref(), Some("ALTM-15402"));
        assert_eq!(parsed.acceptance_criteria.len(), 1);
        assert_eq!(
            parsed.frozen_checks,
            vec!["cargo test --offline -- rate_limit"]
        );
        assert_eq!(parsed.holdout_scenarios.len(), 1);
    }

    #[test]
    fn custom_blueprints_upsert_delete_and_sync_to_repo() {
        let tmp = std::env::temp_dir().join(format!("pui-bp-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();

        let mut store = FactoryStore::default();
        let id = store
            .upsert_custom_blueprint(
                None,
                Blueprint {
                    id: String::new(),
                    name: "Fast Hotfix".into(),
                    description: "Rapid diagnose, fix, verify, release, and smoke check.".into(),
                    capabilities: vec![
                        Capability::Understand,
                        Capability::Build,
                        Capability::Evaluate,
                        Capability::Release,
                        Capability::Operate,
                    ],
                    default_risk: RiskTier::High,
                    default_autonomy: AutonomyMode::GateOnRelease,
                    default_checks: vec!["cargo test --offline".into()],
                    builtin: false,
                },
            )
            .unwrap();
        assert!(id.starts_with("custom-"));
        assert!(store.blueprint(&id).is_some());

        store.save_blueprints_to_repo(&tmp).unwrap();
        let mut reloaded = FactoryStore::default();
        let loaded = reloaded.load_blueprints_from_repo(&tmp).unwrap();
        assert_eq!(loaded, 1);
        let bp = reloaded.blueprint(&id).unwrap();
        assert_eq!(bp.name, "Fast Hotfix");
        assert_eq!(bp.capabilities.len(), 5);
        assert!(!bp.builtin);

        assert!(reloaded.delete_custom_blueprint(&id));
        assert!(reloaded.blueprint(&id).is_none());
        // Built-in blueprints cannot be deleted.
        assert!(!reloaded.delete_custom_blueprint("feature-delivery"));
        assert!(reloaded.blueprint("feature-delivery").is_some());
        let _ = fs::remove_dir_all(&tmp);
    }
}
