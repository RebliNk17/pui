use super::*;
fn chat_card(ui: &egui::Ui, user: bool) -> egui::Frame {
    let colors = theme::palette(ui.ctx());
    egui::Frame::NONE
        .fill(if user { colors.accent_bg } else { colors.bg })
        .stroke(egui::Stroke::new(1., colors.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .outer_margin(egui::Margin {
            left: if user { 12 } else { 0 },
            bottom: 10,
            ..egui::Margin::ZERO
        })
}
struct ComposerCopy<'a> {
    hint: &'a str,
    label: &'a str,
    disclosure: String,
}

fn factory_message_box(
    ui: &mut egui::Ui,
    draft: &mut String,
    id: egui::Id,
    copy: ComposerCopy<'_>,
    focus: bool,
) -> bool {
    let c = theme::palette(ui.ctx());
    let focused = ui.memory(|m| m.has_focus(id));
    let send_key =
        focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
    let pane_width = ui.available_width();
    let frame = egui::Frame::NONE
        .fill(c.bg)
        .corner_radius(11)
        .stroke(egui::Stroke::new(
            1.,
            if focused { c.selection_bg } else { c.border },
        ))
        .inner_margin(egui::Margin::symmetric(9, 7));
    let response = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.;
        let edit_height = 38.;
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, edit_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_height(edit_height);
                egui::ScrollArea::vertical()
                    .id_salt(id.with("scroll"))
                    .max_height(edit_height)
                    .min_scrolled_height(0.)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let input = ui.add(
                            egui::TextEdit::multiline(draft)
                                .id(id)
                                .font(egui::FontId::proportional(13.))
                                .frame(false)
                                .margin(egui::Margin::symmetric(3, 2))
                                .hint_text(egui::RichText::new(copy.hint).color(c.muted))
                                .desired_rows(2)
                                .char_limit(2000)
                                .desired_width(f32::INFINITY),
                        );
                        if focus {
                            input.request_focus();
                        }
                    });
            },
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let label_width = (ui.available_width() - 68.).max(0.);
            ui.allocate_ui_with_layout(
                egui::vec2(label_width, 20.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(copy.label).size(10.5).color(c.muted))
                            .truncate(),
                    )
                    .on_hover_text(copy.disclosure);
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enabled = !draft.trim().is_empty();
                let (rect, button) = ui
                    .add_enabled_ui(enabled, |ui| {
                        ui.allocate_exact_size(egui::Vec2::splat(28.), egui::Sense::click())
                    })
                    .inner;
                let fill = if !enabled {
                    c.surface
                } else if button.hovered() {
                    c.selection_bg
                } else {
                    c.accent_bg
                };
                ui.painter().rect(
                    rect,
                    8.,
                    fill,
                    egui::Stroke::new(
                        1.,
                        if button.has_focus() {
                            c.accent
                        } else if enabled {
                            c.selection_bg
                        } else {
                            c.border
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                icons::draw(
                    ui,
                    rect.shrink(7.),
                    Icon::ArrowUp,
                    if enabled { c.text } else { c.dim },
                );
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Send message")
                });
                let shortcut = if cfg!(target_os = "macos") {
                    "⌘↵"
                } else {
                    "Ctrl+Enter"
                };
                let sent = button
                    .on_hover_text(format!("Send message ({shortcut})"))
                    .on_disabled_hover_text("Enter a message to send.")
                    .clicked();
                if pane_width > 270. && ui.available_width() > 27. {
                    ui.label(egui::RichText::new(shortcut).size(10.).color(c.dim));
                }
                sent
            })
            .inner
        })
        .inner
    });
    !draft.trim().is_empty() && (response.inner || send_key)
}

