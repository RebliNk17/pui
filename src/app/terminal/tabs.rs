//! Bounded, window-local shell tabs. Hiding or selecting another tab never drops a PTY.
use super::*;
pub(super) const MAX_TABS: usize = 8;
pub(super) const MAX_TOTAL_TABS: usize = 32;
pub(super) fn consume_activation(ctx: &egui::Context) {
    ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        let space = input.consume_key(egui::Modifiers::NONE, egui::Key::Space);
        if space {
            input
                .events
                .retain(|event| !matches!(event, egui::Event::Text(text) if text == " "));
        }
    });
}
pub(super) fn poll_tab(tab: &mut Tab) {
    if let Some(rx) = &tab.starting {
        match rx.try_recv() {
            Ok(result) => {
                match result {
                    Ok(session) => {
                        let pending = std::mem::take(&mut tab.pending);
                        if let Err(error) = session.send(pending) {
                            tab.error = Some(error);
                        }
                        tab.session = Some(session);
                    }
                    Err(error) => tab.error = Some(error),
                }
                tab.starting = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                tab.starting = None;
                tab.error = Some("Could not start terminal.".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    blocks::sync_running_block(tab);
}

impl Terminals {
    pub(in crate::app) fn total_tabs(&self) -> usize {
        self.projects
            .values()
            .map(|project| project.tabs.len())
            .sum::<usize>()
            + self.restored_roots.len()
    }
    pub(super) fn owns_focus(&self, ctx: &egui::Context) -> bool {
        let input = self
            .projects
            .get(&self.root)
            .and_then(Project::active)
            .map(Tab::input_id);
        let find_id = self.find.open.then(find::TerminalFind::input_id);
        ctx.memory(|memory| {
            memory.focused().map_or_else(
                || {
                    input.is_some_and(|id| memory.had_focus_last_frame(id))
                        || find_id.is_some_and(|id| memory.had_focus_last_frame(id))
                        || self
                            .controls
                            .iter()
                            .any(|id| memory.had_focus_last_frame(*id))
                },
                |id| Some(id) == input || Some(id) == find_id || self.controls.contains(&id),
            )
        })
    }
    pub(super) fn surrender_focus(&self, ctx: &egui::Context) {
        if self.owns_focus(ctx) {
            ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
        }
    }
    pub(super) fn select_tab(&mut self, ctx: &egui::Context, index: usize) {
        let Some(project) = self.projects.get_mut(&self.root) else {
            return;
        };
        if index >= project.tabs.len() {
            return;
        }
        capture::clear(ctx);
        project.selected = index;
        self.find.invalidate();
        self.focus = true;
        project.tabs[index].focus(ctx);
    }
    pub(in crate::app) fn focus_tab_by_id(&mut self, ctx: &egui::Context, tab_id: &str) -> bool {
        if tab_id.is_empty() {
            return false;
        }
        if let Some(index) = self
            .projects
            .get(&self.root)
            .and_then(|project| project.tabs.iter().position(|tab| tab.tab_id == tab_id))
        {
            self.open = true;
            self.select_tab(ctx, index);
            ctx.request_repaint();
            return true;
        }
        let found = self.projects.iter().find_map(|(root, project)| {
            project
                .tabs
                .iter()
                .position(|tab| tab.tab_id == tab_id)
                .map(|index| (root.clone(), index))
        });
        let Some((root, index)) = found else {
            return false;
        };
        if self.root != root {
            capture::clear(ctx);
            self.root = root;
            self.confirm_stop = None;
        }
        self.open = true;
        self.select_tab(ctx, index);
        ctx.request_repaint();
        true
    }
    pub(super) fn close_tab(&mut self, ctx: &egui::Context, root: &Path, id: u64) {
        let Some(project) = self.projects.get_mut(root) else {
            return;
        };
        let Some(index) = project.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        project.tabs.remove(index);
        project.selected = if index < project.selected {
            project.selected - 1
        } else {
            project.selected.min(project.tabs.len().saturating_sub(1))
        };
        capture::clear(ctx);
        self.find.invalidate();
        // Keep an empty group so a deliberately closed final tab never
        // implicitly spawns on show(), unlike a never-opened project.
        if self.root == root {
            if let Some(tab) = project.active() {
                tab.focus(ctx);
            }
            self.focus = true;
        }
    }
    pub(super) fn tab_inputs(&mut self, ctx: &egui::Context) {
        if !self.owns_focus(ctx)
            || self.confirm_stop.is_some()
            || egui::Popup::is_any_open(ctx)
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
        {
            return;
        }
        let project = self.projects.get(&self.root);
        let count = project.map_or(0, |project| project.tabs.len());
        let mut selected = project.map_or(0, |project| project.selected);
        let mut changed = false;
        let mut open_find = false;
        let toolbar = ctx.memory(|memory| {
            memory.focused().map_or_else(
                || {
                    self.controls
                        .iter()
                        .any(|id| memory.had_focus_last_frame(*id))
                },
                |id| self.controls.contains(&id),
            )
        });
        let find_focused = self.find.open
            && ctx.memory(|memory| {
                memory.focused() == Some(find::TerminalFind::input_id())
                    || memory.had_focus_last_frame(find::TerminalFind::input_id())
            });
        let mut escaped = false;
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    ..
                } = event
                else {
                    return true;
                };
                if *key == egui::Key::F {
                    let shortcut = if cfg!(target_os = "macos") {
                        modifiers.mac_cmd && !modifiers.ctrl && !modifiers.alt && !modifiers.shift
                    } else {
                        modifiers.ctrl && modifiers.shift && !modifiers.alt
                    };
                    if shortcut {
                        open_find = true;
                        return false;
                    }
                }
                if *key != egui::Key::Tab || !modifiers.ctrl || modifiers.alt || modifiers.mac_cmd {
                    return true;
                }
                if count > 0 {
                    selected = if modifiers.shift {
                        (selected + count - 1) % count
                    } else {
                        (selected + 1) % count
                    };
                    changed = true;
                }
                false
            });
            // Focused terminal surfaces own these chords before inline approvals.
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter);
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::Backspace);
            if toolbar && !find_focused {
                escaped = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            }
        });
        if open_find {
            self.find.open();
        }
        if escaped && let Some(tab) = self.projects.get(&self.root).and_then(Project::active) {
            if self.find.open {
                self.find.close();
            }
            tab.focus(ctx);
            self.focus = true;
        }
        if changed {
            self.select_tab(ctx, selected);
        }
    }

    pub(super) fn top_tab_strip(&mut self, ui: &mut egui::Ui, demo: bool, max_strip_width: f32) {
        let colors = theme::palette(ui.ctx());
        let enabled = prompt_ui::keyboard_available(ui) && !egui::Popup::is_any_open(ui.ctx());
        let Some(project) = self.projects.get(&self.root) else {
            let can_add = self.can_start();
            let plus = chrome::new_shell_icon(ui, enabled && can_add);
            self.controls.push(plus.id);
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    egui::Id::new("terminal-tab-add"),
                    (plus.id, plus.rect, plus.enabled()),
                );
            });
            if plus.clicked() {
                consume_activation(ui.ctx());
                self.start(ui.ctx(), demo);
                self.focus = true;
            }
            return;
        };

        let can_add = project.tabs.len() < MAX_TABS && self.total_tabs() < MAX_TOTAL_TABS;
        let can_close_tabs = project.tabs.len() > 1;
        let mut select = None;
        let mut close = None;

        let scroll_max_w = (max_strip_width - 30.0).max(48.0);
        egui::ScrollArea::horizontal()
            .id_salt(("terminal-tabs", &self.root))
            .max_width(scroll_max_w)
            .max_height(28.0)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([true, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (index, tab) in project.tabs.iter().enumerate() {
                        let selected = project.selected == index;
                        let outcome = chrome::tab_chip(ui, tab, selected, can_close_tabs, enabled);
                        self.controls.push(outcome.response.id);
                        if let Some(cid) = outcome.close_id {
                            self.controls.push(cid);
                        }
                        if selected && self.focus {
                            outcome.response.scroll_to_me(Some(Align::Center));
                        }
                        if outcome.clicked {
                            select = Some(index);
                        }
                        if outcome.close_clicked {
                            close = Some((tab.id, tab.running()));
                        }
                        if outcome.response.has_focus() {
                            ui.memory_mut(|memory| {
                                memory.set_focus_lock_filter(
                                    outcome.response.id,
                                    egui::EventFilter {
                                        escape: true,
                                        ..Default::default()
                                    },
                                )
                            });
                        }
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                egui::Id::new(("terminal-tab", index)),
                                (outcome.response.id, outcome.response.rect, tab.id),
                            )
                        });
                    }
                    if project.tabs.is_empty() {
                        ui.label(RichText::new("No open shells").size(11.0).color(colors.dim));
                    }
                });
            });

        let plus = chrome::new_shell_icon(ui, enabled && can_add);
        self.controls.push(plus.id);
        if plus.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    plus.id,
                    egui::EventFilter {
                        escape: true,
                        ..Default::default()
                    },
                )
            });
        }
        let add = plus.clicked();
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::new("terminal-tab-add"),
                (plus.id, plus.rect, plus.enabled()),
            );
        });

        if select.is_some() || add || close.is_some() {
            // Enter/Space activating a toolbar button is UI input, never a
            // carriage return/literal space for the newly selected PTY.
            consume_activation(ui.ctx());
        }
        if let Some(index) = select {
            self.select_tab(ui.ctx(), index);
        }
        if add {
            self.start(ui.ctx(), demo);
            self.focus = true;
        }
        if let Some((id, running)) = close {
            if running {
                self.confirm_stop = Some((self.root.clone(), id));
            } else {
                let root = self.root.clone();
                self.close_tab(ui.ctx(), &root, id);
            }
        }
    }
}

#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod tests;
