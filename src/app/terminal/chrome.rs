//! Compact Quiet Mac terminal chrome: 36px top tab chips, slim agent banner, 24px status bar.
//! Pure monochrome vector icons via `crate::icons`; zero emojis, no glyph-font fallback.
use super::*;

pub(super) struct TabChipOutcome {
    pub clicked: bool,
    pub close_clicked: bool,
    pub response: egui::Response,
    pub close_id: Option<egui::Id>,
}

pub(super) enum StatusBarAction {
    None,
    ToggleBlocks,
    ToggleAgentPause,
}

pub(super) fn tab_chip(
    ui: &mut egui::Ui,
    tab: &Tab,
    selected: bool,
    can_close: bool,
    enabled: bool,
) -> TabChipOutcome {
    let colors = theme::palette(ui.ctx());
    let label = format!("Shell {}", tab.label);
    let galley = ui.painter().layout_no_wrap(
        label.clone(),
        FontId::proportional(11.5),
        if selected { colors.text } else { colors.muted },
    );

    let left_pad = 8.0;
    let dot_slot = 10.0;
    let close_slot = if can_close { 18.0 } else { 8.0 };
    let chip_w = (left_pad + dot_slot + galley.size().x + close_slot).ceil();
    let chip_h = 26.0;

    let rect_key = ui.id().with(("terminal-tab-chip-rect", tab.id));
    let chip_hovered_prev = ui
        .ctx()
        .data(|data| data.get_temp::<egui::Rect>(rect_key))
        .is_some_and(|rect| ui.rect_contains_pointer(rect));

    let (rect, response) = ui
        .push_id(tab.id, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                ui.allocate_exact_size(Vec2::new(chip_w, chip_h), Sense::click())
            })
            .inner
        })
        .inner;
    ui.ctx().data_mut(|data| data.insert_temp(rect_key, rect));

    let chip_hovered = enabled && (response.hovered() || chip_hovered_prev);
    let active = chip_hovered || response.has_focus();

    let fill = if selected {
        colors.surface
    } else if active {
        colors.hover.gamma_multiply(0.75)
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0, colors.border.gamma_multiply(0.75))
    } else {
        Stroke::NONE
    };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        ui.painter()
            .rect(rect, 6, fill, stroke, egui::StrokeKind::Inside);
    }
    if response.has_focus() && enabled {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            6,
            Stroke::new(1.0, colors.muted),
            egui::StrokeKind::Inside,
        );
    }

    let dot_center = egui::pos2(rect.left() + left_pad + 3.0, rect.center().y);
    let dot_color = if tab.agent_driving {
        colors.accent
    } else if tab.starting.is_some() {
        colors.amber
    } else if tab.running() {
        colors.green
    } else {
        colors.dim
    };
    theme::status_dot(ui, dot_center, dot_color, 2.5);

    let text_color = if !enabled {
        colors.dim
    } else if selected || active {
        colors.text
    } else {
        colors.muted
    };
    let text_pos = egui::pos2(
        rect.left() + left_pad + dot_slot,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter()
        .galley_with_override_text_color(text_pos, galley, text_color);

    let mut close_clicked = false;
    let mut close_id = None;
    if can_close && chip_hovered {
        let close_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Vec2::splat(16.0),
        );
        let close_resp = ui.interact(
            close_rect,
            ui.id().with(("terminal-tab-chip-close", tab.id)),
            Sense::click(),
        );
        close_id = Some(close_resp.id);
        let close_hot = close_resp.hovered() || close_resp.has_focus();
        if close_hot {
            ui.painter().rect_filled(close_rect, 4, colors.hover);
        }
        icons::draw(
            ui,
            egui::Rect::from_center_size(close_rect.center(), Vec2::splat(10.0)),
            Icon::Close,
            if close_hot { colors.text } else { colors.muted },
        );
        let close_tip = if tab.running() {
            format!("Close {label} · running shell requires confirmation")
        } else {
            format!("Close {label}")
        };
        close_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, close_tip.clone())
        });
        let close_resp = close_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(close_tip);
        if close_resp.clicked() {
            close_clicked = true;
        }
    }

    let status = if tab.agent_driving {
        "Agent controlling shell"
    } else if tab.agent_paused {
        "Agent paused"
    } else if tab.starting.is_some() {
        "Starting"
    } else if tab.running() {
        "Shell process running"
    } else if tab.demo.is_some() {
        "Demo · no process"
    } else if tab.restored {
        "Restored · not running"
    } else {
        "Exited"
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            enabled,
            selected,
            format!("{label} · {status}"),
        )
    });
    let tip_prefix = if tab.tab_id.is_empty() {
        format!("{label} · {status}")
    } else {
        format!("{label} · {} · {status}", tab.tab_id)
    };
    let response = response
        .on_hover_text(format!(
            "{tip_prefix}\nCtrl+Tab / Ctrl+Shift+Tab switches shells. Hiding keeps them running."
        ))
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        let dot_rect = egui::Rect::from_center_size(dot_center, Vec2::splat(6.0));
        data.insert_temp(
            egui::Id::new(("terminal-shell-icon", tab.id)),
            (dot_rect, text_pos, false),
        );
    });

    TabChipOutcome {
        clicked: response.clicked() && !close_clicked,
        close_clicked,
        response,
        close_id,
    }
}

