//! Side-panel controls shared between the 6-icon top-right toolbar and compact Views menu.
//! Pull request is omitted completely when the active chat has no PR.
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

    pub(super) fn details_panel_visible(&self, ctx: &egui::Context) -> bool {
        self.visible_chat_panel(ctx) == Some(Panel::Details)
    }

    pub(super) fn toggle_details_from_toolbar(&mut self, ctx: &egui::Context) {
        self.toggle_chat_panel(ctx, Panel::Details);
    }

    pub(super) fn toggle_background_tasks_from_toolbar(&mut self, ctx: &egui::Context) {
        self.toggle_chat_panel(ctx, Panel::Tasks);
    }

    pub(super) fn pr_toolbar_chip(&mut self, ui: &mut egui::Ui, number: u64, auto_fix: bool) {
        let colors = theme::palette(ui.ctx());
        let label = format!("#{number}");
        let tip = if auto_fix {
            format!("Pull request #{number} · Auto-fix on")
        } else {
            format!("Pull request #{number}")
        };
        let active = self.pr_pane.open;
        let fill = if active {
            colors.accent_bg
        } else {
            colors.green.gamma_multiply(0.11)
        };
        let stroke = if active {
            colors.accent.gamma_multiply(0.45)
        } else {
            colors.green.gamma_multiply(0.26)
        };
        let fg = if active { colors.accent } else { colors.green };
        let galley = ui
            .painter()
            .layout_no_wrap(label, FontId::proportional(11.0), fg);
        let width = (galley.size().x + 28.0).max(46.0);
        let height = 24.0;
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::new("pr-toolbar-chip"), rect);
        });
        ui.painter().rect(
            rect,
            6,
            fill,
            Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
        icons::draw(
            ui,
            egui::Rect::from_center_size(
                rect.left_center() + egui::vec2(12.0, 0.0),
                Vec2::splat(13.0),
            ),
            Icon::Branch,
            fg,
        );
        ui.painter().galley(
            egui::pos2(rect.left() + 21.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
        let response = response
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            self.toggle_chat_panel(ui.ctx(), Panel::Pull);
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
        let pr = self.active_bound_pr().map(|b| (b.number, b.auto_fix));
        let tasks = if running > 0 {
            format!("Background tasks · {running} running")
        } else {
            "Background tasks".into()
        };
        let mut items: Vec<(Panel, String)> = vec![(Panel::Details, "Session details".into())];
        // Omit Pull request when no PR is bound/open on this chat.
        if let Some((num, auto_fix)) = pr {
            items.push((
                Panel::Pull,
                format!(
                    "Pull request #{num}{}",
                    if auto_fix { " · Auto-fix on" } else { "" }
                ),
            ));
        } else if self.pr_pane.open {
            items.push((Panel::Pull, "Pull request".into()));
        }
        items.push((Panel::Tasks, tasks));
        for (panel, label) in items {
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
}

#[cfg(test)]
mod tests;
