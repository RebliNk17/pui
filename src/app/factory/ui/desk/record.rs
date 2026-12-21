//! Read-only presentation of the selected run. Archived receipts never feed the current score.
use super::*;
use crate::factory::assurance::EvidencePack;

fn reveal(ui: &egui::Ui, id: &str) {
    ui.data_mut(|m| m.insert_temp(egui::Id::new(("desk-reveal-evidence", id)), true));
}
fn card(ui: &egui::Ui) -> egui::Frame {
    let c = theme::palette(ui.ctx());
    egui::Frame::new()
        .fill(c.surface)
        .stroke(Stroke::new(1., c.border))
        .corner_radius(8)
        .inner_margin(12)
}
fn section(ui: &mut egui::Ui, name: &str, meta: impl Into<String>) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(name);
        ui.label(theme::caption(ui, meta));
    });
}
impl Pui {
    pub(super) fn desk_actions(
        &mut self,
        ui: &mut egui::Ui,
        task: &Intent,
        run: Option<&FactoryRun>,
        state: TaskState,
    ) {
        let c = theme::palette(ui.ctx());
        let tone = rail::tone(state, c);
        if let Some(r) = run
            && r.status == RunStatus::NeedsHuman
            && !r.unresolved_worker
        {
            self.render_escalation_card(ui, r);
            if let Some(err) = &r.error {
                ui.colored_label(c.red, err);
            }
            return;
        }
        let cap = run
            .and_then(FactoryRun::current_capability)
            .map_or("Step", Capability::label);
        let unresolved = run.is_some_and(|r| r.unresolved_worker);
        let action = board::intent_action(task, self.factory.admissions.contains_key(&task.id));
        let (title, info) = if unresolved {
            (
                "Unresolved worker — no replay".into(),
                "Verify that the old worker has exited before releasing its lane. No work is replayed.",
            )
        } else if task.waiting_on_tasks() {
            (
                "Waiting on a linked task".into(),
                "All incoming milestones must be met before this task can start.",
            )
        } else {
            match state {
                TaskState::Interrupted => (
                    format!("{cap} was interrupted"),
                    "Review the saved checkpoint before resuming unfinished work.",
                ),
                TaskState::Blocked => (
                    "Recovery needs review".into(),
                    "Inspect the recorded evidence. Starting a new run is not a resume.",
                ),
                TaskState::Running => (
                    format!("{cap} is running"),
                    "Expand the current step to inspect its worker and recorded output.",
                ),
                TaskState::Shipped => (
                    "Task completed".into(),
                    "Open the saved checks and run history for this task.",
                ),
                TaskState::Cancelled => (
                    "Run stopped".into(),
                    "The run record is retained. Running again starts new work.",
                ),
                TaskState::Failed => (
                    "Run failed".into(),
                    "Inspect the failure before starting a new run.",
                ),
                TaskState::Draft => (
                    "Draft task".into(),
                    "Review the original request before starting work.",
                ),
                TaskState::Queued if action == IntentAction::WaitingForLane => {
                    ("Waiting for a lane".into(), "Starts when a lane is free.")
                }
                TaskState::Queued => ("Ready to start".into(), "This task has not started."),
                TaskState::NeedsHuman => (
                    "Review needed".into(),
                    "No matching run record; approvals are unavailable.",
                ),
            }
        };
        card(ui)
            .stroke(Stroke::new(1., tone.gamma_multiply(0.48)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
                    rail::status_icon(ui, r, state, tone, false);
                    ui.label(RichText::new(title).size(15.).strong());
                });
                ui.label(theme::small(ui, info));
                if let Some(e) = run.and_then(|r| r.error.as_ref()) {
                    ui.colored_label(tone, e);
                }
                ui.horizontal_wrapped(|ui| {
                    if unresolved
                        && let Some(r) = run
                        && action_pill(ui, "Review worker exit…", tone, true, !self.demo).clicked()
                    {
                        request_confirm(
                            ui.ctx(),
                            FactoryConfirm::ResolveWorker {
                                run_id: r.id.clone(),
                                task_id: task.id.clone(),
                            },
                        );
                    }
                    if state == TaskState::Interrupted
                        && !unresolved
                        && let Some(r) = run
                        && r.review_checkpoint
                            .as_ref()
                            .is_some_and(|cp| cp.interrupted)
                    {
                        let enabled = !self.demo
                            && r.recovery_attempts
                                < self.factory.store.policy.recovery_retry_limit.clamp(1, 3);
                        if action_pill(ui, "Resume review", tone, true, enabled)
                            .on_disabled_hover_text(if self.demo {
                                "Sample checkpoint only; no worker can be restarted."
                            } else {
                                "The configured retry limit has been reached."
                            })
                            .clicked()
                        {
                            self.resume_factory_review(&r.id);
                        }
                    }
                    if let Some(r) = run
                        && action_pill(
                            ui,
                            if state == TaskState::Interrupted {
                                "View checkpoint"
                            } else {
                                "View evidence"
                            },
                            c.muted,
                            false,
                            true,
                        )
                        .clicked()
                    {
                        reveal(ui, &r.id);
                    }
                    if !unresolved
                        && !task.waiting_on_tasks()
                        && matches!(action, IntentAction::Retry | IntentAction::Launch)
                    {
                        let retry = action == IntentAction::Retry;
                        if action_pill(
                            ui,
                            if retry { "Run again" } else { "Start task" },
                            c.accent,
                            !retry,
                            !self.demo,
                        )
                        .on_hover_text(if retry {
                            "Start a new run from the beginning; do not resume this attempt."
                        } else {
                            "Request fresh admission for this task."
                        })
                        .on_disabled_hover_text("Sample workspace; no work can be launched.")
                        .clicked()
                        {
                            self.launch_factory_intent_from_ui(&task.id);
                        }
                    }
                    if let Some(r) = run
                        && r.status == RunStatus::Running
                        && ui.button("Cancel run…").clicked()
                    {
                        request_confirm(
                            ui.ctx(),
                            FactoryConfirm::CancelRun {
                                id: r.id.clone(),
                                title: r.intent_title.clone(),
                            },
                        );
                    }
                });
            });
    }
    pub(super) fn desk_run_record(&mut self, ui: &mut egui::Ui, r: &FactoryRun, task: &Intent) {
        ui.push_id(&r.id, |ui| {
            if ui.available_width() >= 625. {
                let width = ui.available_width();
                let side = (width * 0.34).clamp(185., 350.);
                let gap = ui.spacing().item_spacing.x;
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(width - side - gap, 0.),
                        Layout::top_down(Align::Min),
                        |ui| self.desk_steps(ui, r),
                    );
                    ui.allocate_ui_with_layout(
                        Vec2::new(side, 0.),
                        Layout::top_down(Align::Min),
                        |ui| self.desk_aside(ui, r, task),
                    );
                });
            } else {
                self.desk_steps(ui, r);
                self.desk_aside(ui, r, task);
            }
            ui.add_space(5.);
            ui.separator();
            let show = ui.data_mut(|d| {
                d.remove_temp::<bool>(egui::Id::new(("desk-reveal-evidence", &r.id)))
            });
            let fold = egui::CollapsingHeader::new("Checks & evidence")
                .open(show)
                .show(ui, |ui| {
                    let host = if self.factory.pending_host_runs.contains(&r.id) {
                        "Host operation in flight"
                    } else if self.factory_host_consent_pending(&r.id) {
                        "Awaiting exact host-action approval"
                    } else {
                        "No active host operation recorded in this session"
                    };
                    ui.label(format!("Run: {}", r.id));
                    ui.label(format!(
                        "Branch: {}",
                        r.branch.as_deref().unwrap_or("Not recorded")
                    ));
                    ui.label(host);
                    if let Some(cp) = &r.review_checkpoint {
                        ui.strong(format!(
                            "Saved review checkpoint · step {} · attempt {}",
                            cp.stage + 1,
                            cp.attempt
                        ));
                        ui.label(format!("Worker: {} · {}", cp.worker, cp.model));
                        ui.monospace(format!(
                            "Checkpoint base {}\nCheckpoint tree {}",
                            cp.head, cp.tree
                        ));
                        if !cp.receipt.is_empty() {
                            ui.monospace(format!("Recorded receipt: {}", cp.receipt));
                        }
                    } else {
                        ui.label("No review checkpoint recorded.");
                    }
                    evidence(ui, &r.evidence);
                    historical(ui, r);
                    if let Some(pr) = &r.pr_url {
                        ui.hyperlink_to("View PR", pr);
                    }
                });
            if show == Some(true) {
                fold.header_response.scroll_to_me(Some(Align::Min));
            }
        });
    }
    fn desk_steps(&mut self, ui: &mut egui::Ui, r: &FactoryRun) {
        let c = theme::palette(ui.ctx());
        section(
            ui,
            "Run steps",
            format!(
                "{} / {} COMPLETE",
                r.stages
                    .iter()
                    .filter(|s| s.status == StageStatus::Passed)
                    .count(),
                r.stages.len()
            ),
        );
        card(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.;
            for (idx, s) in r.stages.iter().enumerate() {
                let status = if idx == r.current_stage_idx && r.review_required {
                    "Review needed"
                } else if idx == r.current_stage_idx
                    && r.review_checkpoint
                        .as_ref()
                        .is_some_and(|cp| cp.interrupted)
                {
                    "Interrupted"
                } else {
                    s.status.label()
                };
                let mut label = egui::text::LayoutJob::default();
                let hue = match status {
                    "Interrupted" | "Failed" => c.red,
                    "Review needed" | "Awaiting human" => c.amber,
                    "Passed" => c.green,
                    "Running" => c.blue,
                    _ => c.muted,
                };
                for (text, font, color) in [
                    (
                        format!("{:02}   ", idx + 1),
                        FontId::monospace(11.),
                        c.muted,
                    ),
                    (
                        s.capability.label().to_owned(),
                        FontId::proportional(14.),
                        c.text,
                    ),
                    (format!("   ·   {status}"), FontId::proportional(12.), hue),
                ] {
                    label.append(
                        &text,
                        0.,
                        egui::TextFormat {
                            font_id: font,
                            color,
                            ..Default::default()
                        },
                    );
                }
                egui::CollapsingHeader::new(label)
                    .id_salt(("step", idx))
                    .default_open(
                        idx == r.current_stage_idx
                            && s.agent_id.is_some()
                            && r.status == RunStatus::Running,
                    )
                    .show(ui, |ui| {
                        if s.attempt > 0 {
                            ui.label(theme::small(
                                ui,
                                format!("Attempt {} · ${:.2}", s.attempt, s.cost_usd),
                            ));
                        }
                        if let Some(error) = &s.error {
                            ui.colored_label(c.red, error);
                        }
                        if !s.summary.trim().is_empty() && s.error.as_ref() != Some(&s.summary) {
                            ui.label(&s.summary);
                        } else if s.status == StageStatus::Pending && s.attempt == 0 {
                            ui.label(theme::small(ui, "Not started. No worker output yet."));
                        }
                        let owner = agents::FactoryWorkerOwner::Stage {
                            run_id: r.id.clone(),
                            stage_idx: idx,
                        };
                        if let Some(aid) = &s.agent_id
                            && self.owns_factory_worker(aid, &owner)
                            && action_pill(ui, "Inspect worker", c.blue, false, true).clicked()
                        {
                            self.open_factory_inspector(owner, aid.clone());
                        }
                        self.stage_conversations(ui, r, idx);
                        if s.agent_id.is_none() && s.attempt > 0 {
                            ui.label(theme::small(ui, "No current worker identity recorded."));
                        }
                        if !s.artifact.trim().is_empty() {
                            ui.collapsing("Saved stage output", |ui| {
                                ui.add(egui::Label::new(&s.artifact).wrap().selectable(true));
                            });
                        }
                    });
                if idx + 1 < r.stages.len() {
                    ui.separator();
                }
            }
        });
        ui.label(theme::small(
            ui,
            "Expand a step to inspect attempts, workers and saved output.",
        ));
    }
    fn desk_aside(&mut self, ui: &mut egui::Ui, r: &FactoryRun, t: &Intent) {
        card(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.task_links(ui, t);
        });
        ui.add_space(7.);
        section(ui, "Recovery", "POLICY");
        card(ui).show(ui, |ui| {
            let p = &self.factory.store.policy;
            ui.set_width(ui.available_width());
            for (k, v) in [
                (
                    "Worker restart",
                    if p.auto_restart_readonly_worker {
                        "Automatic"
                    } else {
                        "Manual"
                    },
                ),
                (
                    "App relaunch",
                    if p.recover_on_relaunch {
                        "Resume if safe"
                    } else {
                        "Wait for review"
                    },
                ),
            ] {
                ui.label(theme::small(ui, format!("{k}: {v}")));
            }
            ui.label(theme::small(
                ui,
                format!(
                    "Retries used: {} / {}",
                    r.recovery_attempts,
                    p.recovery_retry_limit.clamp(1, 3)
                ),
            ));
            if ui.link("Recovery settings").clicked() {
                self.factory.tab = FactoryTab::Governance;
            }
        });
        ui.add_space(6.);
        let passed = AssuranceDimension::ALL
            .iter()
            .filter(|d| r.evidence.scorecard.get(**d).status == GateStatus::Pass)
            .count();
        section(ui, "Assurance", format!("{passed} / 5 PASS"));
        let c = theme::palette(ui.ctx());
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.), Sense::hover());
        for (i, d) in AssuranceDimension::ALL.iter().enumerate() {
            let width = (rect.width() - 12.) / 5.;
            let start = rect.min + egui::vec2(i as f32 * (width + 3.), 0.);
            let status = r.evidence.scorecard.get(*d).status;
            ui.painter().rect_filled(
                egui::Rect::from_min_size(start, Vec2::new(width, 5.)),
                2.,
                if status == GateStatus::Pending {
                    c.border
                } else {
                    gate_color(status, c)
                },
            );
        }
        if ui.link("See scorecard").clicked() {
            reveal(ui, &r.id);
        }
    }
}
pub(super) fn historical(ui: &mut egui::Ui, r: &FactoryRun) {
    for (i, old) in r.evidence_history.iter().enumerate().rev() {
        ui.push_id(i,|ui|ui.collapsing(format!("Archived evidence · step {} · attempt {}",old.stage+1,old.attempt),|ui|{ui.label("Historical record only. These receipts do not verify the current candidate.");evidence(ui,&old.evidence);}));
    }
}
pub(super) fn evidence(ui: &mut egui::Ui, e: &EvidencePack) {
    let c = theme::palette(ui.ctx());
    if let Some((head, tree)) = &e.git_candidate {
        ui.label("Recorded check candidate · not release consent");
        ui.monospace(format!("Base {head}\nTree {tree}"));
    } else {
        ui.label("No verified Git candidate recorded.");
    }
    ui.strong("Assurance scorecard");
    for d in AssuranceDimension::ALL {
        let s = e.scorecard.get(d);
        ui.horizontal_wrapped(|ui| {
            ui.strong(d.label());
            status_pill(ui, s.status.label(), gate_color(s.status, c));
            ui.label(&s.summary);
        });
    }
    if let Some(note) = &e.scorecard.override_note {
        ui.label(format!("Audited override: {note}"));
    }
    ui.strong("Check receipts & findings");
    match &e.frozen_checks {
        None => {
            ui.label(theme::small(
                ui,
                "No host-verified check manifest recorded.",
            ));
        }
        Some(checks) => {
            ui.label(theme::small(
                ui,
                format!("Frozen host manifest: {} check(s)", checks.len()),
            ));
        }
    }
    if e.checks.is_empty() {
        ui.label("No completed check receipts recorded.");
    }
    for chk in &e.checks {
        ui.collapsing(
            format!(
                "{} · {} · {} ms",
                chk.id,
                if chk.passed { "PASS" } else { "FAIL" },
                chk.duration_ms
            ),
            |ui| {
                ui.monospace(&chk.command);
                ui.label(format!(
                    "Exit {} · recorded {}",
                    chk.exit_code,
                    crate::transcript::time_label(
                        (chk.ran_at.saturating_mul(1000))
                            .try_into()
                            .unwrap_or(i64::MAX)
                    )
                ));
                ui.add(
                    egui::Label::new(&chk.output_excerpt)
                        .wrap()
                        .selectable(true),
                );
            },
        );
    }
    for f in &e.findings {
        ui.label(format!("{} · {}", f.severity.label(), f.message));
    }
    if e.findings.is_empty() {
        ui.label(theme::small(ui, "No findings recorded."));
    }
    for (k, v) in [
        ("Evaluator summary", &e.evaluator_summary),
        ("Security summary", &e.security_summary),
    ] {
        if let Some(v) = v {
            ui.collapsing(k, |ui| {
                ui.label(v);
            });
        }
    }
}
