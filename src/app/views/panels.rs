//! The same side-panel choices in both the wide toolbar and compact Views menu.
use super::*;

pub(in crate::app) const DETAILS_MIN_WIDTH: f32 = 1110.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Details,
    Pull,
    Tasks,
}

impl Pui {
    fn visible_chat_panel(&self, ctx: &egui::Context) -> Option<Panel> {
        if self.kanban.open
            || self.automation.open
            || self.factory.open
            || self.files.is_open()
            || self.terminals.navigation_state() == Some(true)
        {
            None
        } else if self.background_tasks.open {
            Some(Panel::Tasks)
        } else if self.pr_pane.open {
            Some(Panel::Pull)
        } else if !self.inspector_panel
            && !self.split_view_visible(ctx)
            && !self.prefs.hide_inspector
            && ctx.screen_rect().width() > DETAILS_MIN_WIDTH
        {
            Some(Panel::Details)
        } else {
            None
        }
    }

    fn toggle_chat_panel(&mut self, ctx: &egui::Context, target: Panel) {
        let shown = self.visible_chat_panel(ctx) == Some(target);
        if self.terminals.navigation_state() == Some(true) {
            self.terminals
                .restore_navigation(ctx, &self.prefs.cwd, self.demo, Some(false));
        }
        match target {
            Panel::Pull if shown => self.pr_pane.close(),
            Panel::Pull => self.open_pr_pane(),
            Panel::Tasks if shown => {
                self.background_tasks.open = false;
                self.background_tasks.expanded = false;
            }
            Panel::Tasks => self.open_background_tasks_panel(None, None),
            Panel::Details => {
                self.factory.open = false;
                self.automation.open = false;
                self.kanban.open = false;
                self.files.close();
                self.inspector_panel = false;
                self.pr_pane.close();
                self.background_tasks.open = false;
                self.background_tasks.expanded = false;
                if self.split_view_visible(ctx) {
                    self.split_view.close();
                }
                self.prefs.hide_inspector = shown;
            }
        }
    }

    pub(in crate::app) fn chat_panel_choices(&mut self, ui: &mut egui::Ui) {
        let selected = self.visible_chat_panel(ui.ctx());
        let (running, _) = self.active_background_counts();
        let pr = self.active_bound_pr();
        let pr_label = pr.map_or_else(
            || "Pull request".into(),
            |b| {
                format!(
                    "Pull request #{}{}",
                    b.number,
                    if b.auto_fix { " · Auto-fix on" } else { "" }
                )
            },
        );
        let tasks = if running > 0 {
            format!("Background tasks · {running} running")
        } else {
            "Background tasks".into()
        };
        for (panel, label) in [
            (Panel::Details, "Session details"),
            (Panel::Pull, pr_label.as_str()),
            (Panel::Tasks, tasks.as_str()),
        ] {
            let enabled =
                panel != Panel::Details || ui.ctx().screen_rect().width() > DETAILS_MIN_WIDTH;
            let row = ui.add_enabled(
                enabled,
                egui::Button::selectable(selected == Some(panel), label),
            );
            if row
                .on_disabled_hover_text("Widen the window to show Session details.")
                .clicked()
            {
                self.toggle_chat_panel(ui.ctx(), panel);
                ui.close();
            }
        }
    }

    pub(super) fn chat_panels_menu(&mut self, ui: &mut egui::Ui) {
        let running = self.active_background_counts().0;
        let menu = ui.menu_button("Panels", |ui| {
            theme::menu_controls(ui);
            self.chat_panel_choices(ui);
            ui.separator();
            ui.menu_button("Customize Session details", |ui| self.prefs.cards.menu(ui));
        });
        let response = menu
            .response
            .on_hover_text("Session details, pull request, and background tasks");
        // Keep running work discoverable without a separate permanent toolbar control.
        if running > 0 {
            let point = response.rect.right_top() + egui::vec2(-3.0, 3.0);
            ui.painter()
                .circle_filled(point, 2.5, theme::palette(ui.ctx()).accent);
        }
    }
}

#[cfg(test)]
mod tests;
