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
    return_tab: FactoryTab,
    opener: Option<egui::Id>,
}

fn chapter_icon(tab: FactoryTab) -> Icon {
    match tab {
        FactoryTab::Governance => Icon::Shield,
        FactoryTab::Automation => Icon::Refresh,
        FactoryTab::Observability => Icon::Inspect,
        FactoryTab::DemoTools => Icon::Sliders,
        _ => Icon::File,
    }
}

fn chapter_glyph(ui: &mut egui::Ui, icon: Icon) {
    let c = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.), Sense::hover());
    ui.painter().rect(
        rect,
        8.,
        c.accent_bg,
        Stroke::new(1., c.selection_bg),
        egui::StrokeKind::Inside,
    );
    icons::draw(ui, rect.shrink(7.), icon, c.accent);
}

pub(super) fn handbook_card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    settings::page_card(ui, |ui| {
        egui::Frame::NONE.inner_margin(16).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.;
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(15.).strong());
            ui.add_space(3.);
            body(ui);
        });
    });
    ui.add_space(8.);
}

pub(super) fn handbook_choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    current: T,
    options: impl IntoIterator<Item = T>,
    text: impl Fn(T) -> String,
) -> Option<T> {
    let c = theme::palette(ui.ctx());
    let mut next = current;
    ui.label(RichText::new(label).size(12.).color(c.muted));
    let width = ui.available_width();
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 34.;
        ui.spacing_mut().button_padding.y = 7.;
        ui.visuals_mut().widgets.inactive.weak_bg_fill = c.bg;
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1., c.border);
        egui::ComboBox::from_id_salt(("handbook-choice", label))
            .width(width)
            .selected_text(RichText::new(text(current)).size(13.))
            .icon(|ui, rect, visuals, _| {
                icons::draw(ui, rect.shrink(2.), Icon::Sliders, visuals.text_color())
            })
            .show_ui(ui, |ui| {
                theme::menu_controls(ui);
                for option in options {
                    ui.selectable_value(&mut next, option, text(option));
                }
            })
            .response
            .on_hover_text(label);
    });
    (next != current).then_some(next)
}

