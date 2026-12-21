//! Conversation-scoped notifications, kept out of the transcript and composer.
use super::*;

#[cfg(test)]
#[path = "diagnostics_tests.rs"]
mod tests;

impl Pui {
    pub(super) fn notifications_button(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let colors = theme::palette(ui.ctx());
        let count = self.state.diagnostics.len() + usize::from(self.state.notice.is_some());
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(52.0, theme::CONTROL_HEIGHT), Sense::click());
        if response.hovered() || self.diagnostics_open {
            ui.painter().rect_filled(rect, 7, colors.hover);
        }
        icons::draw(
            ui,
            egui::Rect::from_center_size(
                rect.left_center() + egui::vec2(14.0, 0.0),
                Vec2::splat(20.0),
            ),
            Icon::Bell,
            if self.diagnostics_open {
                colors.text
            } else {
                colors.muted
            },
        );
        if count > 0 {
            let color = if self.state.diagnostics.is_empty() {
                colors.blue
            } else {
                colors.amber
            };
            let badge = egui::Rect::from_center_size(
                rect.right_center() - egui::vec2(12.0, 0.0),
                Vec2::new(20.0, 17.0),
            );
            ui.painter()
                .rect_filled(badge, 5, color.gamma_multiply(0.14));
            ui.painter().text(
                badge.center(),
                egui::Align2::CENTER_CENTER,
                count.to_string(),
                FontId::proportional(10.0),
                color,
            );
        }
        if response.clicked() {
            self.diagnostics_open = !self.diagnostics_open;
        }
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Chat notices")
        });
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if count == 0 {
                "Chat notices".into()
            } else {
                format!("Chat notices · {count}")
            })
    }

    pub(super) fn notifications_popup(&mut self, button: &egui::Response) {
        if !self.diagnostics_open {
            return;
        }
        let ctx = &button.ctx;
        let colors = theme::palette(ctx);
        let width = 400.0_f32.min(ctx.screen_rect().width() - 24.0);
        let mut open = true;
        egui::Popup::from_response(button)
            .id(egui::Id::new("conversation-notifications"))
            .open_bool(&mut open)
            .align(egui::RectAlign::BOTTOM_END)
            .align_alternatives(&[])
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .gap(10.0)
            .width(width)
            .frame(prompt_ui::popup(ctx))
            .show(|ui| {
                prompt_ui::style(ui);
                ui.set_width(width - 32.0);
                ui.spacing_mut().item_spacing.y = 12.0;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.label(RichText::new("Chat notices").size(15.0).strong());
                        ui.label(theme::small(ui, "Session and connection notices · this chat"));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icons::button(ui, Icon::Close, "Close chat notices").clicked() {
                            ui.close();
                        }
                    });
                });
                ui.separator();
                let has_notifications = self.state.notice.is_some() || !self.state.diagnostics.is_empty();
                if has_notifications {
                    // Keep actions visible even when a server sends a very long diagnostic.
                    let max_height = (ctx.screen_rect().bottom() - button.rect.bottom() - 180.0)
                        .clamp(80.0, 360.0);
                    let mut dismiss_notice = false;
                    let mut dismiss_diagnostic = None;
                    let mut login_server: Option<String> = None;
                    let mut reconnect_server: Option<String> = None;
                    let mut open_mcp_settings = false;
                    let can_reconnect = self.connector_reconnect_blocked().is_none();
                    egui::ScrollArea::vertical()
                        .id_salt("notification-list")
                        .max_height(max_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 6.0).max(0.0));
                            if let Some(notice) = &self.state.notice {
                                ui.push_id("session-notice", |ui| {
                                    dismiss_notice = notification_card(ui, "Session update", notice, Icon::Details, colors.blue);
                                });
                            }
                            for (index, message) in self.state.diagnostics.iter().enumerate().rev() {
                                ui.push_id(("diagnostic", message), |ui| {
                                    let is_mcp = is_mcp_diagnostic(message);
                                    let title = if is_mcp { "Connection warning" } else { "Pi / extensions" };
                                    let display = if is_mcp {
                                        clean_mcp_diagnostic(message)
                                    } else {
                                        message.clone()
                                    };
                                    if notification_card(ui, title, &display, Icon::Bell, colors.amber) {
                                        dismiss_diagnostic = Some(index);
                                    }
                                });
                            }
                            if self.state.diagnostics.iter().any(|message| is_mcp_diagnostic(message)) {
                                let servers = mcp_servers_from_diagnostics(&self.state.diagnostics);
                                ui.add_space(2.0);
                                ui.label(RichText::new("MCP connections").size(11.0).strong().color(colors.muted));
                                ui.add(egui::Label::new(theme::small(ui, "Local chat is still available. Sign in, reconnect, or manage MCP servers directly in Pui:")).wrap());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                    for (name, needs_login) in &servers {
                                        if *needs_login {
                                            if prompt_ui::button(
                                                ui,
                                                &format!("Sign in · {name}"),
                                                prompt_ui::Button::Primary,
                                                can_reconnect,
                                            )
                                            .clicked()
                                            {
                                                login_server = Some(name.clone());
                                            }
                                        } else if prompt_ui::button(
                                            ui,
                                            &format!("Reconnect · {name}"),
                                            prompt_ui::Button::Secondary,
                                            can_reconnect,
                                        )
                                        .clicked()
                                        {
                                            reconnect_server = Some(name.clone());
                                        }
                                    }
                                    if prompt_ui::button(
                                        ui,
                                        "Manage MCPs…",
                                        prompt_ui::Button::Secondary,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        open_mcp_settings = true;
                                    }
                                });
                            }
                        });
                    if dismiss_notice {
                        self.state.notice = None;
                    }
                    if let Some(index) = dismiss_diagnostic {
                        self.state.diagnostics.remove(index);
                    }
                    if let Some(name) = login_server {
                        self.request_connector_login(&name);
                        ui.close();
                    } else if let Some(name) = reconnect_server {
                        self.request_connector_reconnect(&name);
                        ui.close();
                    } else if open_mcp_settings {
                        self.settings_view.select("Resources");
                        self.settings_open = true;
                        ui.close();
                    }
                } else {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        icons::inline(ui, Icon::Bell, colors.dim);
                        ui.add_space(4.0);
                        ui.label(RichText::new("No chat notices").size(13.0));
                        ui.label(theme::small(ui, "Session updates and connection notices appear here."));
                    });
                    ui.add_space(12.0);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Esc to close").size(10.0).color(colors.dim));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_enabled(has_notifications, egui::Button::new(theme::small(ui, "Clear all")).frame(false)).clicked() {
                            self.state.diagnostics.clear();
                            self.state.notice = None;
                        }
                    });
                });
            });
        self.diagnostics_open = open;
    }
}

