//! Local Factory Handbook. The chapter index is deliberately separate from Pui preferences.
use super::*;
mod change;
#[cfg(test)]
mod tests;
use change::Doc;
pub(super) use change::{Change, Flag, Proposal};

#[derive(Default)]
pub(in crate::app::factory) struct Handbook {
    pub(super) open_stage: bool,
    brief_mode: ContextEditorMode,
    pub(super) stage_mode: ContextEditorMode,
    ask: String,
    proposal: Option<Proposal>,
    reply: String,
    last_chapter: Option<FactoryTab>,
}

const ADD_INSTRUCTION: &str = "Add instruction: Summarize any open decisions at handoff.";
fn parse_request(s: &str) -> Option<Change> {
    let s = s.trim();
    if s.chars().count() > 500 {
        return None;
    }
    if let Some((verb, text)) = s.split_once(':')
        && verb.eq_ignore_ascii_case("add instruction")
    {
        let t = text.trim();
        return (!t.is_empty() && !t.contains(['\n', '\r'])).then(|| Change::Append(t.into()));
    }
    let q = s.trim_end_matches(['.', '!', '?']).to_ascii_lowercase();
    let q = q.strip_prefix("please ").unwrap_or(&q);
    match q {
        "turn jira watching on" => Some(Change::Toggle(Flag::Watch, true)),
        "turn jira watching off" => Some(Change::Toggle(Flag::Watch, false)),
        "ask before release" | "ask me before release" => {
            Some(Change::Review(AutonomyMode::GateOnRelease))
        }
        "review the plan and release"
        | "review plan and release"
        | "review the plan and the release"
        | "review plan and the release" => Some(Change::Review(AutonomyMode::StageGated)),
        _ => {
            if let Some(word) = q.strip_prefix("retry interrupted work ") {
                return Some(Change::Retry(match word {
                    "once" | "one time" | "1 time" => 1,
                    "twice" | "two times" | "2 times" => 2,
                    "three times" | "3 times" => 3,
                    _ => return None,
                }));
            }
            let rest = q.strip_prefix("run ")?;
            let (n, rest) = rest.split_once(' ')?;
            let rest = rest
                .strip_prefix("tasks ")
                .or_else(|| rest.strip_prefix("task "))?;
            if !matches!(rest, "at a time" | "in parallel" | "at once") {
                return None;
            }
            Some(Change::Lanes(match n {
                "one" | "1" => 1,
                "two" | "2" => 2,
                "three" | "3" => 3,
                "four" | "4" => 4,
                "five" | "5" => 5,
                "six" | "6" => 6,
                _ => return None,
            }))
        }
    }
}
fn suggestions(tab: FactoryTab, s: &mut FactoryStore) -> Vec<&'static str> {
    let list = match tab {
        FactoryTab::Context => vec![
            ADD_INSTRUCTION,
            if s.policy.max_concurrent_lanes == 2 {
                "Run one task at a time"
            } else {
                "Run two tasks at a time"
            },
        ],
        FactoryTab::Governance => vec![
            if s.policy.default_autonomy == AutonomyMode::GateOnRelease {
                "Review the plan and release"
            } else {
                "Ask before release"
            },
            if s.policy.recovery_retry_limit == 1 {
                "Retry interrupted work twice"
            } else {
                "Retry interrupted work once"
            },
        ],
        FactoryTab::Automation => vec![if s.triggers.jira.enabled {
            "Turn Jira watching off"
        } else {
            "Turn Jira watching on"
        }],
        _ => vec![],
    };
    list.into_iter()
        .filter(|q| parse_request(q).and_then(|c| c.preview(s)).is_some())
        .collect()
}

