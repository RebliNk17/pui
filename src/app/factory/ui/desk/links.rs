//! Task handoffs are configured by stable task IDs, never by a row index or label.
use super::*;
use crate::factory::handoffs::{MILESTONES, TaskState};

#[derive(Clone)]
pub(super) enum LinkEdit {
    Connect {
        owner: String,
        source: String,
        target: String,
        milestone: TaskState,
        auto: bool,
        fresh: bool,
    },
    Unlink {
        owner: String,
        source: String,
        target: String,
        milestone: TaskState,
    },
}
fn eligible(t: &Intent) -> bool {
    matches!(t.status, IntentStatus::Draft | IntentStatus::Queued) && t.active_run_id.is_none()
}
fn task_name(store: &FactoryStore, id: &str) -> String {
    store.intents.iter().find(|t| t.id == id).map_or_else(
        || format!("Unavailable task · {id}"),
        |t| format!("{} · {}", t.title, t.id),
    )
}
fn picker<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    title: &str,
    value: &mut T,
    choices: &[(T, String)],
) {
    ui.label(theme::small(ui, title));
    let text = choices
        .iter()
        .find(|(v, _)| v == value)
        .map_or("Unavailable", |(_, s)| s.as_str());
    let b = prompt_ui::button(ui, text, prompt_ui::Button::Secondary, !choices.is_empty());
    egui::Popup::menu(&b)
        .frame(prompt_ui::popup(ui.ctx()))
        .show(|ui| {
            theme::menu_controls(ui);
            egui::ScrollArea::vertical()
                .max_height(220.)
                .show(ui, |ui| {
                    for (v, name) in choices {
                        if ui.selectable_label(value == v, name).clicked() {
                            *value = v.clone();
                            ui.close();
                        }
                    }
                });
        });
}
impl Pui {
    pub(super) fn desk_task_links(&mut self, ui: &mut egui::Ui, task: &Intent) {
        let count = task.prerequisites.len()
            + self
                .factory
                .store
                .intents
                .iter()
                .flat_map(|t| &t.prerequisites)
                .filter(|l| l.source == task.id)
                .count();
        let store = &self.factory.store;
        let targets: Vec<_> = store
            .intents
            .iter()
            .filter(|t| eligible(t))
            .map(|t| t.id.clone())
            .collect();
        let target = if eligible(task) {
            Some(task.id.clone())
        } else {
            targets.first().cloned()
        };
        let source = target.as_ref().and_then(|id| {
            if id != &task.id {
                Some(task.id.clone())
            } else {
                store
                    .intents
                    .iter()
                    .find(|i| &i.id != id)
                    .map(|i| i.id.clone())
            }
        });
        let can_connect = target.is_some() && source.is_some();
        let c = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Task links")
                    .size(12.5)
                    .strong()
                    .color(c.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let plus = ui
                    .add_enabled_ui(can_connect, |ui| {
                        icons::button(ui, Icon::Plus, "Connect tasks…")
                    })
                    .inner
                    .on_disabled_hover_text(
                        "Create another draft or queued task first to link dependencies.",
                    );
                if plus.clicked()
                    && let (Some(source), Some(target)) = (source, target)
                {
                    self.factory.desk.link_edit = Some(LinkEdit::Connect {
                        owner: task.id.clone(),
                        source,
                        target,
                        milestone: TaskState::Shipped,
                        auto: false,
                        fresh: true,
                    });
                }
                ui.label(
                    RichText::new(count.to_string())
                        .size(11.)
                        .monospace()
                        .color(c.dim),
                );
            });
        });
        ui.add_space(4.);
        super::record::card(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.task_links(ui, task);
        });
    }
    fn task_links(&mut self, ui: &mut egui::Ui, task: &Intent) {
        let mut jump = None;
        let store = &self.factory.store;
        for link in &task.prerequisites {
            ui.horizontal_wrapped(|ui| {
                ui.label(if link.met {
                    "Condition met:"
                } else {
                    "Waiting for:"
                });
                if ui.link(task_name(store, &link.source)).clicked() {
                    jump = Some(link.source.clone())
                }
                ui.label(link.milestone.label());
                if eligible(task)
                    && action_pill(ui, "Unlink…", theme::palette(ui.ctx()).red, false, true)
                        .clicked()
                {
                    self.factory.desk.link_edit = Some(LinkEdit::Unlink {
                        owner: task.id.clone(),
                        source: link.source.clone(),
                        target: task.id.clone(),
                        milestone: link.milestone,
                    });
                }
            });
        }
        let mut outgoing = false;
        for t in &store.intents {
            for link in t.prerequisites.iter().filter(|l| l.source == task.id) {
                outgoing = true;
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Unblocks when {}:", link.milestone.label()));
                    if ui.link(task_name(store, &t.id)).clicked() {
                        jump = Some(t.id.clone());
                    }
                });
            }
        }
        if task.prerequisites.is_empty() && !outgoing {
            ui.label(theme::small(ui, "No connected tasks."));
        }
        if !task.prerequisites.is_empty() && eligible(task) {
            let mode = if task.auto_handoff && self.factory.admissions.contains_key(&task.id) {
                "Starts when every condition is met and a lane is free."
            } else {
                "Manual start: review and start when every condition is met."
            };
            ui.label(theme::small(ui, mode));
        }
        if let Some(id) = jump {
            self.factory.desk.select_linked_task(&id);
        }
    }
    pub(super) fn task_link_editor(&mut self, ctx: &egui::Context) {
        let Some(mut edit) = self.factory.desk.link_edit.take() else {
            return;
        };
        let owner = match &edit {
            LinkEdit::Connect { owner, .. } | LinkEdit::Unlink { owner, .. } => owner,
        };
        if self.factory.desk.selected.as_ref() != Some(owner) {
            return;
        }
        let outcome = match &mut edit {
            LinkEdit::Connect {
                source,
                target,
                milestone,
                auto,
                fresh,
                ..
            } => {
                let store = &self.factory.store;
                let all: Vec<_> = store
                    .intents
                    .iter()
                    .map(|t| (t.id.clone(), task_name(store, &t.id)))
                    .collect();
                let targets: Vec<_> = all
                    .iter()
                    .filter(|(id, _)| store.intents.iter().any(|t| &t.id == id && eligible(t)))
                    .cloned()
                    .collect();
                let opts: Vec<_> = MILESTONES
                    .iter()
                    .map(|s| (*s, s.label().to_owned()))
                    .collect();
                let response = prompt_ui::modal(
                    ctx,
                    egui::Id::new("factory-task-link-editor"),
                    440.,
                    |ui| {
                        prompt_ui::heading(
                            ui,
                            "Connect tasks",
                            "Choose a milestone that must be reached before another task can start. No files, privileges or release approvals are transferred.",
                        );
                        picker(ui, "Wait for task", source, &all);
                        picker(ui, "To reach", milestone, &opts);
                        let before = target.clone();
                        picker(ui, "Then unlock", target, &targets);
                        if before != *target {
                            *auto = false;
                        }
                        prompt_ui::compact_toggle_row(
                            ui,
                            auto,
                            "Start automatically when a lane is free",
                        );
                        let err = store.validate_task_link(source, target, *milestone).err();
                        if let Some(err) = &err {
                            prompt_ui::note(ui, err)
                        } else {
                            prompt_ui::note(
                                ui,
                                if *auto {
                                    "Applies to all prerequisites on this receiving task. Requires a live authorized chat at dispatch; reopening does not grant permission."
                                } else {
                                    "Mark ready for manual start once ALL conditions have been met."
                                },
                            );
                        }
                        confirmations::actions(
                            ui,
                            "Cancel",
                            "Save connection",
                            false,
                            err.is_none(),
                            *fresh,
                        )
                    },
                );
                *fresh = false;
                if response.should_close()
                    || matches!(response.inner, Some(confirmations::Choice::Cancel))
                {
                    return;
                }
                response
                    .inner
                    .map(|_| self.connect_factory_tasks(source, target, *milestone, *auto))
            }
            LinkEdit::Unlink {
                source,
                target,
                milestone,
                ..
            } => {
                let description = format!(
                    "Remove the requirement that {} reaches {}? Automatic start for the receiving task will be turned off.",
                    task_name(&self.factory.store, source),
                    milestone.label()
                );
                match confirmations::Dialog::new(
                    "factory-unlink",
                    "Remove task connection?",
                    &description,
                    "Keep connection",
                    "Remove connection",
                )
                .show(ctx, |_| {})
                {
                    Some(confirmations::Choice::Confirm) => {
                        Some(self.unlink_factory_tasks(source, target, *milestone))
                    }
                    Some(confirmations::Choice::Cancel) => return,
                    None => None,
                }
            }
        };
        match outcome {
            Some(Ok(())) => self.factory.notice = Some("Task connections updated.".into()),
            Some(Err(e)) => self.factory.error = Some(e),
            None => self.factory.desk.link_edit = Some(edit),
        }
    }
}