impl Pui {
    pub(in crate::app::factory) fn conversation_opened(&mut self, workspace: bool) {
        if self.factory.inspector.is_none() && !self.factory.conversation.workspace {
            self.factory.conversation.opener = self.ctx.memory(|m| m.focused());
        }
        self.factory.conversation.workspace = workspace;
        self.factory.conversation.focus = true;
    }
    pub(in crate::app::factory) fn open_factory_chat(&mut self) {
        self.conversation_opened(true);
        self.factory.inspector = None;
    }
    pub(in crate::app::factory) fn close_factory_conversation(&mut self) {
        self.factory.conversation.workspace = false;
        self.factory.inspector = None;
        if let Some(id) = self.factory.conversation.opener.take() {
            self.ctx.memory_mut(|m| m.request_focus(id))
        }
    }
    fn select_chat_task(&mut self, id: &str) {
        if self.factory.store.intents.iter().any(|i| i.id == id) {
            self.factory.tab = FactoryTab::Floor;
            self.factory.desk.select_linked_task(id);
        }
    }
    fn factory_conversation_open(&self) -> bool {
        self.factory.inspector.is_some() || self.factory.conversation.workspace
    }
    pub(in crate::app::factory) fn factory_conversation_full_width(
        &self,
        ctx: &egui::Context,
    ) -> bool {
        self.factory_conversation_open() && ctx.available_rect().width() <= 540.
    }
    pub(in crate::app::factory) fn factory_conversation_is_overlay(
        &self,
        ctx: &egui::Context,
    ) -> bool {
        self.factory_conversation_open()
            && (540. ..=1120.).contains(&ctx.available_rect().width())
            && !self.factory_conversation_full_width(ctx)
    }
    pub(in crate::app::factory) fn prepare_factory_conversation(&mut self, ctx: &egui::Context) {
        if !self.factory_conversation_open() {
            return;
        }
        if self
            .factory
            .inspector
            .as_ref()
            .is_some_and(|i| !i.confirm_cancel)
            && self.factory.tab == FactoryTab::Floor
            && let (Some(key), Some(task)) = (
                self.factory
                    .inspector
                    .as_ref()
                    .and_then(|i| i.address.as_ref()),
                self.factory.desk.selected.as_ref(),
            )
            && &key.task != task
        {
            self.close_factory_conversation();
            return;
        }
        let modal = self
            .factory
            .inspector
            .as_ref()
            .is_some_and(|i| i.confirm_cancel)
            || ctx.memory(|m| m.top_modal_layer().is_some());
        if !modal
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.close_factory_conversation();
        }
    }
    pub(in crate::app::factory) fn factory_conversation_panel(
        &mut self,
        ctx: &egui::Context,
        width: f32,
    ) -> bool {
        if !self.factory_conversation_open() {
            return false;
        }
        let colors = theme::palette(ctx);
        let frame = egui::Frame::NONE.fill(colors.surface);
        if width <= 540. {
            egui::CentralPanel::default()
                .frame(frame)
                .show(ctx, |ui| self.conversation_body(ui));
            return true;
        }
        if width > 1120. {
            egui::SidePanel::right("factory-conversation-pane")
                .exact_width((width * 0.29).clamp(320., 510.))
                .frame(frame)
                .show(ctx, |ui| self.conversation_body(ui));
        }
        false
    }
    pub(in crate::app::factory) fn factory_conversation_overlay(
        &mut self,
        ctx: &egui::Context,
        desk: egui::Rect,
    ) {
        let colors = theme::palette(ctx);
        let width = desk.width().min(420.);
        let rect = egui::Rect::from_min_max(
            egui::pos2(desk.right() - width, desk.top()),
            desk.right_bottom(),
        );
        egui::Area::new(egui::Id::new("factory-conversation-overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .constrain_to(desk)
            .default_size(rect.size())
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_clip_rect(rect);
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                egui::Frame::NONE
                    .fill(colors.surface)
                    .show(ui, |ui| self.conversation_body(ui));
            });
    }
    fn conversation_body(&mut self, ui: &mut egui::Ui) {
        let workspace = self.factory.conversation.workspace;
        let key = self
            .factory
            .inspector
            .as_ref()
            .and_then(|i| i.address.clone());
        let focus = std::mem::take(&mut self.factory.conversation.focus);
        egui::Frame::NONE.inner_margin(16).show(ui, |ui| {
            ui.horizontal(|ui| {
                if workspace {
                    ui.label(theme::caption(ui, "WORKSPACE CONVERSATION"));
                } else if ui.button("Factory chat").clicked() {
                    self.open_factory_chat();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = ui.button("Close chat");
                    if focus && !workspace {
                        close.request_focus();
                    }
                    if close.clicked() {
                        self.close_factory_conversation();
                    }
                });
            });
            ui.add_space(4.);
            ui.label(
                egui::RichText::new(if workspace {
                    "Factory orchestrator"
                } else {
                    "Worker conversation"
                })
                .size(23.)
                .strong(),
            );
            if workspace {
                ui.label(theme::small(
                    ui,
                    "One conversation for all tasks. No worker selection needed.",
                ));
            }
        });
        if !self.factory.conversation.workspace && self.factory.inspector.is_none() {
            return;
        }
        if workspace != self.factory.conversation.workspace {
            return;
        }
        let refiner = !workspace && key.is_none();
        let unavailable = self.factory.inspector.as_ref().is_some_and(|i| {
            !i.saved_only && i.address.as_ref().is_some_and(|k| !self.owns_address(k))
        });
        ui.separator();
        let focus_message = egui::Id::new(("factory-conversation-compose", &key));
        if !refiner && !unavailable {
            let compose_height = (if workspace { 110. } else { 146. })
                + if self.factory.error.is_some() {
                    26.
                } else {
                    0.
                };
            egui::TopBottomPanel::bottom("factory-conversation-compose-panel")
                .exact_height(compose_height)
                .frame(egui::Frame::NONE.inner_margin(16))
                .show_inside(ui, |ui| {
                    self.conversation_compose(ui, workspace, key.clone(), focus, focus_message)
                });
        }
        egui::ScrollArea::vertical()
            .id_salt(("factory-conversation-scroll", workspace, &key))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                egui::Frame::NONE.inner_margin(16).show(ui, |ui| {
                    if workspace {
                        chat_card(ui, false).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(theme::caption(ui, "FACTORY"));
                            ui.label(egui::RichText::new("I can check what needs attention, ask a worker for an update, or draft a change for your review.").size(13.));
                            ui.add_space(5.);
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("What’s blocked?").clicked() { self.factory_query("What’s blocked?"); }
                                if ui.button("Ask active workers").on_hover_text("Explicit worker questions use a separate tool-free model call; provider usage applies.").clicked() {
                                    self.prepare_factory_prompt(ui.ctx(), focus_message, "Ask all active workers for an update");
                                }
                                if ui.button("Draft new work").clicked() {
                                    self.prepare_factory_prompt(ui.ctx(), focus_message, "Create a task: ");
                                }
                            });
                        });
                    } else {
                        self.factory_inspector_body(ui);
                    }
                    if refiner || unavailable { return; }
                    let turns: Vec<_> = self.factory.store.conversations.turns.iter().filter(|t| if workspace { t.workspace } else {t.address.as_ref()==key.as_ref()}).cloned().collect();
                    for t in turns { ui.push_id(&t.id,|ui|self.render_chat_turn(ui,&t,workspace)); }
                });
            });
    }
    fn prepare_factory_prompt(&mut self, ctx: &egui::Context, id: egui::Id, prompt: &str) {
        let draft = &mut self.factory.conversation.drafts.entry(None).or_default().0;
        if draft.is_empty() {
            draft.push_str(prompt);
            let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(draft.chars().count()),
                )));
            state.store(ctx, id);
        }
        ctx.memory_mut(|m| m.request_focus(id));
    }
    fn conversation_compose(
        &mut self,
        ui: &mut egui::Ui,
        workspace: bool,
        key: Option<Address>,
        focus: bool,
        focus_message: egui::Id,
    ) {
        let c = theme::palette(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        ui.painter().hline(
            rect.expand2(egui::vec2(16., 0.)).x_range(),
            rect.top() - 16.,
            egui::Stroke::new(1., c.border),
        );
        if let Some(err) = self.factory.error.as_deref() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(err)
                        .size(12.)
                        .color(theme::palette(ui.ctx()).red),
                )
                .truncate(),
            )
            .on_hover_text(err);
        }
        let model = key
            .as_ref()
            .filter(|k| {
                self.agents
                    .factory_runs
                    .get(&k.run)
                    .is_some_and(|c| c.source == self.agents.active)
            })
            .and_then(|k| self.eligible_question_model(k).ok());
        let draft = self
            .factory
            .conversation
            .drafts
            .entry(key.clone())
            .or_default();
        if !workspace {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut draft.1, false, "Ask a question");
                ui.selectable_value(&mut draft.1, true, "Request a change");
            });
        }
        let (label, description) = if workspace {
            ("Worker questions use credits", "Status and proposals use local records. Explicit worker questions may incur provider usage.".into())
        } else if draft.1 {
            (
                "Draft only",
                "Propose a follow-up for review without changing approved work.".into(),
            )
        } else if let Some(model) = model {
            (
                "Live Q&A uses credits",
                format!(
                    "Ask {model} a question. Provider usage applies; a reply is not a verdict."
                ),
            )
        } else {
            (
                "Saved record only",
                "No worker restart or provider call.".into(),
            )
        };
        let hint = if workspace {
            "Message Factory…"
        } else if draft.1 {
            "Propose a change…"
        } else {
            "Ask the worker…"
        };
        if factory_message_box(
            ui,
            &mut draft.0,
            focus_message,
            ComposerCopy {
                hint,
                label,
                disclosure: description,
            },
            focus && workspace,
        ) {
            let question = std::mem::take(&mut draft.0);
            let change = draft.1;
            if workspace {
                self.factory_query(&question)
            } else if let Some(k) = key {
                if change {
                    self.propose_worker_change(k, &question);
                } else {
                    self.ask_address(k, &question, false);
                }
            }
        }
    }
    fn render_chat_turn(&mut self, ui: &mut egui::Ui, turn: &Turn, workspace: bool) {
        chat_card(ui, true).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::caption(ui, "YOU"));
            ui.add(
                egui::Label::new(egui::RichText::new(&turn.question).size(13.))
                    .wrap()
                    .selectable(true),
            );
        });
        chat_card(ui, false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::caption(ui, &turn.source));
            ui.add(
                egui::Label::new(egui::RichText::new(&turn.answer).size(13.))
                    .wrap()
                    .selectable(true),
            );
            for id in &turn.tasks {
                if ui.button(format!("Open task {id}")).clicked() {
                    self.select_chat_task(id);
                    self.close_factory_conversation();
                }
            }
            if workspace
                && let Some(k) = turn.address.as_ref()
                && ui.button("See worker conversation").clicked()
            {
                self.select_chat_task(&k.task);
                self.open_address(k.clone());
            }
            if let Some(id) = turn.created_task.as_deref() {
                if ui.button(format!("Open follow-up {id}")).clicked() {
                    self.select_chat_task(id);
                    self.close_factory_conversation();
                }
            } else if turn.proposal.is_some()
                && ui.button("Review task draft").clicked()
                && let Err(err) = self.review_chat_proposal(&turn.id)
            {
                self.factory.error = Some(err);
            }
        });
    }
    pub(super) fn propose_worker_change(&mut self, key: Address, change: &str) {
        let Some(run) = self.address_run(&key) else {
            self.factory.error = Some("Source run is unavailable.".into());
            return;
        };
        let repo = std::fs::canonicalize(&run.repo).ok();
        let change = public_text(change, 2000);
        let mut t = Turn::new(&change, false, Some(key.clone()));
        t.tasks.push(key.task);
        t.repo = repo;
        t.proposal = Some(change);
        t.answer="Proposed change only. Review a new task before queuing it; the original brief is unchanged.".into();
        self.store_turn(t);
    }
    pub(super) fn review_chat_proposal(&mut self, id: &str) -> Result<(), String> {
        if let Some(e) = self.factory.storage_blocked() {
            return Err(e.into());
        }
        if self.factory.draft.open || self.factory.draft.refining_agent.is_some() {
            return Err("Finish or close the existing draft first. Nothing was replaced.".into());
        }
        let t = self
            .factory
            .store
            .conversations
            .turns
            .iter()
            .find(|t| t.id == id && t.created_task.is_none())
            .ok_or("Proposal already submitted or no longer available.")?;
        let objective = t.proposal.as_ref().ok_or("No draft proposal.")?;
        let repo = t
            .repo
            .as_ref()
            .filter(|p| p.is_dir())
            .ok_or("Original repository unavailable; no draft opened.")?;
        let source = t
            .tasks
            .first()
            .map(|id| {
                self.factory
                    .store
                    .intents
                    .iter()
                    .find(|i| &i.id == id)
                    .ok_or("The source task no longer exists.")
            })
            .transpose()?;
        if t.tasks.len() > 1
            || t.address.as_ref().is_some_and(|k| {
                self.address_run(k).is_none() || source.is_none_or(|i| i.id != k.task)
            })
            || std::fs::canonicalize(source.map_or(repo.as_path(), |i| i.repo.as_path()))
                .as_ref()
                .ok()
                != Some(repo)
        {
            return Err("The source task, run or repository changed. No draft was created.".into());
        }
        let mut draft = self.reviewed_draft(repo, source, objective)?;
        draft.proposal_origin = Some(id.to_owned());
        self.show_reviewed_draft(draft);
        Ok(())
    }

    /// The desk doesn't require a worker or manufacture a conversation to propose a follow-up.
    pub(in crate::app::factory) fn review_task_follow_up(
        &mut self,
        id: &str,
    ) -> Result<(), String> {
        let source = self
            .factory
            .store
            .intents
            .iter()
            .find(|i| i.id == id)
            .ok_or("Source task unavailable.")?;
        let repo = std::fs::canonicalize(&source.repo)
            .ok()
            .filter(|p| p.is_dir())
            .ok_or("Original repository unavailable; no draft opened.")?;
        let draft = self.reviewed_draft(&repo, Some(source), "")?;
        self.show_reviewed_draft(draft);
        Ok(())
    }

    fn reviewed_draft(
        &self,
        repo: &std::path::Path,
        source: Option<&Intent>,
        objective: &str,
    ) -> Result<IntentDraft, String> {
        if let Some(err) = self.factory.storage_blocked() {
            return Err(err.to_owned());
        }
        if self.factory.draft.open
            || self.factory.draft.refining_agent.is_some()
            || self.factory.draft.attachment_intake.busy()
        {
            return Err("Finish or close the existing draft first. Nothing was replaced.".into());
        }
        if source.is_some_and(|i| !i.attachments.is_empty())
            && let Some(err) = self.factory_file_io_blocked()
        {
            return Err(err.to_owned());
        }
        // Hydrate everything before replacing even a closed form; never use a live path instead.
        let files = source
            .map(|i| {
                crate::factory::attachments::for_follow_up(self.factory.store_dir.as_deref(), i)
            })
            .transpose()?
            .unwrap_or_default();
        let mut d = IntentDraft::default();
        let checks = self
            .factory
            .store
            .context_for(repo)
            .map(|c| c.default_checks.as_slice())
            .unwrap_or_default();
        d.reset(
            self.factory.store.policy.default_autonomy,
            self.factory.store.policy.default_run_budget_usd,
            checks,
        );
        d.follow_up_source = source.map(|i| i.id.clone());
        d.target_repo = Some(repo.to_owned());
        d.attachments = files;
        d.open_pr = false;
        d.objective = objective.to_owned();
        if let Some(i) = source {
            d.title = format!("{} · follow-up", i.title);
            d.blueprint_id = i.blueprint_id.clone();
            d.constraints = i.constraints.clone();
            d.non_goals = i.non_goals.clone();
            d.design_rules = i.design_rules.clone();
            d.risk_tier = i.risk_tier;
            d.criteria_lines = i
                .acceptance_criteria
                .iter()
                .filter(|c| !c.holdout && c.command.is_none())
                .map(|c| c.description.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            d.holdout_lines = i
                .acceptance_criteria
                .iter()
                .filter(|c| c.holdout)
                .map(|c| c.description.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            d.checks_lines = i
                .acceptance_criteria
                .iter()
                .filter(|c| !c.holdout)
                .filter_map(|c| c.command.as_deref())
                .collect::<Vec<_>>()
                .join("\n");
            d.raw_intake = format!(
                "Factory follow-up from {} · {}\nOriginal objective: {}\nRequested change: {}",
                i.id, i.title, i.objective, objective
            );
        } else {
            d.title = objective.chars().take(80).collect();
            d.raw_intake = format!("Factory chat proposal: {objective}");
        }
        Ok(d)
    }
    fn show_reviewed_draft(&mut self, draft: IntentDraft) {
        self.factory.draft = draft;
        self.factory.tab = FactoryTab::Queue;
        self.close_factory_conversation();
    }
}