fn is_mcp_diagnostic(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("mcp") || message.contains("503")
}

/// Strip legacy CLI instructions like "Run /mcp to fix." when showing MCP notices in the UI.
fn clean_mcp_diagnostic(message: &str) -> String {
    let kept: Vec<&str> = message
        .lines()
        .filter(|line| !line.trim().eq_ignore_ascii_case("run /mcp to fix."))
        .collect();
    let joined = kept.join("\n");
    if joined.trim().is_empty() {
        message.to_owned()
    } else {
        joined
    }
}

/// Extract `(server_name, needs_login)` pairs from MCP diagnostic notices so the user
/// can sign in or reconnect directly from the notices popover without touching any CLI.
fn mcp_servers_from_diagnostics(diagnostics: &[String]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for msg in diagnostics {
        if !is_mcp_diagnostic(msg) {
            continue;
        }
        for line in msg.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.to_ascii_lowercase().starts_with("mcp servers")
                || trimmed.to_ascii_lowercase().starts_with("run /mcp")
            {
                continue;
            }
            if let Some((raw_name, detail)) = trimmed.split_once(':') {
                let name = raw_name.trim().trim_start_matches(['-', '•', '*']).trim();
                let valid_name = !name.is_empty()
                    && name.len() <= 80
                    && !name.contains(' ')
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
                if valid_name {
                    let needs_login = resource_reload::connector_needs_login(detail);
                    if let Some(existing) = out.iter_mut().find(|(n, _)| n == name) {
                        existing.1 |= needs_login;
                    } else {
                        out.push((name.to_owned(), needs_login));
                    }
                }
            }
        }
    }
    out
}

fn notification_card(
    ui: &mut egui::Ui,
    title: &str,
    message: &str,
    icon: Icon,
    color: Color32,
) -> bool {
    let colors = theme::palette(ui.ctx());
    let mut dismissed = false;
    egui::Frame::new()
        .fill(colors.bg)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(9)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                icons::inline(ui, icon, color);
                ui.label(RichText::new(title).size(12.0).strong().color(color));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    dismissed = icons::button(ui, Icon::Close, "Dismiss notification").clicked();
                });
            });
            ui.add(
                egui::Label::new(RichText::new(message).size(12.0).color(colors.text))
                    .wrap()
                    .selectable(true),
            );
        });
    dismissed
}
