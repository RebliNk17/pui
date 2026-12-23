//! Read-only presentation of the selected run. Archived receipts never feed the current score.
use super::*;
use crate::factory::assurance::EvidencePack;

// Match the prototype's CSS color-mix(in srgb, ...) rather than linear light.
fn tint(base: Color32, hue: Color32, amount: f32) -> Color32 {
    let channel = |a: u8, b: u8| egui::lerp(f32::from(a)..=f32::from(b), amount).round() as u8;
    Color32::from_rgb(
        channel(base.r(), hue.r()),
        channel(base.g(), hue.g()),
        channel(base.b(), hue.b()),
    )
}
fn reveal(ui: &egui::Ui, id: &str) {
    ui.data_mut(|m| m.insert_temp(egui::Id::new(("desk-reveal-evidence", id)), true));
}
pub(super) fn card(ui: &egui::Ui) -> egui::Frame {
    let c = theme::palette(ui.ctx());
    egui::Frame::new()
        .fill(c.surface)
        .stroke(Stroke::new(1., c.border))
        .corner_radius(8)
        .inner_margin(12)
}
pub(super) fn section(ui: &mut egui::Ui, name: &str, meta: impl Into<String>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 18.;
        ui.label(RichText::new(name).size(13.).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(meta.into())
                    .monospace()
                    .size(10.)
                    .color(theme::palette(ui.ctx()).muted),
            );
        });
    });
    ui.add_space(4.);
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
                    format!("{cap} needs recovery"),
                    "No worker is running. Review the saved output, fix the missing input or access, then retry. Earlier passed steps are retained when the retry starts at this step.",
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
            .fill(tint(c.bg, tone, 0.05))
            .stroke(Stroke::new(1., tint(c.border, tone, 0.32)))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    if ui.available_width() >= 420. {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.), Sense::hover());
                        ui.painter().rect_stroke(
                            rect,
                            8.,
                            Stroke::new(1., tint(c.border, tone, 0.30)),
                            egui::StrokeKind::Inside,
                        );
                        rail::status_icon(ui, rect.shrink(6.), state, tone, false);
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(title).size(16.).strong());
                        let description = run
                            .and_then(|r| r.error.as_deref())
                            .filter(|e| !e.trim().is_empty())
                            .unwrap_or(info);
                        let mut text = egui::text::LayoutJob::simple(
                            description.into(),
                            FontId::proportional(13.),
                            c.muted,
                            ui.available_width(),
                        );
                        text.wrap.max_rows = if matches!(state, TaskState::Blocked | TaskState::Failed | TaskState::Interrupted) { 6 } else { 2 };
                        ui.label(ui.fonts(|f| f.layout_job(text)));
                        if matches!(state, TaskState::Blocked | TaskState::Failed) && !unresolved && !task.waiting_on_tasks() {
                            ui.add(egui::Label::new(info).wrap());
                            if let Some(stage) = run.and_then(|r| r.stages.get(r.current_stage_idx))
                                && !stage.artifact.trim().is_empty()
                            {
                                ui.collapsing("Saved worker output", |ui| {
                                    let output = crate::factory::context::truncate_utf8(&stage.artifact, 12000);
                                    ui.add(egui::Label::new(output).wrap().selectable(true));
                                });
                            }
                        }
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            if unresolved
                                && let Some(r) = run
                                && action_pill(ui, "Review worker exit…", tone, true, !self.demo)
                                    .clicked()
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
                                        < self
                                            .factory
                                            .store
                                            .policy
                                            .recovery_retry_limit
                                            .clamp(1, 3);
                                if action_pill(
                                    ui,
                                    &format!("Resume {cap}"),
                                    c.accent,
                                    true,
                                    enabled,
                                )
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
                                let resume_step = if retry {
                                    run.and_then(|r| {
                                        let passed = r
                                            .stages
                                            .iter()
                                            .take_while(|s| s.status == StageStatus::Passed)
                                            .count();
                                        (passed > 0 && passed < r.stages.len())
                                            .then(|| (passed + 1, r.stages[passed].capability.label()))
                                    })
                                } else {
                                    None
                                };
                                let btn_label = if let Some((step_no, stage_lbl)) = resume_step {
                                    format!("Retry {stage_lbl} (step {step_no})")
                                } else if retry {
                                    "Run again".to_owned()
                                } else {
                                    "Start task".to_owned()
                                };
                                let tip = if let Some((_, stage_lbl)) = resume_step {
                                    format!("Retry from failed step ({stage_lbl}); keeps earlier passed steps and outputs.")
                                } else if retry {
                                    "Start a new run from the beginning.".to_owned()
                                } else {
                                    "Request fresh admission for this task.".to_owned()
                                };
                                if action_pill(
                                    ui,
                                    &btn_label,
                                    c.accent,
                                    !retry,
                                    !self.demo,
                                )
                                .on_hover_text(tip)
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
                });
            });
    }
    pub(super) fn desk_run_record(&mut self, ui: &mut egui::Ui, r: &FactoryRun, task: &Intent) {
        ui.push_id(&r.id, |ui| {
            if ui.available_width() >= 610. {
                let width = ui.available_width();
                let gap = (ui.ctx().screen_rect().width() * 0.02).clamp(16., 32.);
                let side = ((width - gap) / 2.75).max(190.);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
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
            ui.add_space(17.);
            let show = ui.data_mut(|d| {
                d.remove_temp::<bool>(egui::Id::new(("desk-reveal-evidence", &r.id)))
            });
            let fold = desk_fold(ui, "Checks & evidence", "checks-evidence", show, |ui| {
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
                if let Some(error) = &r.error {
                    ui.add(egui::Label::new(error).wrap().selectable(true));
                }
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
                fold.request_focus();
                fold.scroll_to_me(Some(Align::Min));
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
        card(ui).inner_margin(0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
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
                let (hue, marker) = match status {
                    "Interrupted" => (c.red, TaskState::Interrupted),
                    "Failed" => (c.red, TaskState::Failed),
                    "Review needed" => (c.amber, TaskState::Blocked),
                    "Awaiting human" => (c.amber, TaskState::NeedsHuman),
                    "Passed" => (c.green, TaskState::Shipped),
                    "Running" => (c.blue, TaskState::Running),
                    _ => (c.muted, TaskState::Queued),
                };
                let id = ui.make_persistent_id(("step", idx));
                let mut fold = egui::collapsing_header::CollapsingState::load_with_default_open(
                    ui.ctx(),
                    id,
                    idx == r.current_stage_idx
                        && s.agent_id.is_some()
                        && r.status == RunStatus::Running,
                );
                let has_output = s.agent_id.is_some()
                    || !s.artifact.trim().is_empty()
                    || !s.summary.trim().is_empty()
                    || self
                        .factory
                        .store
                        .conversations
                        .workers
                        .iter()
                        .any(|worker| worker.address.run == r.id && worker.address.stage == idx);
                let cue = if has_output {
                    if fold.is_open() {
                        "View output −"
                    } else {
                        "View output +"
                    }
                } else if s.status != StageStatus::Pending {
                    "Output unavailable"
                } else {
                    ""
                };
                let width = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 36.), Sense::hover());
                let response = ui.interact(rect, id.with("toggle"), Sense::click());
                if response.clicked() {
                    fold.toggle(ui);
                }
                let painter = ui.painter_at(rect);
                if idx == r.current_stage_idx || response.hovered() || response.has_focus() {
                    let fill = if response.hovered() {
                        c.hover
                    } else {
                        tint(c.surface, hue, 0.05)
                    };
                    painter.rect_filled(rect, 0., fill);
                    if response.has_focus() {
                        painter.rect_stroke(
                            rect,
                            0.,
                            Stroke::new(1., c.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
                let y = rect.center().y;
                painter.text(
                    egui::pos2(rect.left() + 12., y),
                    egui::Align2::LEFT_CENTER,
                    format!("{:02}", idx + 1),
                    FontId::monospace(10.),
                    c.dim,
                );
                rail::status_icon(
                    ui,
                    egui::Rect::from_center_size(
                        egui::pos2(rect.left() + 42., y),
                        Vec2::splat(13.),
                    ),
                    marker,
                    hue,
                    false,
                );
                let right = rect.right() - 12.;
                let mut end = right;
                if width >= 285. && !cue.is_empty() {
                    let chev_rect =
                        egui::Rect::from_center_size(egui::pos2(end - 6., y), Vec2::splat(13.));
                    icons::chevron(
                        ui,
                        chev_rect,
                        fold.is_open(),
                        if has_output { c.accent } else { c.muted },
                    );
                    end = chev_rect.left() - 8.;
                }
                if s.status == StageStatus::WaitingHuman {
                    // Replace verbose "Awaiting human" text with a crisp amber status icon;
                    // expanding the row surfaces the interactive review & input controls.
                    let icon_rect =
                        egui::Rect::from_center_size(egui::pos2(end - 7., y), Vec2::splat(14.));
                    rail::status_icon(ui, icon_rect, TaskState::NeedsHuman, c.amber, false);
                    end = icon_rect.left() - 8.;
                } else {
                    end = painter
                        .text(
                            egui::pos2(end, y),
                            egui::Align2::RIGHT_CENTER,
                            status,
                            FontId::proportional(11.),
                            hue,
                        )
                        .left()
                        - 8.;
                }
                let start = rect.left() + 57.;
                if end > start {
                    let title = egui::WidgetText::from(
                        RichText::new(s.capability.label())
                            .size(12.)
                            .strong()
                            .color(c.text),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        end - start,
                        egui::TextStyle::Body,
                    );
                    painter.galley(egui::pos2(start, y - title.size().y * 0.5), title, c.text);
                }
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::Button,
                        true,
                        fold.is_open(),
                        format!("{} · {status} · {cue}", s.capability.label()),
                    )
                });
                fold.show_body_unindented(ui, |ui| {
                    // CollapsingState animates the body but does not give its children
                    // a unique persistent ID namespace.
                    ui.push_id(id.with("body"), |ui| self.desk_step_body(ui, r, idx, s, c));
                });
                if idx + 1 < r.stages.len() {
                    ui.separator();
                }
            }
        });
        ui.add_space(5.);
        ui.label(theme::small(
            ui,
            "Expand a step to see saved output and worker activity.",
        ));
    }
    fn desk_step_body(
        &mut self,
        ui: &mut egui::Ui,
        r: &FactoryRun,
        idx: usize,
        s: &crate::factory::orchestrator::StageExecution,
        c: &theme::Palette,
    ) {
        egui::Frame::NONE.inner_margin(12).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            let owner = agents::FactoryWorkerOwner::Stage {
                run_id: r.id.clone(),
                stage_idx: idx,
            };
            let inspectable = s
                .agent_id
                .as_ref()
                .filter(|aid| self.owns_factory_worker(aid, &owner))
                .cloned();
            if s.attempt > 0 || inspectable.is_some() {
                ui.horizontal(|ui| {
                    if s.attempt > 0 {
                        let meta = if s.cost_usd > 0.0001 {
                            format!("Attempt {} · ${:.2}", s.attempt, s.cost_usd)
                        } else {
                            format!("Attempt {}", s.attempt)
                        };
                        ui.label(theme::small(ui, meta));
                    }
                    if let Some(aid) = inspectable.clone() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let resp = icons::button(ui, Icon::Details, "Open full worker output");
                            #[cfg(test)]
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(
                                    egui::Id::new("factory-step-inspect-rect"),
                                    resp.rect,
                                );
                            });
                            if resp.clicked() {
                                self.open_factory_inspector(owner.clone(), aid);
                            }
                        });
                    }
                });
            }
            if let Some(error) = &s.error {
                let explanation = if error.starts_with("Expected one explicit ") {
                    crate::app::factory::runner::verdict_review_reason(s.capability, &s.artifact)
                        .unwrap_or(error)
                } else {
                    error
                };
                ui.label(RichText::new(explanation).size(12.).color(c.muted));
            }
            // Concise summary only inside Run Steps; full stage output lives in the Worker Output drawer.
            if !s.summary.trim().is_empty() && s.error.as_ref() != Some(&s.summary) {
                crate::app::factory::inspector::contained_markdown(ui, &s.summary);
            } else if s.status == StageStatus::Pending && s.attempt == 0 {
                ui.label(theme::small(ui, "Not started. No worker output yet."));
            }

            // Interactive human-in-the-loop review & input directly inside any WaitingHuman step.
            if s.status == StageStatus::WaitingHuman
                && r.status == RunStatus::NeedsHuman
                && (!r.failed_review() || self.factory_host_consent_pending(&r.id))
            {
                ui.add_space(4.);
                let pending_dialog_summary = inspectable.as_deref().and_then(|aid| {
                    let st = if aid == self.agents.active {
                        Some(&self.state)
                    } else {
                        self.agents.parked.get(aid).map(|chat| &chat.state)
                    };
                    st.and_then(|s| s.dialogs.front()).map(|d| {
                        let title = protocol::string(d, "title");
                        if title.is_empty() {
                            "Worker is waiting for approval or input.".to_owned()
                        } else {
                            title.lines().next().unwrap_or(title).to_owned()
                        }
                    })
                });
                if let Some(prompt_title) = pending_dialog_summary {
                    ui.label(
                        RichText::new(format!("Worker request: {prompt_title}"))
                            .size(12.)
                            .strong()
                            .color(c.amber),
                    );
                } else if let Some(gate) = &r.pending_gate {
                    ui.label(RichText::new(&gate.reason).size(12.).color(c.amber));
                }
                let ready = r.evidence.scorecard.release_ready();
                let host_consent = self.factory_host_consent_pending(&r.id);
                let note = self
                    .factory
                    .gate_note_inputs
                    .entry(r.id.clone())
                    .or_default();
                ui.add(
                    egui::TextEdit::singleline(note)
                        .id_salt(("desk-step-gate-note", &r.id, idx))
                        .hint_text("Add guidance, answer, or revision note…")
                        .desired_width(f32::INFINITY)
                        .font(FontId::proportional(12.0)),
                );
                let current_note = note.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6., 6.);
                    if ready || host_consent {
                        let approve_lbl = if host_consent {
                            "Approve host action"
                        } else {
                            "Approve & continue"
                        };
                        if action_pill(ui, approve_lbl, c.green, true, !self.demo).clicked() {
                            self.approve_factory_gate(&r.id, false, current_note.clone());
                            self.factory.gate_note_inputs.remove(&r.id);
                        }
                    } else if action_pill(
                        ui,
                        "Override & advance",
                        c.amber,
                        true,
                        !self.demo && !current_note.trim().is_empty(),
                    )
                    .on_disabled_hover_text(
                        "Enter a brief rationale above to override and advance.",
                    )
                    .clicked()
                    {
                        self.approve_factory_gate(&r.id, true, current_note.clone());
                        self.factory.gate_note_inputs.remove(&r.id);
                    }
                    if action_pill(
                        ui,
                        "Request revision",
                        c.accent,
                        false,
                        !self.demo && !current_note.trim().is_empty(),
                    )
                    .on_disabled_hover_text("Enter revision instructions above first.")
                    .clicked()
                    {
                        self.request_factory_revision(&r.id, current_note.clone());
                        self.factory.gate_note_inputs.remove(&r.id);
                    }
                });
            }

            self.stage_conversations(ui, r, idx);
            if s.agent_id.is_none() && s.attempt > 0 {
                ui.label(theme::small(ui, "No current worker identity recorded."));
            }
        });
    }
    fn desk_aside(&mut self, ui: &mut egui::Ui, r: &FactoryRun, t: &Intent) {
        self.desk_task_links(ui, t);
        ui.add_space(14.);
        let c = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Recovery").size(12.5).strong().color(c.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icons::button(ui, Icon::Settings, "Recovery settings").clicked() {
                    self.open_factory_handbook(FactoryTab::Governance);
                }
            });
        });
        ui.add_space(4.);
        card(ui).show(ui, |ui| {
            let p = &self.factory.store.policy;
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.;
            let retries = format!(
                "{} / {}",
                r.recovery_attempts,
                p.recovery_retry_limit.clamp(1, 3)
            );
            for (k, v) in [
                (
                    "Restart worker",
                    if p.auto_restart_readonly_worker {
                        "Automatic"
                    } else {
                        "Manual"
                    },
                ),
                (
                    "On app relaunch",
                    if p.recover_on_relaunch {
                        "Resume if safe"
                    } else {
                        "Wait for review"
                    },
                ),
                ("Retries used", retries.as_str()),
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 16.;
                    ui.label(theme::small(ui, k));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(v).size(11.5));
                    });
                });
            }
            ui.add_space(3.);
            ui.separator();
            ui.add_space(2.);
            ui.label(theme::small(
                ui,
                "Never replay an uncertain command or an unapproved release.",
            ));
        });
        ui.add_space(17.);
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
