//! Task-first navigation. An intent, not a run, owns the selection (drafts have no run).
use super::*;
use crate::factory::{handoffs::TaskState, intent::Intent};
use std::collections::HashMap;

#[cfg(test)]
mod interaction_tests;
mod links;
pub(super) mod rail;
mod record;

const PHASES: [&str; 6] = [
    "Queue",
    "Plan & design",
    "Build",
    "Verification",
    "Release",
    "History",
];
const STATES: [TaskState; 9] = [
    TaskState::Draft,
    TaskState::Queued,
    TaskState::Running,
    TaskState::NeedsHuman,
    TaskState::Interrupted,
    TaskState::Blocked,
    TaskState::Failed,
    TaskState::Cancelled,
    TaskState::Shipped,
];

#[derive(Default)]
pub(in crate::app::factory) struct DeskState {
    pub(in crate::app::factory) selected: Option<String>,
    pub(in crate::app::factory) detail_open: bool,
    search: String,
    filter: Option<TaskState>,
    filter_cursor: usize,
    filter_prefix: String,
    prefix_at: f64,
    focus_back: bool,
    focus_row: bool,
    link_edit: Option<links::LinkEdit>,
    pub(in crate::app::factory) board: bool,
}
impl DeskState {
    pub(in crate::app::factory) fn select_linked_task(&mut self, id: &str) {
        self.selected = Some(id.to_owned());
        self.detail_open = true;
        self.board = false;
        self.search.clear();
        self.filter = None;
    }
}
struct Row {
    id: String,
    title: String,
    status: TaskState,
    phase: usize,
    location: String,
    run: Option<String>,
}
fn phase(status: IntentStatus, cap: Option<Capability>) -> usize {
    match status {
        IntentStatus::Draft | IntentStatus::Queued => 0,
        IntentStatus::Cancelled | IntentStatus::Shipped => 5,
        _ => match cap {
            Some(Capability::Understand | Capability::Plan | Capability::Design) => 1,
            Some(Capability::Build) => 2,
            Some(Capability::Evaluate | Capability::Secure) => 3,
            Some(Capability::Release | Capability::Operate) => 4,
            None if status == IntentStatus::Failed => 5,
            None => 0,
        },
    }
}
fn rows(factory: &Factory) -> Vec<Row> {
    let runs: HashMap<_, _> = factory
        .store
        .runs
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    let query = factory.desk.search.trim().to_lowercase();
    factory
        .store
        .intents
        .iter()
        .filter_map(|i| {
            let run = i
                .active_run_id
                .as_deref()
                .and_then(|id| runs.get(id))
                .copied()
                .filter(|r| r.intent_id == i.id);
            let status = TaskState::of(i.status, run);
            if factory.desk.filter.is_some_and(|filter| filter != status) {
                return None;
            }
            let cap = run.and_then(FactoryRun::current_capability);
            let p = phase(i.status, cap);
            let location = match (i.status, run, cap) {
                (IntentStatus::Draft | IntentStatus::Queued, _, _) if i.waiting_on_tasks() => {
                    format!(
                        "Waiting on {}",
                        i.prerequisites.iter().find(|l| !l.met).unwrap().source
                    )
                }
                (IntentStatus::Shipped, _, _) => "Completed".to_owned(),
                (_, Some(r), Some(c)) => format!(
                    "{} · {}/{}",
                    c.label(),
                    r.current_stage_idx + 1,
                    r.stages.len()
                ),
                (IntentStatus::Queued, None, _) => factory
                    .store
                    .blueprint(&i.blueprint_id)
                    .and_then(|b| b.capabilities.first())
                    .map_or_else(
                        || "Waiting to start".into(),
                        |c| format!("Next: {}", c.label()),
                    ),
                (_, None, _) => "No run".into(),
                _ => i.status.label().into(),
            };
            (query.is_empty()
                || [
                    &i.id,
                    &i.title,
                    &i.objective,
                    status.label(),
                    PHASES[p],
                    &location,
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&query)))
            .then(|| Row {
                id: i.id.clone(),
                title: i.title.clone(),
                status,
                phase: p,
                location,
                run: run.map(|r| r.id.clone()),
            })
        })
        .collect()
}
// A stored objective can be a pasted conversation, a link or several pages.
// The masthead is only a preview; the exact original remains in its disclosure.
fn objective_preview(objective: &str) -> String {
    let mut text = String::new();
    let meaningful = objective
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let line = meaningful
        .clone()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            !line.contains("://")
                && !lower.starts_with("use browser mcp")
                && !lower.starts_with("see link")
        })
        .or_else(|| meaningful.into_iter().find(|line| !line.contains("://")))
        .unwrap_or_default();
    for word in line.split_whitespace() {
        if word.contains("https://") || word.contains("http://") {
            continue;
        }
        if text.chars().count() + word.chars().count() + usize::from(!text.is_empty()) > 145 {
            if text.is_empty() {
                text.extend(word.chars().take(140));
            }
            text.push('…');
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(word);
    }
    if text.is_empty() {
        "See the original request for details.".into()
    } else {
        text
    }
}
fn choose(factory: &mut Factory, row: Option<&Row>) {
    factory.desk.selected = row.map(|r| r.id.clone());
    factory.selected_run = row.and_then(|r| r.run.clone());
}
impl Pui {
    pub(super) fn task_desk(&mut self, ui: &mut egui::Ui) {
        let wide = ui.available_width() > 760.;
        if wide {
            let width = ui.available_width();
            egui::SidePanel::left("factory-approved-task-rail")
                .resizable(true)
                .default_width(340.)
                .width_range(235. ..=width * 0.42)
                .frame(egui::Frame::NONE.fill(theme::palette(ui.ctx()).surface))
                .show_inside(ui, |ui| self.task_list(ui));
            self.task_detail(ui, (width * 0.03).clamp(20., 48.) as i8, false);
        } else if self.factory.desk.detail_open {
            self.task_detail(ui, 16, true);
        } else {
            egui::Frame::NONE
                .fill(theme::palette(ui.ctx()).surface)
                .show(ui, |ui| self.task_list(ui));
        }
        if ui.is_enabled() {
            self.task_link_editor(ui.ctx());
            self.render_factory_confirm(ui.ctx());
        }
    }
    fn task_detail(&mut self, ui: &mut egui::Ui, inset: i8, narrow: bool) {
        let c = theme::palette(ui.ctx());
        let Some(intent) = self
            .factory
            .store
            .intents
            .iter()
            .find(|i| Some(&i.id) == self.factory.desk.selected.as_ref())
            .cloned()
        else {
            egui::Frame::NONE.inner_margin(inset).show(ui, |ui| {
                if narrow && action_pill(ui, "‹ Task list", c.muted, false, true).clicked() {
                    self.factory.desk.detail_open = false;
                    self.factory.desk.focus_row = true;
                }
                ui.label("Select a task to inspect its progress.");
            });
            return;
        };
        // The task's run pointer alone is not enough: never display another intent's evidence or actions.
        let run = self
            .factory
            .store
            .runs
            .iter()
            .find(|r| Some(&r.id) == intent.active_run_id.as_ref() && r.intent_id == intent.id)
            .cloned();
        self.factory.selected_run = run.as_ref().map(|r| r.id.clone());
        egui::ScrollArea::vertical()
            .animated(rail::allow_motion(ui))
            .id_salt(("factory-task-detail", &intent.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = (ui.available_width() - 2. * f32::from(inset)).clamp(1., 1210.);
                let rect = ui.available_rect_before_wrap();
                let x = rect.center().x - width * 0.5;
                let content = egui::Rect::from_min_max(egui::pos2(x, rect.top() + f32::from(inset)), egui::pos2(x + width, rect.bottom()));
                ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(8., 4.);
                if narrow {
                    let back = action_pill(ui, "‹ Task list", c.muted, false, true);
                    if std::mem::take(&mut self.factory.desk.focus_back) { back.request_focus(); }
                    if back.clicked() {
                        self.factory.desk.detail_open = false;
                        self.factory.desk.focus_row = true;
                    }
                    ui.add_space(9.);
                }
                let state = TaskState::of(intent.status, run.as_ref());
                let cap = run.as_ref().and_then(FactoryRun::current_capability);
                ui.label(theme::caption(
                    ui,
                    format!(
                        "TASKS  /  {}  /  {}",
                        PHASES[phase(intent.status, cap)].to_uppercase(),
                        intent.id
                    ),
                ));
                ui.add_space(7.);
                let title_size = (ui.ctx().screen_rect().width() * 0.023).clamp(24., 38.);
                ui.add(egui::Label::new(RichText::new(&intent.title).size(title_size).strong().color(c.text)).wrap());
                ui.add_space(4.);
                let preview = objective_preview(&intent.objective);
                let mut text = egui::text::LayoutJob::simple(preview, FontId::proportional(14.), c.muted, ui.available_width().min(610.));
                text.wrap.max_rows = 2;
                let truncated = intent.objective.trim() != text.text;
                ui.label(ui.fonts(|fonts| fonts.layout_job(text)));
                if truncated && ui.link("Read full request").clicked() {
                    ui.data_mut(|d| d.insert_temp(egui::Id::new(("desk-reveal-brief", &intent.id)), true));
                }
                ui.add_space(8.);
                ui.horizontal_wrapped(|ui| {
                    status_pill(ui, state.label(), rail::tone(state, c));
                    if let (Some(r), Some(cap)) = (&run, cap) {
                        ui.label(RichText::new(format!(
                            "{} · {}/{}", cap.label(), r.current_stage_idx + 1, r.stages.len()
                        )).monospace().size(11.).color(c.muted));
                    }
                    desk_metadata(ui, Icon::Details, self.factory.store.blueprint(&intent.blueprint_id)
                        .map_or(intent.blueprint_id.as_str(), |b| b.name.as_str()));
                    desk_metadata(ui, Icon::Shield, intent.autonomy.label());
                    if !intent.attachments.is_empty() && ui.small_button(format!("{} attached {}", intent.attachments.len(), if intent.attachments.len() == 1 { "file" } else { "files" })).clicked() {
                        ui.data_mut(|d| d.insert_temp(egui::Id::new(("desk-reveal-brief", &intent.id)), true));
                    }
                });
                ui.add_space(18.);
                self.desk_actions(ui, &intent, run.as_ref(), state);
                ui.add_space(19.);
                if let Some(r) = &run {
                    self.desk_run_record(ui, r, &intent);
                } else {
                    ui.label(theme::small(ui, "No run evidence for this task yet."));
                    self.desk_task_links(ui, &intent);
                }
                ui.push_id(&intent.id, |ui| {
                    let reveal = ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::new(("desk-reveal-brief", &intent.id))));
                    let brief = desk_fold(ui, "Original request", "original-request", reveal, |ui| {
                        task_brief(
                            ui,
                            &intent,
                            self.factory.store_dir.as_deref(),
                            self.factory_file_io_blocked(),
                        );
                        ui.collapsing("Factory instructions at creation", |ui| {
                            match intent.factory_default_brief.as_deref() {
                                None => {
                                    ui.label("No Factory brief was recorded for this task.");
                                }
                                Some("") => {
                                    ui.label("The default brief was empty at creation.");
                                }
                                Some(brief) => crate::markdown::show(ui, brief),
                            }
                        });
                        if action_pill(ui, "Create a follow-up task", c.accent, false, true)
                            .on_hover_text("Review a new draft; the original task stays unchanged.")
                            .clicked()
                            && let Err(err) = self.review_task_follow_up(&intent.id)
                        {
                            self.factory.error = Some(err);
                        }
                    });
                    if reveal == Some(true) {
                        brief.request_focus();
                        brief.scroll_to_me(Some(Align::Min));
                    }
                    if let Some(source) = intent.follow_up_of.as_ref() {
                        let exists = self.factory.store.intents.iter().any(|i| &i.id == source);
                        if ui
                            .add_enabled(
                                exists,
                                egui::Button::new(format!("Follow-up from {source}")),
                            )
                            .clicked()
                        {
                            self.factory.desk.select_linked_task(source);
                        }
                    }
                    self.previous_run_conversations(ui, &intent);
                    desk_fold(ui, "Run history", "run-history", None, |ui| {
                        let mut has = false;
                        for prior in self.factory.store.runs.iter().rev().filter(|r|r.intent_id==intent.id && Some(&r.id)!=intent.active_run_id.as_ref()) {
                            has=true;
                            ui.collapsing(format!("Earlier run · {} · {}",prior.id,prior.status.label()),|ui|{
                                ui.label("Historical record only. Not current evidence or release consent.");
                                if let Some(branch) = &prior.branch { ui.monospace(branch); }
                                if let Some(err) = &prior.error { ui.label(err); }
                                for (idx,s) in prior.stages.iter().enumerate(){ui.label(format!("{} · {} · {} · attempt {}",idx+1,s.capability.label(),s.status.label(),s.attempt));}
                                record::evidence(ui,&prior.evidence);record::historical(ui,prior);
                            });
                        }
                        for e in self.factory.store.audit.iter().rev().filter(|e| {
                            e.intent_id.as_ref() == Some(&intent.id)
                                || (e.intent_id.is_none()
                                    && e.run_id.as_ref().is_some_and(|id| {
                                        self.factory
                                            .store
                                            .runs
                                            .iter()
                                            .any(|r| &r.id == id && r.intent_id == intent.id)
                                    }))
                        }) {
                            has = true;
                            ui.label(format!(
                                "{} · {} · {}",
                                crate::transcript::time_label(
                                    (e.timestamp.saturating_mul(1000))
                                        .try_into()
                                        .unwrap_or(i64::MAX)
                                ),
                                e.actor.label(),
                                e.summary
                            ));
                        }
                        if !has {
                            ui.label("No retained events for this task.");
                        }
                    });
                });
                ui.add_space(60.);
                });
            });
    }
}
fn desk_metadata(ui: &mut egui::Ui, icon: Icon, text: &str) {
    let c = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(13.), Sense::hover());
        icons::draw(ui, rect, icon, c.muted);
        ui.label(RichText::new(text).size(12.).color(c.muted));
    });
}
fn desk_fold(
    ui: &mut egui::Ui,
    title: &str,
    salt: &str,
    open: Option<bool>,
    body: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let c = theme::palette(ui.ctx());
    let id = ui.make_persistent_id(salt);
    let mut fold =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    if let Some(open) = open {
        fold.set_open(open);
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 43.), Sense::hover());
    let response = ui.interact(rect, id.with("header"), Sense::click());
    if response.clicked() {
        fold.toggle(ui);
    }
    let painter = ui.painter_at(rect);
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1., c.border));
    if response.hovered() || response.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.),
            5.,
            Stroke::new(
                1.,
                if response.has_focus() {
                    c.accent
                } else {
                    c.border
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    painter.text(
        egui::pos2(rect.left() + 4., rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.),
        c.text,
    );
    let button = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 13., rect.center().y),
        Vec2::splat(16.),
    );
    painter.rect_stroke(
        button,
        5.,
        Stroke::new(1., c.border),
        egui::StrokeKind::Inside,
    );
    let mark = if fold.is_open() { c.accent } else { c.muted };
    painter.hline(
        button.center().x - 4. ..=button.center().x + 4.,
        button.center().y,
        Stroke::new(1., mark),
    );
    if !fold.is_open() {
        painter.vline(
            button.center().x,
            button.center().y - 4. ..=button.center().y + 4.,
            Stroke::new(1., mark),
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, fold.is_open(), title)
    });
    fold.show_body_unindented(ui, |ui| {
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 4,
                right: 4,
                top: 0,
                bottom: 16,
            })
            .show(ui, body);
    });
    response
}
fn task_brief(
    ui: &mut egui::Ui,
    i: &Intent,
    store_dir: Option<&std::path::Path>,
    io_blocked: Option<&str>,
) {
    ui.strong("Intent");
    ui.add(egui::Label::new(&i.objective).wrap().selectable(true));
    ui.label(format!(
        "Source: {} · Risk: {}",
        if i.from_session {
            format!("Chat · {}", i.trigger.label())
        } else if let Some(src) = &i.follow_up_of {
            format!("Follow-up from {src} · {}", i.trigger.label())
        } else {
            i.trigger.label()
        },
        i.risk_tier.label()
    ));
    ui.label(format!("Repository: {}", i.repo.display()));
    ui.label(format!(
        "Budget cap: ${:.2} · PR review: {}",
        i.budget_usd,
        if i.open_pr_on_release {
            "Requested; separate consent required"
        } else {
            "Not requested"
        }
    ));
    attachments::brief(ui, store_dir, i, io_blocked);
    if !i.design_rules.is_empty() {
        ui.strong("Task-specific design rules");
        ui.label(&i.design_rules);
    }
    for (name, value) in [("Constraints", &i.constraints), ("Non-goals", &i.non_goals)] {
        if !value.is_empty() {
            ui.strong(name);
            ui.label(value);
        }
    }
    ui.strong("Acceptance criteria & frozen checks");
    if i.acceptance_criteria.is_empty() {
        ui.label(theme::small(ui, "No criteria or checks recorded."));
    }
    for criterion in &i.acceptance_criteria {
        ui.label(format!(
            "{} · {}{}",
            criterion.id,
            criterion.description,
            if criterion.holdout {
                " (Evaluate only)"
            } else {
                ""
            }
        ));
        if let Some(command) = &criterion.command {
            ui.monospace(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_keep_drafts_and_reject_cross_task_run_links() {
        let mut f = Factory::default();
        let a = Intent::new(
            "Draft",
            "First objective",
            "/fixture".into(),
            "feature-delivery",
            1,
        );
        let mut b = Intent::new(
            "Other",
            "Second objective",
            "/fixture".into(),
            "feature-delivery",
            1,
        );
        let r = FactoryRun::from_intent(&a, &f.store.blueprints[0], 1);
        b.active_run_id = Some(r.id.clone());
        f.store.runs.push(r);
        f.store.intents.extend([a, b]);
        assert_eq!(rows(&f).len(), 2);
        f.desk.search = "second".into();
        let result = rows(&f);
        assert_eq!(result.len(), 1);
        assert!(result[0].run.is_none());
        choose(&mut f, result.first());
        assert_eq!(f.desk.selected.as_ref(), Some(&result[0].id));
        assert!(f.selected_run.is_none());
        f.desk.filter = Some(TaskState::Shipped);
        let result = rows(&f);
        choose(&mut f, result.first());
        assert!(f.desk.selected.is_none());
    }
}
