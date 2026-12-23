//! CLI-only sample records for the native exhibit. No scheduler, worker, host check or file I/O.
use super::*;
use crate::factory::{
    intent::{AcceptanceCriterion, Capability, IntentStatus},
    orchestrator::{FactoryRun, ReviewCheckpoint, RunStatus, StageStatus},
};

impl Pui {
    pub(in crate::app) fn open_factory_desk_sample(&mut self, view: &str) {
        if self.demo && matches!(view, "new-task" | "new-task-review") {
            let draft = &mut self.factory.draft;
            draft.reset(
                AutonomyMode::GateOnRelease,
                8.0,
                &["cargo test --offline".into()],
            );
            draft.raw_intake = "Retries **never stop** when the webhook target is down.\n\n- cap attempts\n- record failures in `dead_letter`".into();
            if view == "new-task" {
                return;
            }
            draft.title = "Bound webhook retries".into();
            draft.objective = "## Goal\nStop retrying after **six attempts** and keep the failed payload.\n\n1. Use exponential backoff\n2. Write to `dead_letter`".into();
            draft.criteria_lines = "A target that stays down is retried six times".into();
            return;
        }
        if !self.demo
            || !matches!(
                view,
                "interrupted"
                    | "chat"
                    | "narrow"
                    | "narrow-list"
                    | "long-request"
                    | "failed-review"
            )
        {
            return;
        }
        let now = crate::factory::now_secs();
        let mut task = Intent::new(
            "Review keyboard navigation",
            "Verify keyboard-only navigation in the task list and preserve focus when returning from task details.",
            self.prefs.cwd.clone(),
            "feature-delivery",
            now.saturating_sub(900),
        );
        if view == "long-request" {
            task.title = "Review dependency updates".into();
            task.objective = format!(
                "Review the dependency update records and verify the change before release.\nhttps://example.invalid/review?filter={}\n{}",
                "%22example%22".repeat(48),
                "Keep context and links in the original request, not above the run steps. "
                    .repeat(12),
            );
        }
        task.id = "sample-keyboard-review".into();
        task.status = IntentStatus::Failed;
        task.constraints = "Keep the existing pointer interactions intact.".into();
        task.design_rules = "Use the native focus ring in both themes.".into();
        task.open_pr_on_release = false;
        let mut holdout =
            AcceptanceCriterion::new("HOLD-1", "Check return focus in a narrow window.", None);
        holdout.holdout = true;
        task.acceptance_criteria = vec![
            AcceptanceCriterion::new("AC-1", "Tab reaches every task row.", None),
            holdout,
        ];
        let mut run = FactoryRun::from_intent(
            &task,
            self.factory
                .store
                .blueprint(&task.blueprint_id)
                .expect("built-in demo blueprint"),
            now.saturating_sub(840),
        );
        run.id = "sample-run-keyboard".into();
        let idx = run
            .stages
            .iter()
            .position(|s| s.capability == Capability::Evaluate)
            .unwrap();
        run.current_stage_idx = idx;
        for s in &mut run.stages[..idx] {
            s.status = StageStatus::Passed;
            s.attempt = 1;
            s.summary = "Sample stage completed. No worker was invoked.".into();
        }
        run.stages[idx].status = StageStatus::Failed;
        run.stages[idx].attempt = 1;
        run.status = RunStatus::Failed;
        run.branch = Some("sample/keyboard-navigation".into());
        run.error = Some(
            "Sample record: the review worker disconnected before returning a verdict.".into(),
        );
        run.review_checkpoint = Some(ReviewCheckpoint {
            stage: idx,
            attempt: 1,
            worker: "sample-reviewer".into(),
            model: "sample/offline".into(),
            source_session: None,
            source_session_id: None,
            worker_pid: None,
            permission_ceiling: 0,
            usage_confirmed: false,
            reported_cost: 0.,
            interrupted: true,
            head: "sample-base".into(),
            tree: "sample-tree".into(),
            fingerprint: "sample-only".into(),
            index: "sample-only".into(),
            receipt: String::new(),
            brief: "sample-only".into(),
        });
        task.active_run_id = Some(run.id.clone());
        if view == "failed-review" {
            task.title = "Fix critical vulnerabilities in every service image and confirm that the scanner agrees".into();
            task.objective =
                "Fix the critical findings that already have an available update.".into();
            task.status = IntentStatus::NeedsHuman;
            run.stages = [
                Capability::Understand,
                Capability::Secure,
                Capability::Build,
                Capability::Evaluate,
                Capability::Secure,
                Capability::Release,
            ]
            .into_iter()
            .map(crate::factory::orchestrator::StageExecution::pending)
            .collect();
            run.stages[0].status = StageStatus::Passed;
            run.current_stage_idx = 1;
            let reason = "The worker reported a failing verdict. Review its findings before choosing what to change.";
            let stage = &mut run.stages[1];
            stage.status = StageStatus::WaitingHuman;
            stage.attempt = 1;
            stage.error = Some(reason.into());
            stage.artifact = "## Security intake\n\n**Blocked:** the findings page was not shared.\n\n| Finding | Fixed in |\n|---|---|\n| CVE-2026-0001 `example-lib` | 2.1.8 |\n\nSECURITY_VERDICT: FAIL".into();
            run.status = RunStatus::NeedsHuman;
            run.error = None;
            run.branch = None;
            run.review_checkpoint = None;
            run.pending_gate = Some(crate::factory::orchestrator::HumanGate {
                capability: Capability::Secure,
                reason: reason.into(),
                requested_at: now,
                resolved_at: None,
                approved: None,
                note: None,
            });
        }
        self.factory.store.record_audit(
            AuditActor::System,
            "sample_checkpoint",
            "Sample fixture: Evaluate interrupted. No real operation ran.",
            Some(run.id.clone()),
            Some(task.id.clone()),
            Some(Capability::Evaluate),
        );
        self.factory.desk.select_linked_task(&task.id);
        self.factory.desk.detail_open = view != "narrow-list";
        self.factory.selected_run = Some(run.id.clone());
        self.factory.store.runs.push(run);
        self.factory.store.intents.push(task);
        if matches!(view, "chat" | "long-request") {
            self.open_factory_chat();
            if view == "chat" {
                self.factory_query("What’s blocked?");
            }
        }
    }
}