pub(super) fn new_shell_icon(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    ui.add_enabled(enabled, |ui: &mut egui::Ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
        let hot = ui.is_enabled() && (response.hovered() || response.has_focus());
        if hot {
            ui.painter().rect_filled(rect, 6, colors.hover);
        }
        if response.has_focus() && ui.is_enabled() {
            ui.painter().rect_stroke(
                rect,
                6,
                Stroke::new(1.0, colors.muted),
                egui::StrokeKind::Inside,
            );
        }
        let color = if !ui.is_enabled() {
            colors.dim.gamma_multiply(0.5)
        } else if hot {
            colors.text
        } else {
            colors.muted
        };
        icons::draw(
            ui,
            egui::Rect::from_center_size(rect.center(), Vec2::splat(13.0)),
            Icon::Plus,
            color,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "New shell")
        });
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .on_hover_text("New shell · up to 8 per project / 32 per window")
}

pub(super) fn agent_banner(ui: &mut egui::Ui, controls: &mut Vec<egui::Id>) -> bool {
    let colors = theme::palette(ui.ctx());
    let mut take_over = false;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 20.0), Sense::hover());
        theme::status_dot(ui, dot_rect.center(), colors.accent, 3.0);
        ui.label(
            RichText::new("Agent is controlling this shell")
                .size(11.5)
                .strong()
                .color(colors.text),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = ui
                .add(
                    egui::Button::new(RichText::new("Take over").size(11.0).color(colors.text))
                        .fill(colors.surface)
                        .stroke(Stroke::new(1.0, colors.border))
                        .corner_radius(5)
                        .min_size(Vec2::new(68.0, 20.0)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Pause agent terminal input and focus this shell immediately");
            controls.push(button.id);
            if button.clicked() {
                take_over = true;
            }
        });
    });
    take_over
}

pub(super) fn status_bar(
    ui: &mut egui::Ui,
    cwd: &Path,
    tab: Option<&Tab>,
    blocks_open: bool,
    controls: &mut Vec<egui::Id>,
) -> StatusBarAction {
    let colors = theme::palette(ui.ctx());
    let mut action = StatusBarAction::None;

    ui.spacing_mut().interact_size.y = 18.0;
    ui.spacing_mut().button_padding = Vec2::new(4.0, 1.0);
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (folder_rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
        icons::draw(ui, folder_rect, Icon::Folder, colors.dim);

        let total_w = ui.available_width();
        let compact = total_w < 360.0;
        let full_path = cwd.to_string_lossy();
        let right_reserve = if compact { 165.0 } else { 235.0 };
        let path_w = (total_w - right_reserve).max(48.0);
        ui.allocate_ui_with_layout(
            Vec2::new(path_w, 20.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(full_path.as_ref())
                            .size(10.5)
                            .color(colors.muted),
                    )
                    .truncate(),
                )
                .on_hover_text(full_path.as_ref());
            },
        );

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(tab) = tab {
                let (agent_dot, agent_label, agent_tip) = if tab.agent_driving {
                    (
                        colors.accent,
                        if compact {
                            "Agent active"
                        } else {
                            "Agent control: active"
                        },
                        "Agent is currently sending commands · click to pause",
                    )
                } else if tab.agent_paused {
                    (
                        colors.amber,
                        if compact {
                            "Resume agent"
                        } else {
                            "Agent paused · Resume"
                        },
                        "Agent control paused by Take over · click to allow agent input again",
                    )
                } else {
                    (
                        colors.dim,
                        "Agent control",
                        "Agent can read/control this shell · click to pause agent control",
                    )
                };
                let agent_resp = ui
                    .add(
                        egui::Button::new(RichText::new(agent_label).size(10.5).color(
                            if tab.agent_driving {
                                colors.accent
                            } else if tab.agent_paused {
                                colors.amber
                            } else {
                                colors.muted
                            },
                        ))
                        .frame(false)
                        .min_size(Vec2::new(0.0, 18.0)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(agent_tip);
                controls.push(agent_resp.id);
                if agent_resp.clicked() {
                    action = StatusBarAction::ToggleAgentPause;
                }
                let (dot_r, _) = ui.allocate_exact_size(Vec2::new(6.0, 18.0), Sense::hover());
                theme::status_dot(ui, dot_r.center(), agent_dot, 2.2);

                if !compact && !tab.blocks.is_empty() {
                    ui.label(RichText::new("·").size(10.5).color(colors.dim));
                    let blocks_label = if tab.blocks.len() == 1 {
                        "1 block".to_owned()
                    } else {
                        format!("{} blocks", tab.blocks.len())
                    };
                    let blocks_resp = ui
                        .add(
                            egui::Button::new(RichText::new(blocks_label).size(10.5).color(
                                if blocks_open {
                                    colors.accent
                                } else {
                                    colors.muted
                                },
                            ))
                            .frame(false)
                            .min_size(Vec2::new(0.0, 18.0)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Toggle command blocks drawer");
                    controls.push(blocks_resp.id);
                    if blocks_resp.clicked() {
                        action = StatusBarAction::ToggleBlocks;
                    }
                }

                ui.label(RichText::new("·").size(10.5).color(colors.dim));
                let (status_color, status_text) = if tab.starting.is_some() {
                    (colors.amber, "Starting")
                } else if tab.running() {
                    (colors.green, "Running")
                } else if tab.demo.is_some() {
                    (colors.dim, "Demo")
                } else if tab.restored {
                    (colors.dim, "Restored")
                } else {
                    (colors.dim, "Exited")
                };
                ui.label(RichText::new(status_text).size(10.5).color(colors.muted));
                let (sdot_r, _) = ui.allocate_exact_size(Vec2::new(6.0, 18.0), Sense::hover());
                theme::status_dot(ui, sdot_r.center(), status_color, 2.2);
            } else {
                ui.label(
                    RichText::new("No active shell")
                        .size(10.5)
                        .color(colors.dim),
                );
            }
        });
    });

    action
}
