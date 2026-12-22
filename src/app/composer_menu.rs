//! The composer's + menu and Environment control, plus the menu rows they share.
use super::*;

pub(super) struct Item<'a> {
    pub icon: Icon,
    pub label: &'a str,
    /// Quiet text at the right edge, such as the key that does the same thing.
    pub trailing: &'a str,
    pub selected: bool,
    /// Why this row cannot be chosen; shown on hover.
    pub disabled: Option<&'a str>,
}

/// Opens upward from a composer control and stays inside the chat pane.
pub(super) fn popup(
    ui: &egui::Ui,
    anchor: &egui::Response,
    width: f32,
    content: impl FnOnce(&mut egui::Ui),
) {
    let width = width.min((ui.ctx().screen_rect().width() - 32.0).max(120.0));
    egui::Popup::menu(anchor)
        .anchor(composer_toolbar::fit_anchor(
            anchor.rect,
            width,
            ui.clip_rect(),
        ))
        .align(egui::emath::RectAlign::TOP_START)
        .align_alternatives(&[])
        .gap(6.0)
        .width(width)
        .frame(prompt_ui::popup(ui.ctx()).inner_margin(5))
        .show(|ui| {
            theme::menu_controls(ui);
            ui.set_width(width - 12.0);
            content(ui);
        });
}

pub(super) fn item(ui: &mut egui::Ui, item: Item<'_>) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let enabled = item.disabled.is_none();
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 30.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, 6, colors.hover);
    }
    icons::draw(
        ui,
        egui::Rect::from_center_size(
            egui::pos2(rect.left() + 17.0, rect.center().y),
            Vec2::splat(14.0),
        ),
        item.icon,
        if enabled { colors.muted } else { colors.dim },
    );
    let mut right = rect.right() - 9.0;
    if item.selected {
        icons::draw(
            ui,
            egui::Rect::from_center_size(
                egui::pos2(right - 6.0, rect.center().y),
                Vec2::splat(12.0),
            ),
            Icon::Check,
            colors.accent,
        );
        right -= 18.0;
    } else if !item.trailing.is_empty() {
        let galley = ui.painter().layout_no_wrap(
            item.trailing.into(),
            FontId::proportional(12.0),
            colors.muted,
        );
        right -= galley.size().x;
        ui.painter().galley(
            egui::pos2(right, rect.center().y - galley.size().y / 2.0),
            galley,
            colors.muted,
        );
        right -= 8.0;
    }
    new_chat::project_picker::paint_text(
        ui,
        item.label,
        egui::Rect::from_min_max(
            egui::pos2(rect.left() + 33.0, rect.top()),
            egui::pos2(right, rect.bottom()),
        ),
        12.5,
        if enabled { colors.text } else { colors.dim },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            enabled,
            item.selected,
            item.label,
        )
    });
    match item.disabled {
        Some(reason) => response.on_hover_text(reason),
        None => response.on_hover_cursor(egui::CursorIcon::PointingHand),
    }
}

