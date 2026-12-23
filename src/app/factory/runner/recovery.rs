//! Recover *only* the RPC review following completed verification. Revalidating a
//! candidate is not permission to re-execute checks, Build, Release or Operate.
use super::*;
use crate::factory::orchestrator::ReviewCheckpoint;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum RecoveryMode {
    Reattach,
    WorkerExit,
    Relaunch,
    Manual,
}

fn digest(value: &impl serde::Serialize) -> Option<String> {
    Some(crate::hex::lower(Sha256::digest(
        serde_json::to_vec(value).ok()?,
    )))
}
fn receipts(run: &FactoryRun) -> Option<String> {
    let manifest = run.evidence.frozen_checks.as_ref()?;
    if manifest.len() != run.evidence.checks.len()
        || !manifest
            .iter()
            .zip(&run.evidence.checks)
            .all(|((id, cmd), receipt)| {
                receipt.id == *id
                    && receipt.command == *cmd
                    && receipt.exit_code == 0
                    && receipt.passed
            })
    {
        return None;
    }
    digest(&(
        manifest,
        &run.evidence.git_candidate,
        &run.evidence.checks,
        &run.evidence.diff,
        &run.evidence.findings,
    ))
}
fn brief(intent: &Intent) -> Option<String> {
    let mut copy = intent.clone();
    copy.status = IntentStatus::Draft;
    copy.updated_at = 0;
    digest(&copy)
}
fn valid_stage(run: &FactoryRun, cp: &ReviewCheckpoint) -> bool {
    run.current_stage_idx == cp.stage
        && run.stages.get(cp.stage).is_some_and(|s| {
            matches!(s.capability, Capability::Evaluate | Capability::Secure)
                && s.agent_id.as_ref() == Some(&cp.worker)
                && s.attempt == cp.attempt
        })
        && run.pending_gate.is_none()
}
pub(super) fn old_process_gone(pid: Option<u32>) -> bool {
    #[cfg(unix)]
    {
        let Some(pid) = pid.and_then(|n| i32::try_from(n).ok()).filter(|n| *n > 1) else {
            return false;
        };
        // Signal 0 does not kill or otherwise change a process. EPERM/unknown is *not* death.
        unsafe {
            libc::kill(pid, 0) == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}
pub(super) fn verify_checkpoint(
    repo: &Path,
    root: &Path,
    branch: &str,
    cp: &ReviewCheckpoint,
) -> Result<Candidate, String> {
    let lane = Lane::inspect(repo, root, branch)?;
    if lane.head != cp.head {
        return Err("Factory review base HEAD changed.".into());
    }
    let c = Candidate::capture(&lane)?;
    if c.tree != cp.tree || c.fingerprint != cp.fingerprint || c.index_identity() != cp.index {
        return Err("The Factory candidate or index changed. Start a new reviewed run.".into());
    }
    Ok(c)
}
impl Pui {
    pub(in crate::app) fn factory_clean_settled_worker(&self) -> bool {
        self.agents.nodes.get(&self.agents.active).is_some_and(|n| {
            n.factory_owner.is_some() && n.settled && !n.stopped && n.failure.is_none()
        })
    }
    pub(in crate::app) fn observe_review_exit(&mut self) {
        let aid = &self.agents.active;
        if self
            .agents
            .nodes
            .get(aid)
            .is_some_and(|n| n.factory_owner.is_some() && !n.settled && !n.stopped)
        {
            self.factory.review_transport_lost.insert(aid.clone());
        }
    }
    pub(in crate::app) fn observe_review_meter(&mut self, record: &Value) {
        let aid = &self.agents.active;
        let Some(FactoryWorkerOwner::Stage { run_id, stage_idx }) = self
            .agents
            .nodes
            .get(aid)
            .and_then(|n| n.factory_owner.as_ref())
        else {
            return;
        };
        let ended = match record["type"].as_str() {
            Some("agent_start" | "message_start" | "message_update") => false,
            Some("agent_end") => {
                let Some(messages) = record["messages"].as_array() else {
                    return;
                };
                let mut seen = false;
                let mut total = 0.;
                for m in messages.iter().filter(|m| m["role"] == "assistant") {
                    let Some(cost) = m["usage"]["cost"]["total"]
                        .as_f64()
                        .filter(|v| v.is_finite() && *v >= 0.)
                    else {
                        return;
                    };
                    seen = true;
                    total += cost;
                }
                if !seen || !total.is_finite() {
                    return;
                }
                self.state.cost = self.state.cost.max(total);
                true
            }
            _ => return,
        };
        if let Some(r) = self.factory.store.runs.iter_mut().find(|r| r.id == *run_id)
            && let Some(cp) = r
                .review_checkpoint
                .as_mut()
                .filter(|cp| cp.stage == *stage_idx && cp.worker == *aid)
        {
            let changed =
                cp.usage_confirmed != ended || ended && cp.reported_cost != self.state.cost;
            cp.usage_confirmed = ended;
            if ended {
                cp.reported_cost = self.state.cost;
                let stage = &mut r.stages[*stage_idx];
                let delta = (cp.reported_cost - stage.cost_usd).max(0.);
                if delta > 0. {
                    r.total_cost_usd += delta;
                    stage.cost_usd = cp.reported_cost;
                    r.last_cost_at = Some(crate::factory::now_secs());
                }
            }
            if changed {
                self.factory.persist();
            }
        }
    }
    pub(super) fn capture_review_checkpoint(
        &mut self,
        idx: usize,
        stage: usize,
        intent: &Intent,
        aid: &str,
    ) {
        let r = &self.factory.store.runs[idx];
        let mut cp = None;
        if matches!(
            r.stages[stage].capability,
            Capability::Evaluate | Capability::Secure
        ) && let Some(ctx) = self.agents.factory_runs.get(&r.id)
            && let Some(c) = &ctx.candidate
            && r.evidence.git_candidate.as_ref() == Some(&(c.lane.head.clone(), c.tree.clone()))
            && r.evidence.checks.iter().all(|e| e.passed)
            && let (Some(receipt), Some(brief), Some(model), Ok(permission)) = (
                receipts(r),
                brief(intent),
                self.agents.nodes.get(aid).and_then(|n| n.model.clone()),
                self.factory_permission(ctx),
            )
        {
            let state = if ctx.source == self.agents.active {
                Some(&self.state)
            } else {
                self.agents.parked.get(&ctx.source).map(|c| &c.state)
            };
            cp = Some(ReviewCheckpoint {
                stage,
                attempt: r.stages[stage].attempt,
                worker: aid.into(),
                model,
                permission_ceiling: permission.rank(),
                usage_confirmed: false,
                reported_cost: 0.,
                source_session: state.and_then(|s| s.session_file.as_ref().map(PathBuf::from)),
                source_session_id: state.and_then(|s| s.session_id.clone()),
                worker_pid: None,
                head: c.lane.head.clone(),
                tree: c.tree.clone(),
                fingerprint: c.fingerprint.clone(),
                index: c.index_identity().into(),
                receipt,
                brief,
                interrupted: false,
            });
        }
        self.factory.store.runs[idx].review_checkpoint = cp;
    }
    pub(super) fn observe_review_worker_pid(&mut self, id: &str, aid: &str) {
        let Some(cp) = self
            .factory
            .store
            .runs
            .iter_mut()
            .find(|r| r.id == id)
            .and_then(|r| r.review_checkpoint.as_mut())
        else {
            return;
        };
        if cp.worker != aid || cp.worker_pid.is_some() {
            return;
        }
        if let Some(pid) = self
            .agents
            .parked
            .get(aid)
            .and_then(|c| c.client.as_ref())
            .and_then(|c| c.local_pid())
        {
            cp.worker_pid = Some(pid);
            self.factory.persist()
        }
    }
    pub(super) fn review_worker_is_gone(&self, id: &str, aid: &str) -> bool {
        let Some(r) = self.factory.store.runs.iter().find(|r| r.id == id) else {
            return false;
        };
        let Some(cp) = &r.review_checkpoint else {
            return false;
        };
        if !valid_stage(r, cp) || cp.worker != aid {
            return false;
        }
        let owner = FactoryWorkerOwner::Stage {
            run_id: id.into(),
            stage_idx: cp.stage,
        };
        self.owns_factory_worker(aid, &owner)
            && self.agents.nodes.get(aid).is_some_and(|n| {
                n.access == "read-only"
                    && !n.stopped
                    && n.settled
                    && n.failure.is_some()
                    && n.children.is_empty()
            })
            && self
                .agents
                .parked
                .get(aid)
                .is_some_and(|c| !c.connected && c.client.is_none())
            && old_process_gone(cp.worker_pid)
    }
    pub(super) fn same_live_reviewer(&self, id: &str, cp: &ReviewCheckpoint) -> bool {
        let owner = FactoryWorkerOwner::Stage {
            run_id: id.into(),
            stage_idx: cp.stage,
        };
        let Some(pid) = cp.worker_pid else {
            return false;
        };
        self.owns_factory_worker(&cp.worker, &owner)
            && self.agents.nodes.get(&cp.worker).is_some_and(|n| {
                n.access == "read-only"
                    && n.model.as_deref() == Some(&cp.model)
                    && !n.stopped
                    && !n.settled
                    && n.failure.is_none()
                    && n.parent.as_ref().is_some_and(|p| {
                        cp.source_session
                            .as_deref()
                            .is_some_and(|s| self.factory_originates_from(p, s))
                    })
            })
            && self.agents.parked.get(&cp.worker).is_some_and(|c| {
                c.connected && c.client.as_ref().and_then(rpc::Client::local_pid) == Some(pid)
            })
    }
    pub(super) fn block_lost_worker(&mut self, id: &str, reason: &str) {
        if let Some(r) = self.factory.store.runs.iter_mut().find(|r| r.id == id) {
            let active_worker = r
                .stages
                .get(r.current_stage_idx)
                .is_some_and(|s| s.agent_id.is_some() && s.status == StageStatus::Running);
            r.unresolved_worker = active_worker
                && !old_process_gone(r.review_checkpoint.as_ref().and_then(|cp| cp.worker_pid));
        }
        self.interrupt_factory_run(id, reason);
    }
    pub(super) fn hold_eligible_review(&mut self, id: &str) -> bool {
        let Some(cp) = self
            .factory
            .store
            .runs
            .iter()
            .find(|r| r.id == id && r.status == RunStatus::Running)
            .and_then(|r| r.review_checkpoint.clone())
        else {
            return false;
        };
        match self.recovery_guard(id,&cp,RecoveryMode::Manual){Ok(())=>self.record_interruption(id,"Worker interrupted. A saved read-only checkpoint is available for review; no commands were replayed.",true),Err(e)=>self.block_lost_worker(id,&e)}
        true
    }
    /// Reuse the live launch context when possible. After a relaunch/manual hold,
    /// require a connected local source session with matching identity and model;
    /// a persisted ID/path is not authority. Never borrow the foreground chat.
    fn recovery_context(
        &self,
        id: &str,
        cp: &ReviewCheckpoint,
    ) -> Result<agents::FactoryLaunchContext, String> {
        if let Some(ctx) = self.agents.factory_runs.get(id) {
            let mode = self.factory_permission(ctx)?;
            if mode.rank() > cp.permission_ceiling
                || ctx.recovery_model() != Some(cp.model.as_str())
                || cp
                    .source_session
                    .as_deref()
                    .is_some_and(|s| !self.factory_originates_from(&ctx.source, s))
                || ctx.pending_host_consent.is_some()
                || ctx.release_plan.is_some()
            {
                return Err("Launch permissions changed, or a host decision is pending.".into());
            }
            return Ok(ctx.clone());
        }
        let session = cp
            .source_session
            .as_deref()
            .filter(|p| p.is_absolute())
            .ok_or("Original source session is unavailable. No recovery authority.")?;
        let ids: Vec<_> = self
            .agents
            .nodes
            .keys()
            .filter(|id| self.factory_originates_from(id, session))
            .collect();
        if ids.len() != 1 {
            return Err(
                "Reopen the exact originating local chat as its owner before resuming.".into(),
            );
        }
        let ctx = self.factory_launch_context(ids[0])?;
        let mode = self.factory_permission(&ctx)?;
        let s = if ids[0] == &self.agents.active {
            &self.state
        } else {
            &self.agents.parked[ids[0]].state
        };
        if cp.source_session_id.as_deref().is_none_or(str::is_empty)
            || s.session_id != cp.source_session_id
            || format!("{}/{}", s.provider, s.model) != cp.model
            || mode.rank() > cp.permission_ceiling
        {
            return Err("Origin model or permissions changed; no worker was restarted.".into());
        }
        Ok(ctx)
    }
    fn recovery_guard(
        &self,
        id: &str,
        cp: &ReviewCheckpoint,
        mode: RecoveryMode,
    ) -> Result<(), String> {
        if self.demo || self.factory.storage_blocked().is_some() {
            return Err("Recovery unavailable in this workspace.".into());
        }
        let r = self
            .factory
            .store
            .runs
            .iter()
            .find(|r| r.id == id)
            .ok_or("Run not found")?;
        let intent = self
            .factory
            .store
            .intents
            .iter()
            .find(|i| i.id == r.intent_id && i.active_run_id.as_deref() == Some(id))
            .ok_or("This is no longer the task's selected run.")?;
        if !valid_stage(r, cp)
            || r.review_checkpoint.as_ref() != Some(cp)
            || !matches!(r.status, RunStatus::Running | RunStatus::Failed)
            || mode != RecoveryMode::Reattach
                && r.recovery_attempts >= self.factory.store.policy.recovery_retry_limit.clamp(1, 3)
        {
            return Err("Missing/stale checkpoint, or read-only retry limit reached.".into());
        }
        if mode == RecoveryMode::WorkerExit
            && !self.factory.store.policy.auto_restart_readonly_worker
            || mode == RecoveryMode::Relaunch && !self.factory.store.policy.recover_on_relaunch
        {
            return Err("Automatic review recovery is disabled.".into());
        }
        let daily = telemetry::compute_metrics(
            &self.factory.store.intents,
            &self.factory.store.runs,
            crate::factory::now_secs(),
        )
        .today_spend_usd;
        if r.total_cost_usd >= intent.budget_usd
            || daily >= self.factory.store.policy.daily_budget_usd
        {
            return Err("Factory review cannot resume beyond the current spending limits.".into());
        }
        if !self
            .factory
            .store
            .policy
            .allows_stage(r.stages[cp.stage].capability)
            || !r.evidence.checks.iter().all(|e| e.passed)
            || r.evidence.git_candidate.as_ref() != Some(&(cp.head.clone(), cp.tree.clone()))
            || receipts(r).as_deref() != Some(&cp.receipt)
            || brief(intent).as_deref() != Some(&cp.brief)
        {
            return Err("Review input, permissions or frozen check receipts changed.".into());
        }
        if mode == RecoveryMode::Reattach {
            return self
                .same_live_reviewer(id, cp)
                .then_some(())
                .ok_or_else(|| "The original owned review transport is no longer live.".into());
        }
        if !cp.usage_confirmed || !cp.reported_cost.is_finite() || cp.reported_cost < 0. {
            return Err("Final usage for the interrupted worker is unknown. Review the cost before starting fresh work.".into());
        }
        if !old_process_gone(cp.worker_pid) {
            return Err("Previous worker exit cannot be established. Nothing was replayed.".into());
        }
        if self.agents.nodes.contains_key(&cp.worker) && !self.review_worker_is_gone(id, &cp.worker)
        {
            return Err("Previous worker identity is live, stale or uncertain.".into());
        }
        Ok(())
    }
    pub(super) fn try_review_recovery(&mut self, id: &str, mode: RecoveryMode) -> bool {
        if self.factory.pending_host_runs.contains(id) {
            return false;
        }
        let Some(idx) = self.factory.store.runs.iter().position(|r| r.id == id) else {
            return false;
        };
        let Some(cp) = self.factory.store.runs[idx].review_checkpoint.clone() else {
            return false;
        };
        if mode == RecoveryMode::Relaunch
            && self.factory.store.runs[idx].status != RunStatus::Running
        {
            return false;
        }
        if mode == RecoveryMode::Manual && !cp.interrupted {
            return false;
        }
        let mode = if mode == RecoveryMode::Relaunch && self.same_live_reviewer(id, &cp) {
            RecoveryMode::Reattach
        } else {
            mode
        };
        let ctx = match self
            .recovery_guard(id, &cp, mode)
            .and_then(|_| self.recovery_context(id, &cp))
        {
            Ok(ctx) => ctx,
            Err(_)
                if mode == RecoveryMode::Relaunch
                    && self
                        .factory
                        .loaded_at
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(45)) =>
            {
                // The originating chat is still reconnecting; refusing now is final.
                self.ctx.request_repaint_after(Duration::from_secs(1));
                return true;
            }
            // Not back in time: leave the checkpoint for a manual resume.
            Err(_) if mode == RecoveryMode::Relaunch => return false,
            Err(e) => {
                self.block_lost_worker(id, &e);
                self.factory.error = Some(e);
                return true;
            }
        };
        if mode == RecoveryMode::Manual
            && self.factory.active_lanes_count()
                >= self.factory.store.policy.max_concurrent_lanes.clamp(1, 6)
        {
            self.factory.error = Some("No free lane for manual review recovery.".into());
            return true;
        }
        let r = &self.factory.store.runs[idx];
        let (Some(root), Some(branch)) = (r.worktree.clone(), r.branch.clone()) else {
            self.interrupt_factory_run(id, "The saved review has no Factory worktree or branch.");
            return true;
        };
        let repo = r.repo.clone();
        if ctx.candidate.is_none() {
            let expected = factory_lane_base(self.factory.store_dir.as_deref())
                .join(format!("factory-{}", r.id));
            if !r.id.strip_prefix("run-").is_some_and(|suffix| {
                suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_hexdigit())
            }) || std::fs::canonicalize(&expected).ok().as_ref() != Some(&root)
            {
                self.interrupt_factory_run(
                    id,
                    "Saved worktree identity is outside this Factory run's reserved location.",
                );
                return true;
            }
        }
        self.agents.factory_runs.insert(id.into(), ctx);
        self.factory.store.runs[idx].status = RunStatus::Running;
        // A disk image taken during asynchronous revalidation must still identify the
        // old review, not authorize a second worker. Final dispatch spends the retry first.
        self.factory.persist();
        if self.factory.storage_blocked().is_some() {
            return true;
        }
        let stage = cp.stage;
        self.start_factory_inspection(idx, stage, move |run_id| HostJobResult::RecheckReview {
            run_id,
            stage_idx: stage,
            result: verify_checkpoint(&repo, &root, &branch, &cp),
            checkpoint: Box::new(cp),
            mode,
        });
        true
    }
    pub(super) fn finish_review_recovery(
        &mut self,
        id: &str,
        cp: ReviewCheckpoint,
        mode: RecoveryMode,
        result: Result<Candidate, String>,
    ) {
        let decision = result.and_then(|candidate| {
            if candidate.tree != cp.tree
                || candidate.lane.head != cp.head
                || candidate.index_identity() != cp.index
                || candidate.fingerprint != cp.fingerprint
            {
                return Err("Recovery result does not match the saved review checkpoint.".into());
            }
            self.recovery_guard(id, &cp, mode)?;
            let mut context = self.recovery_context(id, &cp)?;
            if context
                .lane
                .as_ref()
                .is_some_and(|lane| lane != &candidate.lane)
                || context
                    .candidate
                    .as_ref()
                    .is_some_and(|expected| expected != &candidate)
            {
                return Err("Revalidated review belongs to a different live Factory lane.".into());
            }
            context.pending_host_consent = None;
            context.release_plan = None;
            context.lane = Some(candidate.lane.clone());
            context.candidate = Some(candidate);
            Ok(context)
        });
        let context = match decision {
            Ok(c) => c,
            Err(e) => {
                self.block_lost_worker(id, &format!("Recovery refused: {e}"));
                return;
            }
        };
        let idx = self
            .factory
            .store
            .runs
            .iter()
            .position(|r| r.id == id)
            .unwrap();
        if mode == RecoveryMode::Reattach {
            self.agents.factory_runs.insert(id.into(), context);
            let r = &mut self.factory.store.runs[idx];
            r.stages[cp.stage].summary = "Reattached to the original review worker.".into();
            self.factory.store.record_audit(AuditActor::System,"worker_reattached","Verified the existing review transport and candidate. No new attempt or prompt was sent.",Some(id.into()),Some(self.factory.store.runs[idx].intent_id.clone()),None);
            self.factory.persist();
            return;
        }
        let r = &mut self.factory.store.runs[idx];
        r.recovery_attempts = r.recovery_attempts.saturating_add(1);
        r.finished_at = None;
        r.review_required = false;
        r.unresolved_worker = false;
        r.stages[cp.stage].cost_usd = 0.;
        r.error = None;
        r.review_checkpoint = None;
        r.stages[cp.stage].error = None;
        r.stages[cp.stage].finished_at = None;
        r.stages[cp.stage].agent_id = None;
        let iid = r.intent_id.clone();
        let cap = r.stages[cp.stage].capability;
        let attempt = r.recovery_attempts;
        self.agents.factory_runs.insert(id.into(), context);
        self.factory
            .store
            .intents
            .iter_mut()
            .find(|i| i.id == iid)
            .unwrap()
            .status = IntentStatus::Running;
        self.factory.store.record_audit(AuditActor::System,"worker_recovery",format!("Read-only recovery {attempt}: restarting {} against its verified checkpoint. No checks or release actions replayed.",cap.label()),Some(id.into()),Some(iid),Some(cap));
        self.factory.persist();
        if self.factory.storage_blocked().is_none() {
            self.launch_capability_agent(id, cp.stage);
            self.factory.persist()
        }
    }
    pub(in crate::app::factory) fn resume_factory_review(&mut self, id: &str) {
        if !self.try_review_recovery(id, RecoveryMode::Manual) {
            self.factory.error =
                Some("There is no eligible interrupted read-only review for this run.".into())
        }
    }
}