const CHAPTERS: [(FactoryTab, &str, &str); 3] = [
    (
        FactoryTab::Context,
        "Instructions",
        "The default brief is copied into each new task. Existing tasks keep their original copy.",
    ),
    (
        FactoryTab::Governance,
        "Run rules",
        "Set when work needs review, how many tasks can run, and which paths are protected.",
    ),
    (
        FactoryTab::Automation,
        "Automation",
        "Create tasks from the events you select. A trigger does not grant permission to release.",
    ),
];
const TOOLS: [(FactoryTab, &str, &str); 2] = [
    (
        FactoryTab::Observability,
        "Workspace audit",
        "Search retained events and inspect their source tasks.",
    ),
    (
        FactoryTab::DemoTools,
        "Demo controls",
        "Sample workspace tools never act on a live Factory.",
    ),
];
impl Pui {
    pub(super) fn factory_header(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let tasks = matches!(self.factory.tab, FactoryTab::Floor | FactoryTab::Queue);
        let desk = self.factory.tab == FactoryTab::Floor && !self.factory.desk.board;
        let list_visible =
            desk && (ui.ctx().screen_rect().width() > 760. || !self.factory.desk.detail_open);
        let compact = ui.available_width() < 475.;
        let size = if compact { 23. } else { 29. };
        ui.allocate_ui_with_layout(
            ui.available_size(),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = if compact { 5. } else { 10. };
                let (logo, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
                ui.painter().rect(
                    logo,
                    8.,
                    colors.accent_bg,
                    Stroke::new(1., colors.selection_bg),
                    egui::StrokeKind::Inside,
                );
                let center = logo.center();
                let p = |x, y| center + egui::vec2(x, y);
                let stroke = Stroke::new(1.4, colors.accent);
                ui.painter().add(egui::Shape::closed_line(
                    vec![
                        p(0., -8.),
                        p(7., -4.),
                        p(7., 4.),
                        p(0., 8.),
                        p(-7., 4.),
                        p(-7., -4.),
                    ],
                    stroke,
                ));
                for (a, b) in [
                    (p(-7., -4.), p(0., 0.)),
                    (p(7., -4.), p(0., 0.)),
                    (p(0., 0.), p(0., 8.)),
                ] {
                    ui.painter().line_segment([a, b], stroke);
                }
                theme::beta_tag(ui.painter(), logo, colors.bg);
                ui.label(
                    RichText::new("Software Factory")
                        .size(if compact { 13. } else { 15. })
                        .strong(),
                );
                if tasks
                    && !desk
                    && !compact
                    && action_pill(ui, "Back to tasks", colors.accent, false, true).clicked()
                {
                    self.factory.tab = FactoryTab::Floor;
                    self.factory.desk.board = false;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_pill(ui, "Factory settings", colors.accent, !tasks, true).clicked()
                        && tasks
                    {
                        self.factory.tab = FactoryTab::Context;
                    }
                    let chat = ui.add(
                        egui::Button::new(RichText::new("Orchestrator").size(11.5).strong())
                            .fill(colors.accent_bg)
                            .stroke(Stroke::new(1., colors.selection_bg))
                            .corner_radius(7)
                            .min_size(Vec2::new(0., 27.)),
                    );
                    if chat.clicked() {
                        chat.request_focus();
                        self.open_factory_chat();
                    }
                    ui.menu_button("⋯", |ui| {
                        if tasks && !desk && compact && ui.button("Back to tasks").clicked() {
                            self.factory.tab = FactoryTab::Floor;
                            self.factory.desk.board = false;
                            ui.close();
                        }
                        if tasks && !list_visible {
                            self.new_factory_draft_action(ui);
                        }
                        if ui.button("Stage board").clicked() {
                            self.factory.tab = FactoryTab::Floor;
                            self.factory.desk.board = true;
                            ui.close();
                        }
                        if ui.button("Queue and Jira intake").clicked() {
                            self.factory.tab = FactoryTab::Queue;
                            ui.close();
                        }
                        if ui.button("Back to chat").clicked() {
                            self.factory.open = false;
                            ui.close();
                        }
                    })
                    .response
                    .on_hover_text("Task tools");
                    if self.demo && ui.available_width() > 130. {
                        ui.label(theme::small(ui, "Sample workspace"));
                    }
                });
            },
        );
    }
    pub(super) fn new_factory_draft_action(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let editing = self.factory.draft.open || self.factory.draft.refining_agent.is_some();
        if ui
            .add(
                egui::Button::new(
                    RichText::new(if editing {
                        "Continue draft"
                    } else {
                        "+  New task"
                    })
                    .size(12.)
                    .strong(),
                )
                .fill(colors.accent_bg)
                .stroke(Stroke::new(1., colors.selection_bg))
                .corner_radius(7)
                .min_size(Vec2::new(0., 32.)),
            )
            .clicked()
        {
            if editing {
                self.factory.draft.open = true;
            } else {
                let checks = self
                    .factory
                    .store
                    .context_for(&self.prefs.cwd)
                    .map(|p| p.default_checks.clone())
                    .unwrap_or_default();
                self.factory.draft.reset(
                    self.factory.store.policy.default_autonomy,
                    self.factory.store.policy.default_run_budget_usd,
                    &checks,
                );
            }
            self.factory.tab = FactoryTab::Queue;
        }
    }
    fn handbook_index(&mut self, ui: &mut egui::Ui, wide: bool) {
        let colors = theme::palette(ui.ctx());
        let mut links = |ui: &mut egui::Ui| {
            for (tab, label, _) in CHAPTERS {
                if action_pill(ui, label, colors.accent, self.factory.tab == tab, true).clicked() {
                    self.factory.tab = tab;
                }
            }
            ui.collapsing("Factory tools", |ui| {
                for (tab, label, _) in TOOLS {
                    if action_pill(ui, label, colors.muted, self.factory.tab == tab, true).clicked()
                    {
                        self.factory.tab = tab;
                    }
                }
            });
        };
        if wide {
            ui.strong("Handbook");
            links(ui);
        } else {
            ui.horizontal_wrapped(links);
        }
    }
    pub(super) fn render_factory_handbook(
        &mut self,
        ui: &mut egui::Ui,
        metrics: &telemetry::FactoryMetrics,
        now: u64,
    ) {
        let colors = theme::palette(ui.ctx());
        if action_pill(ui, "Back to tasks", colors.accent, false, true).clicked() {
            self.factory.tab = FactoryTab::Floor;
            self.factory.desk.board = false;
            return;
        }
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            ui.heading("Factory settings");
            status_pill(ui, "Factory only", colors.accent);
        });
        ui.label("Working instructions and safeguards for this Factory only. Pui application preferences are unchanged.");
        ui.add_space(8.);
        let wide = ui.available_width() >= 760.;
        if wide {
            egui::SidePanel::left("factory-handbook-index")
                .exact_width(170.)
                .resizable(false)
                .show_inside(ui, |ui| self.handbook_index(ui, true));
        } else {
            self.handbook_index(ui, false);
            ui.separator();
        }
        let tab = self.factory.tab;
        if self.factory.handbook.last_chapter != Some(tab) {
            self.factory.handbook.last_chapter = Some(tab);
            self.factory.handbook.proposal = None;
            self.factory.handbook.reply.clear();
        }
        let Some((_, label, description)) = CHAPTERS
            .into_iter()
            .chain(TOOLS)
            .find(|(t, _, _)| *t == tab)
        else {
            return;
        };
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("handbook-article", tab))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.heading(label);
                ui.label(description);
                ui.add_space(7.0);
                if CHAPTERS.iter().any(|(id, _, _)| *id == tab) {
                    self.render_ask_factory(ui);
                }
                match tab {
                    FactoryTab::Context => self.render_instructions(ui),
                    FactoryTab::Governance => self.render_factory_governance(ui),
                    FactoryTab::Automation => self.render_factory_automation(ui),
                    FactoryTab::Observability => {
                        self.render_factory_observability(ui, metrics, now)
                    }
                    FactoryTab::DemoTools => self.render_handbook_demo(ui),
                    _ => unreachable!(),
                }
            });
        self.render_factory_confirm(ui.ctx());
    }
    fn render_handbook_demo(&mut self, ui: &mut egui::Ui) {
        let only_demo = self.demo
            && self.factory.store_dir.is_none()
            && self.factory.host_rx.is_empty()
            && self.factory.admissions.is_empty();
        ui.label(if !self.demo { "Demo controls are unavailable in a live Factory." }
            else if !only_demo { "Reset is unavailable while this Factory has an admitted task or pending host work." }
            else { "Reset reloads the in-memory sample tasks, settings and audit. No repository or live record is changed." });
        if action_pill(
            ui,
            "Reset demo…",
            theme::palette(ui.ctx()).red,
            false,
            only_demo,
        )
        .clicked()
        {
            request_confirm(ui.ctx(), FactoryConfirm::ResetDemo);
        }
    }

    fn render_instructions(&mut self, ui: &mut egui::Ui) {
        if wysiwyg_markdown_editor(
            ui,
            "factory-default-brief",
            "Default worker brief",
            "Add working instructions for new tasks…",
            &mut self.factory.store.default_worker_brief,
            &mut self.factory.handbook.brief_mode,
        ) {
            self.factory.persist();
        }
        self.doc_footer(ui, Doc::Brief);
        ui.collapsing("Repository notes", |ui| self.render_factory_context(ui));
        let open = std::mem::take(&mut self.factory.handbook.open_stage);
        egui::CollapsingHeader::new("Stage-specific instructions")
            .open(open.then_some(true))
            .show(ui, |ui| self.render_factory_stage_editor(ui));
        egui::CollapsingHeader::new("Workflow templates")
            .default_open(self.factory.blueprint_draft.open)
            .show(ui, |ui| self.render_factory_blueprints(ui));
    }
    fn doc_footer(&mut self, ui: &mut egui::Ui, doc: Doc) {
        let colors = theme::palette(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            ui.small(if self.demo {
                "Sample session only"
            } else if self.factory.storage_blocked().is_some() {
                "Not saved · storage unavailable"
            } else {
                "Stored locally"
            });
            if matches!(doc, Doc::Brief)
                && self.factory.store.default_worker_brief.chars().count()
                    > context::BRIEF_PROMPT_LIMIT
            {
                ui.small(format!(
                    "Full snapshot retained; worker input limited to {} characters.",
                    context::BRIEF_PROMPT_LIMIT
                ));
            }
            let c = Change::Restore(doc);
            if action_pill(
                ui,
                "Restore default…",
                colors.muted,
                false,
                c.preview(&mut self.factory.store).is_some(),
            )
            .clicked()
            {
                self.request_setting(ui.ctx(), c);
            }
        });
    }
    fn render_ask_factory(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let tab = self.factory.tab;
        ui.collapsing("Ask Factory", |ui| {
            ui.label("Preview a supported instruction or settings change. Nothing is sent to a provider.");
            let state = &mut self.factory.handbook;
            let input = egui::TextEdit::multiline(&mut state.ask)
                .char_limit(500)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("What would you like to change?");
            if ui.add(input).changed() {
                state.proposal = None;
                state.reply.clear();
            }
            let mut preview = action_pill(ui,"Preview change",colors.accent,true,!state.ask.trim().is_empty()).clicked();
            ui.horizontal_wrapped(|ui| {
                for q in suggestions(tab,&mut self.factory.store) {
                    if action_pill(ui,q,colors.muted,false,true).clicked() {
                        state.ask=q.into();
                        preview=true;
                    }
                }
            });
            if preview {
                let change = parse_request(&state.ask);
                state.proposal = change.as_ref().and_then(|c| c.preview(&mut self.factory.store));
                state.reply = match (&state.proposal,change) {
                    (Some(_),_) => "",
                    (None,Some(_)) => "Already configured this way. Nothing changed.",
                    (None,None) => "No change proposed. Try an example or use the chapter controls.",
                }.into();
            }
            if state.proposal.as_ref().is_some_and(|p| !p.fresh(&mut self.factory.store)) {
                state.proposal=None;
                state.reply="The setting changed. Preview your request again.".into();
            }
            if let Some(p) = state.proposal.clone() {
                ui.strong("Proposed change");
                ui.label(p.summary());
                let apply=ui.horizontal(|ui| {
                    if action_pill(ui,"Cancel",colors.muted,false,true).clicked() {
                        state.proposal=None;
                        state.reply="Cancelled. Nothing changed.".into();
                    }
                    action_pill(ui,"Apply change",colors.accent,true,true).clicked()
                }).inner;
                if apply {
                    state.proposal=None;
                    state.reply.clear();
                    self.review_setting(ui.ctx(),p);
                }
            } else if !state.reply.is_empty() {
                ui.label(&state.reply);
            }
        });
    }
    pub(super) fn render_handbook_recovery(&mut self, ui: &mut egui::Ui) {
        ui.strong("Recovery");
        self.handbook_switch(ui, Flag::WorkerRestart);
        self.handbook_switch(ui, Flag::Relaunch);
        ui.horizontal_wrapped(|ui| {
            ui.label("Retry limit per task");
            let colors = theme::palette(ui.ctx());
            for n in 1..=3 {
                if action_pill(
                    ui,
                    &n.to_string(),
                    colors.accent,
                    self.factory.store.policy.recovery_retry_limit == n,
                    true,
                )
                .clicked()
                {
                    self.request_setting(ui.ctx(), Change::Retry(n));
                }
            }
        });
        ui.small("Only eligible read-only work can recover, with verified ownership, an unchanged candidate and check receipts. Uncertain outcomes pause for review. Host actions and releases always need their own consent.");
    }
    pub(super) fn render_document_footer(
        &mut self,
        ui: &mut egui::Ui,
        repo: &std::path::Path,
        stage: Option<Capability>,
        policies: bool,
    ) {
        self.doc_footer(
            ui,
            match stage {
                Some(cap) => Doc::Stage(repo.into(), cap),
                None if policies => Doc::Policies(repo.into()),
                None => Doc::Arch(repo.into()),
            },
        );
    }
}