pub(super) fn handbook_disclosure(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: Option<&str>,
    accent: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    settings::page_card(ui, |ui| {
        let colors = theme::palette(ui.ctx());
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(13, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(subtitle) = subtitle {
                    ui.label(RichText::new(subtitle).size(11.).color(colors.muted));
                    ui.add_space(3.);
                }
                ui.spacing_mut().interact_size.y = 25.;
                egui::CollapsingHeader::new(
                    RichText::new(title).size(13.).strong().color(if accent {
                        colors.accent
                    } else {
                        colors.text
                    }),
                )
                .id_salt(("handbook-disclosure", title))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.;
                    settings::page_separator(ui);
                    ui.add_space(5.);
                    body(ui);
                });
            });
    });
    ui.add_space(9.);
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
        "Set the review policy for new tasks and decide what the Factory may resume after an interruption.",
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
    pub(in crate::app) fn factory_toolbar(&mut self, ui: &mut egui::Ui) {
        let settings_open = self.factory.tab.is_handbook();
        let settings = icons::toggle_button(ui, Icon::Settings, "Factory settings", settings_open);
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::new(("factory-toolbar", "Factory settings")),
                settings.rect,
            )
        });
        if settings.clicked() {
            if settings_open {
                self.close_factory_handbook();
            } else {
                settings.request_focus();
                self.open_factory_handbook(FactoryTab::Context);
            }
        }
        let chat = icons::toggle_button(
            ui,
            Icon::Message,
            "Orchestrator",
            self.factory.conversation.workspace,
        );
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::new(("factory-toolbar", "Orchestrator")),
                chat.rect,
            )
        });
        if chat.clicked() {
            if self.factory.conversation.workspace {
                self.close_factory_conversation();
            } else {
                self.close_factory_handbook();
                chat.request_focus();
                self.open_factory_chat();
            }
        }
        let tools = icons::button(ui, Icon::More, "Factory tools");
        egui::Popup::menu(&tools)
            .frame(prompt_ui::popup(ui.ctx()))
            .show(|ui| {
                theme::menu_controls(ui);
                for (label, tab, board) in [
                    ("Task desk", FactoryTab::Floor, false),
                    ("Stage board", FactoryTab::Floor, true),
                    ("Queue and Jira intake", FactoryTab::Queue, false),
                ] {
                    if ui.button(label).clicked() {
                        self.close_factory_handbook();
                        self.close_factory_conversation();
                        self.factory.tab = tab;
                        self.factory.desk.board = board;
                        ui.close();
                    }
                }
                if self.new_factory_draft_action(ui) {
                    self.close_factory_conversation();
                    ui.close();
                }
            });
    }

    pub(in crate::app::factory) fn open_factory_handbook(&mut self, tab: FactoryTab) {
        debug_assert!(tab.is_handbook());
        if !self.factory.tab.is_handbook() {
            self.factory.handbook.return_tab = self.factory.tab;
            self.factory.handbook.opener = self.ctx.memory(|m| m.focused());
        }
        self.close_factory_conversation();
        self.factory.tab = tab;
    }

    pub(super) fn factory_handbook_background_tab(&self) -> FactoryTab {
        self.factory.handbook.return_tab
    }

    pub(in crate::app::factory) fn close_factory_handbook(&mut self) {
        if self.factory.tab.is_handbook() {
            self.factory.tab = self.factory.handbook.return_tab;
            self.factory.handbook.last_chapter = None;
            if let Some(id) = self.factory.handbook.opener.take() {
                self.ctx.memory_mut(|m| m.request_focus(id));
            }
        }
    }
    pub(super) fn new_factory_draft_action(&mut self, ui: &mut egui::Ui) -> bool {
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
            self.close_factory_handbook();
            self.factory.tab = FactoryTab::Queue;
            true
        } else {
            false
        }
    }
    fn handbook_index(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (tab, label, _) in CHAPTERS {
                if theme::choice(ui, self.factory.tab == tab, label).clicked() {
                    self.factory.tab = tab;
                }
            }
        });
        ui.add_space(4.);
        settings::page_separator(ui);
        egui::CollapsingHeader::new("Factory tools")
            .default_open(TOOLS.iter().any(|(tab, _, _)| *tab == self.factory.tab))
            .show(ui, |ui| {
                for (tab, label, _) in TOOLS {
                    if theme::choice(ui, self.factory.tab == tab, label).clicked() {
                        self.factory.tab = tab;
                    }
                }
            });
    }
    pub(super) fn render_factory_handbook(
        &mut self,
        ui: &mut egui::Ui,
        metrics: &telemetry::FactoryMetrics,
        now: u64,
    ) {
        let ctx = ui.ctx().clone();
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Factory settings").size(17.).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close = icons::button(ui, Icon::Close, "Close Factory settings");
                        #[cfg(test)]
                        ctx.data_mut(|d| {
                            d.insert_temp(
                                egui::Id::new(("factory-toolbar", "Close Factory settings")),
                                close.rect,
                            )
                        });
                        if close.clicked() {
                            self.close_factory_handbook();
                        }
                    });
                });
                if !self.factory.tab.is_handbook() {
                    return;
                }
                ui.add_space(5.);
                self.handbook_index(ui);
                ui.add_space(8.);
                let mut scroll = egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt("factory-handbook-pane-article");
                if self.factory.handbook.last_chapter != Some(self.factory.tab) {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                scroll.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.handbook_article(ui, metrics, now);
                    ui.add_space(18.);
                });
            });
        self.render_factory_confirm(&ctx);
    }
    fn handbook_article(
        &mut self,
        ui: &mut egui::Ui,
        metrics: &telemetry::FactoryMetrics,
        now: u64,
    ) {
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
        ui.push_id(("handbook-article", tab), |ui| {
            let c = theme::palette(ui.ctx());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.;
                chapter_glyph(ui, chapter_icon(tab));
                ui.vertical(|ui| {
                    ui.label(RichText::new(label).size(19.).strong());
                    ui.label(RichText::new(description).size(13.).color(c.muted));
                });
            });
            ui.add_space(12.);
            if CHAPTERS.iter().any(|(id, _, _)| *id == tab) {
                self.render_ask_factory(ui);
            }
            match tab {
                FactoryTab::Context => self.render_instructions(ui),
                FactoryTab::Governance => self.render_factory_governance(ui),
                FactoryTab::Automation => self.render_factory_automation(ui),
                FactoryTab::Observability => self.render_factory_observability(ui, metrics, now),
                FactoryTab::DemoTools => self.render_handbook_demo(ui),
                _ => unreachable!(),
            }
        });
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
        handbook_disclosure(
            ui,
            "Ask Factory",
            Some("Preview an instruction or settings change."),
            true,
            |ui| {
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
                let mut preview = action_pill(
                    ui,
                    "Preview change",
                    colors.accent,
                    true,
                    !state.ask.trim().is_empty(),
                )
                .clicked();
                ui.horizontal_wrapped(|ui| {
                    for q in suggestions(tab, &mut self.factory.store) {
                        if action_pill(ui, q, colors.muted, false, true).clicked() {
                            state.ask = q.into();
                            preview = true;
                        }
                    }
                });
                if preview {
                    let change = parse_request(&state.ask);
                    state.proposal = change
                        .as_ref()
                        .and_then(|c| c.preview(&mut self.factory.store));
                    state.reply = match (&state.proposal, change) {
                        (Some(_), _) => "",
                        (None, Some(_)) => "Already configured this way. Nothing changed.",
                        (None, None) => {
                            "No change proposed. Try an example or use the chapter controls."
                        }
                    }
                    .into();
                }
                if state
                    .proposal
                    .as_ref()
                    .is_some_and(|p| !p.fresh(&mut self.factory.store))
                {
                    state.proposal = None;
                    state.reply = "The setting changed. Preview your request again.".into();
                }
                if let Some(p) = state.proposal.clone() {
                    ui.strong("Proposed change");
                    ui.label(p.summary());
                    let apply = ui
                        .horizontal(|ui| {
                            if action_pill(ui, "Cancel", colors.muted, false, true).clicked() {
                                state.proposal = None;
                                state.reply = "Cancelled. Nothing changed.".into();
                            }
                            action_pill(ui, "Apply change", colors.accent, true, true).clicked()
                        })
                        .inner;
                    if apply {
                        state.proposal = None;
                        state.reply.clear();
                        self.review_setting(ui.ctx(), p);
                    }
                } else if !state.reply.is_empty() {
                    ui.label(&state.reply);
                }
            },
        );
    }
    pub(super) fn render_handbook_recovery(&mut self, ui: &mut egui::Ui) {
        handbook_card(ui, "Recovery", |ui| {
            self.handbook_switch(ui, Flag::WorkerRestart);
            self.handbook_switch(ui, Flag::Relaunch);
            ui.add_space(7.);
            if let Some(n) = handbook_choice(
                ui,
                "Retry limit per task",
                self.factory.store.policy.recovery_retry_limit,
                1..=3,
                |n| n.to_string(),
            ) {
                self.request_setting(ui.ctx(), Change::Retry(n));
            }
            ui.add_space(4.);
            ui.label(theme::small(ui, "Only eligible, checkpointed read-only steps can resume. Uncertain outcomes and release gates still need review."))
                .on_hover_text("Recovery requires verified ownership, an unchanged candidate and check receipts. Host actions and releases always need their own consent.");
        });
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