impl Pui {
    pub(super) fn composer_add_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        let id = composer_text::widget_id(ctx, "composer-add");
        let button = ui.interact(rect, id, Sense::click());
        let open = egui::Popup::is_id_open(ctx, egui::Popup::default_response_id(&button));
        let colors = theme::palette(ctx);
        let hot = open || button.hovered() || button.has_focus();
        if hot {
            ui.painter().rect_filled(rect, 8, colors.hover);
        }
        icons::draw(
            ui,
            rect,
            if open { Icon::Close } else { Icon::Plus },
            if hot { colors.text } else { colors.muted },
        );
        button.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                "Add files, folders, commands or mentions",
            )
        });
        let button = button
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Add files, folders, commands or mentions");
        let remote = self.active_cloud_host().is_some();
        let row = |icon, label, trailing| Item {
            icon,
            label,
            trailing,
            selected: false,
            disabled: None,
        };
        popup(ui, &button, 236.0, |ui| {
            if item(ui, row(Icon::File, "Add files or photos", "")).clicked() {
                self.pick_images();
            }
            let folder = Item {
                disabled: remote.then_some("A remote chat cannot read folders on this computer."),
                ..row(Icon::Folder, "Add folder", "")
            };
            if item(ui, folder).clicked() {
                self.pick_context_folder();
            }
            if item(ui, row(Icon::Slash, "Slash commands", "/")).clicked() {
                self.start_completion(ctx, '/');
            }
            if item(ui, row(Icon::At, "Mentions", "@")).clicked() {
                self.start_completion(ctx, '@');
            }
        });
    }

    pub(super) fn environment_label(&self) -> String {
        self.agents
            .nodes
            .get(&self.agents.active)
            .and_then(|n| n.cloud_repo.as_ref())
            .map(|repo| repo.name.clone())
            .or_else(|| self.active_cloud_meta().map(|m| m.repo_name.clone()))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| sessions::project_name(&self.prefs.cwd))
    }

    /// The chat's folder. A running chat never moves: choosing another starts a new chat.
    pub(super) fn environment_chip(&mut self, ui: &mut egui::Ui, label: &str, compact: bool) {
        let remote = self.active_cloud_host().is_some();
        let tip = if remote {
            format!("{label} on the cloud host")
        } else {
            self.prefs.cwd.display().to_string()
        };
        let chip = composer_toolbar::chip(
            ui,
            "composer-environment",
            composer_toolbar::Chip {
                icon: Icon::Box,
                label,
                a11y: &format!("Environment: {label}"),
                tip: &tip,
                compact,
                highlight: false,
            },
        );
        if remote {
            return;
        }
        if chip.clicked() {
            self.ensure_environments();
        }
        enum Action {
            Folder(String, PathBuf),
            Edit(String),
            New,
        }
        let mut action = None;
        popup(ui, &chip, 280.0, |ui| {
            let cwd = &self.prefs.cwd;
            let active = self.active_environment();
            let current = active
                .filter(|env| env.folders.contains(cwd))
                .or_else(|| {
                    self.prefs
                        .environments
                        .iter()
                        .find(|env| env.folders.contains(cwd))
                })
                .or(active);
            ui.label(theme::small(
                ui,
                if self.new_chat {
                    "Work in"
                } else {
                    "Start a new chat in"
                },
            ));
            egui::ScrollArea::vertical()
                .id_salt("composer-environment-folders")
                .max_height((chip.rect.top() - 190.0).clamp(60.0, 240.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let envs = current.into_iter().chain(
                        self.prefs
                            .environments
                            .iter()
                            .filter(|env| current.is_none_or(|c| c.id != env.id)),
                    );
                    for env in envs {
                        if self.prefs.environments.len() > 1 {
                            ui.add_space(4.0);
                            ui.label(theme::small(ui, &env.name));
                        }
                        for folder in &env.folders {
                            let name = sessions::project_name(folder);
                            let response = item(
                                ui,
                                Item {
                                    icon: Icon::Folder,
                                    label: &name,
                                    trailing: "",
                                    selected: folder == cwd
                                        && current.is_some_and(|c| c.id == env.id),
                                    disabled: None,
                                },
                            )
                            .on_hover_text(folder.display().to_string());
                            if response.clicked() {
                                action = Some(Action::Folder(env.id.clone(), folder.clone()));
                            }
                        }
                    }
                });
            ui.separator();
            let row = |icon, label| Item {
                icon,
                label,
                trailing: "",
                selected: false,
                disabled: None,
            };
            if let Some(env) = current
                && item(ui, row(Icon::Sliders, "Edit environment…")).clicked()
            {
                action = Some(Action::Edit(env.id.clone()));
            }
            if item(ui, row(Icon::Plus, "New environment…")).clicked() {
                action = Some(Action::New);
            }
        });
        let ctx = ui.ctx().clone();
        match action {
            Some(Action::Folder(env, folder)) if self.new_chat => {
                self.select_environment_folder(&env, folder);
            }
            Some(Action::Folder(env, folder)) => {
                if let Some(entry) = self.prefs.environments.iter_mut().find(|e| e.id == env) {
                    entry.add_folder(folder.clone());
                }
                self.prefs.active_environment_id = Some(env);
                self.sync_git_env_bindings();
                self.start_chat_in(folder);
            }
            Some(Action::Edit(env)) => self.open_edit_environment_dialog(&ctx, &env),
            Some(Action::New) => self.open_new_environment_dialog(&ctx),
            None => {}
        }
    }
}

#[cfg(test)]
#[path = "composer_menu_tests.rs"]
mod tests;
