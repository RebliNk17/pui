use super::*;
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
    pub(in crate::app::factory) fn factory_conversation_panel(
        &mut self,
        ctx: &egui::Context,
    ) -> bool {
        if self.factory.inspector.is_none() && !self.factory.conversation.workspace {
            return false;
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
            return false;
        }
        let narrow = ctx.available_rect().width() < 1100.;
        let modal = self
            .factory
            .inspector
            .as_ref()
            .is_some_and(|i| i.confirm_cancel)
            || ctx.memory(|m| m.top_modal_layer().is_some());
        if !modal && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.close_factory_conversation();
            return false;
        }
        if narrow {
            egui::CentralPanel::default().show(ctx, |ui| self.conversation_body(ui));
        } else {
            egui::SidePanel::right("factory-conversation-pane")
                .resizable(true)
                .width_range(300. ..=520.)
                .default_width(350.)
                .show(ctx, |ui| self.conversation_body(ui));
        }
        narrow
    }
    fn conversation_body(&mut self, ui: &mut egui::Ui) {
        let workspace = self.factory.conversation.workspace;
        let key = self
            .factory
            .inspector
            .as_ref()
            .and_then(|i| i.address.clone());
        ui.horizontal_wrapped(|ui| {
            ui.heading(if workspace {
                "Factory orchestrator"
            } else {
                "Worker conversation"
            });
            let close = ui.button("Close chat");
            if self.factory.conversation.focus {
                close.request_focus();
                self.factory.conversation.focus = false;
            }
            if close.clicked() {
                self.close_factory_conversation();
            }
            if !workspace && ui.button("Factory chat").clicked() {
                self.open_factory_chat();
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
        let height = ui.available_height();
        let scroll_height = if refiner || unavailable {
            height
        } else {
            (height - 167.).max(80.)
        };
        egui::ScrollArea::vertical()
            .id_salt(("factory-conversation-scroll",workspace,&key))
            .max_height(scroll_height)
            .auto_shrink([false,false])
            .show(ui,|ui| {
                if workspace {
                    ui.label("Local workspace records for status and proposals. Explicit worker questions use one separate, tool-free call to the selected worker’s current model (provider usage applies).");
                    if ui.button("What’s blocked?").clicked() {self.factory_query("What’s blocked?");}
                    ui.label("Ask a worker by task ID, or write ‘Create a task: …’.");
                } else { self.factory_inspector_body(ui); }
                if refiner || unavailable { return; }
                let turns: Vec<_> = self.factory.store.conversations.turns.iter().filter(|t| if workspace { t.workspace } else {t.address.as_ref()==key.as_ref()}).cloned().collect();
                for t in turns { ui.push_id(&t.id,|ui|self.render_chat_turn(ui,&t,workspace)); }
            });
        if refiner
            || unavailable
            || workspace != self.factory.conversation.workspace
            || (!workspace && self.factory.inspector.is_none())
        {
            return;
        }
        if let Some(err) = self.factory.error.as_deref() {
            ui.colored_label(theme::palette(ui.ctx()).red, err);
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
        ui.label(theme::small(
            ui,
            if workspace {
                "Status, worker updates and proposed tasks".to_owned()
            } else if draft.1 {
                "Draft only · no change to approved work".into()
            } else if let Some(model) = model {
                format!("Live Q&A · {model} · provider usage applies, not a verdict")
            } else {
                "Saved record only · no worker restart or provider call".into()
            },
        ));
        ui.add(
            egui::TextEdit::multiline(&mut draft.0)
                .hint_text("Message via Factory…")
                .desired_rows(2)
                .char_limit(2000)
                .desired_width(f32::INFINITY),
        );
        if prompt_ui::button(
            ui,
            "Send",
            prompt_ui::Button::Primary,
            !draft.0.trim().is_empty(),
        )
        .clicked()
        {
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
        ui.separator();
        ui.strong("You");
        ui.label(&turn.question);
        ui.label(theme::caption(ui, &turn.source));
        ui.label(&turn.answer);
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
