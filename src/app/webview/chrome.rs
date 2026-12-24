//! Quiet, fixed-height browser controls shared by the file/page dock.
use super::*;

pub(in crate::app) fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tip: &str,
    selected: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let reload = matches!(icon, Icon::Refresh | Icon::Stop);
    if selected || reload || (response.hovered() && ui.is_enabled()) {
        ui.painter().rect_filled(
            rect.shrink(1.0),
            6,
            if selected {
                colors.bg
            } else if response.hovered() && ui.is_enabled() {
                colors.hover
            } else {
                colors.surface
            },
        );
        if selected || reload {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                6,
                Stroke::new(1.0, colors.border),
                egui::StrokeKind::Inside,
            );
        }
    }
    icons::draw(
        ui,
        rect,
        icon,
        if !ui.is_enabled() {
            colors.dim.gamma_multiply(0.5)
        } else if selected || response.hovered() {
            colors.text
        } else {
            colors.muted
        },
    );
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::new(("browser-control", tip)), rect));
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip));
    response
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Reload and Stop share a visible button surface, including at rest.
pub(super) fn reload_button(ui: &mut egui::Ui, loading: bool) -> egui::Response {
    let (icon, tip) = if loading {
        (Icon::Stop, "Stop loading")
    } else {
        (Icon::Refresh, "Reload page")
    };
    icon_button(ui, icon, tip, false)
}

/// A single, accessible eye toggle: pressed means rendered preview.
pub(super) fn preview_toggle(ui: &mut egui::Ui, source: &mut bool) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let selected = !*source;
    let mut response = ui.add_sized(
        Vec2::splat(28.0),
        egui::Button::new("")
            .fill(if selected {
                colors.accent_bg
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::new(
                1.0,
                if selected {
                    colors.accent
                } else {
                    colors.border
                },
            ))
            .corner_radius(6),
    );
    if response.clicked() {
        *source = !*source;
        response.mark_changed();
    }
    let center = response.rect.center();
    let stroke = Stroke::new(
        1.3,
        if !*source {
            colors.accent
        } else {
            colors.muted
        },
    );
    let points = (0..=32)
        .map(|step| {
            let angle = step as f32 * std::f32::consts::TAU / 32.0;
            center + egui::vec2(7.0 * angle.cos(), 4.5 * angle.sin())
        })
        .collect();
    ui.painter().add(egui::Shape::closed_line(points, stroke));
    ui.painter().circle_stroke(center, 2.0, stroke);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            !*source,
            "Preview",
        )
    });
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::new(("browser-control", "Preview")), response.rect);
        data.insert_temp(
            egui::Id::new("file-preview-toggle"),
            (response.id, response.rect),
        );
    });
    response.on_hover_text(if *source {
        "Show preview"
    } else {
        "Show source"
    })
}

pub(in crate::app) fn label_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let response = ui.add(
        egui::Button::new(RichText::new(label).size(11.0).color(if selected {
            colors.text
        } else {
            colors.muted
        }))
        .fill(if selected {
            colors.bg
        } else {
            Color32::TRANSPARENT
        })
        .stroke(if selected {
            Stroke::new(1.0, colors.border)
        } else {
            Stroke::NONE
        })
        .corner_radius(6)
        .min_size(Vec2::new(32.0, 26.0)),
    );
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::new(("browser-control", label)), response.rect);
    });
    response
}

/// Quiet fixed-height pill control for the Browser dev-server & auto-verify header.
pub(in crate::app) fn pill_button(
    ui: &mut egui::Ui,
    icon: Option<Icon>,
    label: &str,
    tip: &str,
    active: bool,
    status_dot: Option<Color32>,
    max_width: f32,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let font = FontId::proportional(11.0);
    let text_color = if !ui.is_enabled() {
        colors.dim.gamma_multiply(0.55)
    } else if active {
        colors.accent
    } else {
        colors.text
    };
    let dot_w = if status_dot.is_some() { 11.0 } else { 0.0 };
    let icon_w = if icon.is_some() { 15.0 } else { 0.0 };
    let pad_x = 14.0;
    let label_budget = (max_width - dot_w - icon_w - pad_x).max(0.0);
    let galley = if !label.is_empty() && label_budget >= 16.0 {
        let mut job = egui::text::LayoutJob::simple_singleline(label.to_owned(), font, text_color);
        job.wrap.max_width = label_budget;
        job.wrap.max_rows = 1;
        Some(ui.painter().layout_job(job))
    } else {
        None
    };
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x);
    let width = if galley.is_none() && icon.is_some() && status_dot.is_none() {
        26.0
    } else {
        (pad_x + dot_w + icon_w + text_w).clamp(26.0, max_width.max(26.0))
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::click());
    let hovered = response.hovered() && ui.is_enabled();
    let fill = if active {
        colors.accent_bg
    } else if hovered {
        colors.hover
    } else {
        colors.surface
    };
    let stroke_color = if active {
        colors.accent.gamma_multiply(0.65)
    } else {
        colors.border
    };
    ui.painter().rect_filled(rect, 6, fill);
    ui.painter().rect_stroke(
        rect,
        6,
        Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );

    let mut cursor_x = rect.left() + 7.0;
    if let Some(dot_color) = status_dot {
        ui.painter()
            .circle_filled(egui::pos2(cursor_x + 3.0, rect.center().y), 3.2, dot_color);
        cursor_x += dot_w;
    }
    if let Some(ic) = icon {
        let icon_rect = if galley.is_none() && status_dot.is_none() {
            egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0))
        } else {
            egui::Rect::from_center_size(
                egui::pos2(cursor_x + 6.0, rect.center().y),
                Vec2::splat(13.0),
            )
        };
        icons::draw(
            ui,
            icon_rect,
            ic,
            if !ui.is_enabled() {
                colors.dim.gamma_multiply(0.5)
            } else if active {
                colors.accent
            } else {
                colors.muted
            },
        );
        cursor_x += icon_w;
    }
    if let Some(galley) = galley {
        ui.painter().galley(
            egui::pos2(cursor_x, rect.center().y - galley.size().y / 2.0),
            galley,
            text_color,
        );
    }
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::new(("browser-control", tip)), rect);
    });
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip));
    response
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Quiet, fixed-height `Tools ▾` trigger button for the Browser navigation row.
pub(in crate::app) fn tools_button_width(has_dot: bool, compact: bool) -> f32 {
    if compact {
        if has_dot { 36.0 } else { 28.0 }
    } else if has_dot {
        68.0
    } else {
        58.0
    }
}

pub(in crate::app) fn tools_button(
    ui: &mut egui::Ui,
    tip: &str,
    open: bool,
    accent_dot: Option<Color32>,
    compact: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let width = tools_button_width(accent_dot.is_some(), compact);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    let hovered = response.hovered() && ui.is_enabled();
    let box_rect = rect.shrink(1.0);
    ui.painter().rect_filled(
        box_rect,
        6,
        if open {
            colors.bg
        } else if hovered {
            colors.hover
        } else {
            colors.surface
        },
    );
    ui.painter().rect_stroke(
        box_rect,
        6,
        Stroke::new(
            1.0,
            if open {
                colors.accent.gamma_multiply(0.55)
            } else {
                colors.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    let content_color = if !ui.is_enabled() {
        colors.dim.gamma_multiply(0.5)
    } else if open || hovered {
        colors.text
    } else {
        colors.muted
    };
    if compact {
        if let Some(dot) = accent_dot {
            ui.painter()
                .circle_filled(egui::pos2(rect.left() + 8.5, rect.center().y), 2.8, dot);
            icons::draw(
                ui,
                egui::Rect::from_center_size(
                    egui::pos2(rect.right() - 12.0, rect.center().y),
                    Vec2::splat(14.0),
                ),
                Icon::Sliders,
                content_color,
            );
        } else {
            icons::draw(ui, rect, Icon::Sliders, content_color);
        }
    } else {
        let mut cursor_x = rect.left() + 8.0;
        if let Some(dot) = accent_dot {
            ui.painter()
                .circle_filled(egui::pos2(cursor_x + 2.5, rect.center().y), 2.8, dot);
            cursor_x += 9.5;
        }
        let galley = ui.painter().layout_no_wrap(
            "Tools".to_owned(),
            FontId::proportional(11.5),
            content_color,
        );
        ui.painter().galley(
            egui::pos2(cursor_x, rect.center().y - galley.size().y / 2.0),
            galley,
            content_color,
        );
        let chevron_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 10.5, rect.center().y + 0.5),
            Vec2::splat(10.0),
        );
        icons::chevron(ui, chevron_rect, true, content_color);
    }
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::new(("browser-control", tip)), rect));
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip));
    response
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Quiet Mac segmented `Files | Changes (N)` toggle for the unified viewer header.
pub(in crate::app) fn segmented_toggle(
    ui: &mut egui::Ui,
    changes_active: bool,
    changes_count: usize,
) -> Option<bool> {
    let colors = theme::palette(ui.ctx());
    let changes_label = if changes_count > 0 {
        format!("Changes ({changes_count})")
    } else {
        "Changes".to_owned()
    };
    let mut clicked = None;
    egui::Frame::new()
        .fill(colors.hover.gamma_multiply(0.45))
        .corner_radius(7)
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (is_changes, label, key, tip) in [
                    (false, "Files", "Files", "Browse workspace files"),
                    (
                        true,
                        changes_label.as_str(),
                        "Changes",
                        "View Git and recorded changes",
                    ),
                ] {
                    let active = changes_active == is_changes;
                    let font = FontId::proportional(11.5);
                    let text_color = if active { colors.text } else { colors.muted };
                    let galley = ui
                        .painter()
                        .layout_no_wrap(label.to_owned(), font, text_color);
                    let width = (galley.size().x + 16.0).max(46.0);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
                    let hovered = response.hovered();
                    if active {
                        ui.painter().rect_filled(rect, 5, colors.bg);
                        ui.painter().rect_stroke(
                            rect,
                            5,
                            Stroke::new(1.0, colors.border),
                            egui::StrokeKind::Inside,
                        );
                    } else if hovered {
                        ui.painter().rect_filled(rect, 5, colors.hover);
                    }
                    let final_color = if active || hovered {
                        colors.text
                    } else {
                        colors.muted
                    };
                    let galley = ui.painter().layout_no_wrap(
                        label.to_owned(),
                        FontId::proportional(11.5),
                        final_color,
                    );
                    ui.painter().galley(
                        egui::pos2(
                            rect.center().x - galley.size().x / 2.0,
                            rect.center().y - galley.size().y / 2.0,
                        ),
                        galley,
                        final_color,
                    );
                    #[cfg(test)]
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(egui::Id::new(("browser-control", key)), rect);
                    });
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Button,
                            ui.is_enabled(),
                            active,
                            key,
                        )
                    });
                    if response
                        .on_hover_text(tip)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        clicked = Some(is_changes);
                    }
                }
            });
        });
    clicked
}

pub(in crate::app) fn divider(ui: &mut egui::Ui) {
    let colors = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 24.0), Sense::hover());
    ui.painter().line_segment(
        [
            rect.center_top() + egui::vec2(0.0, 5.0),
            rect.center_bottom() - egui::vec2(0.0, 5.0),
        ],
        Stroke::new(1.0, colors.border),
    );
}

/// Quiet accent status badge shown in the Browser toolbar while an agent
/// browser automation command is actively in flight.
pub(super) fn agent_activity_indicator(ui: &mut egui::Ui, label: &str) {
    let colors = theme::palette(ui.ctx());
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), FontId::proportional(11.0), colors.accent);
    let width = galley.size().x + 26.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
    ui.painter().rect_filled(rect, 6, colors.accent_bg);
    ui.painter().rect_stroke(
        rect,
        6,
        Stroke::new(1.0_f32, colors.accent.gamma_multiply(0.35)),
        egui::StrokeKind::Inside,
    );
    let dot_center = egui::pos2(rect.left() + 10.0, rect.center().y);
    theme::status::indicator(ui, dot_center, label, colors.accent, 3.0);
    let text_pos = egui::pos2(rect.left() + 18.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(text_pos, galley, colors.accent);
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::new("browser-agent-activity"),
            (label.to_owned(), rect),
        );
    });
}

pub(in crate::app) fn tab(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    title: &str,
    tip: &str,
    icon: Icon,
    active: bool,
    width: f32,
) -> (bool, bool) {
    let colors = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::hover());
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 17.0, rect.center().y),
        Vec2::splat(22.0),
    );
    let response = ui.interact(
        egui::Rect::from_min_max(rect.min, egui::pos2(close_rect.left() - 2.0, rect.bottom())),
        ui.make_persistent_id((&id, "tab")),
        Sense::click(),
    );
    let close = ui.interact(
        close_rect,
        ui.make_persistent_id((&id, "close")),
        Sense::click(),
    );
    if active || response.hovered() || close.hovered() {
        ui.painter()
            .rect_filled(rect, 7, if active { colors.bg } else { colors.hover });
    }
    if active {
        ui.painter().rect_stroke(
            rect,
            7,
            Stroke::new(1.0, colors.border),
            egui::StrokeKind::Inside,
        );
    }
    icons::draw(
        ui,
        egui::Rect::from_center_size(
            egui::pos2(rect.left() + 17.0, rect.center().y),
            Vec2::splat(16.0),
        ),
        icon,
        colors.muted,
    );
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.into(),
        FontId::proportional(12.0),
        if active { colors.text } else { colors.muted },
    );
    job.wrap.max_width = (width - 65.0).max(20.0);
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    ui.painter().galley(
        egui::pos2(rect.left() + 32.0, rect.center().y - galley.size().y / 2.0),
        galley,
        colors.text,
    );
    if close.hovered() {
        ui.painter().rect_filled(close_rect, 4, colors.hover);
    }
    icons::draw(
        ui,
        close_rect.shrink(4.0),
        Icon::Close,
        if close.hovered() {
            colors.text
        } else {
            colors.dim
        },
    );
    response
        .clone()
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if elided || tip != title {
        response.clone().on_hover_text(if elided && tip != title {
            format!("{title}\n{tip}")
        } else {
            tip.to_owned()
        });
    }
    close
        .clone()
        .on_hover_text("Close tab")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    (response.clicked(), close.clicked())
}

pub(in crate::app) fn address(
    ui: &mut egui::Ui,
    address: &mut String,
    page: bool,
    focus: bool,
) -> bool {
    let colors = theme::palette(ui.ctx());
    let mut submitted = false;
    let (field, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
    ui.painter().rect_filled(field, 6, colors.surface);
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(field.left() + 15.0, field.center().y),
        Vec2::splat(14.0),
    );
    icons::draw(
        ui,
        icon_rect,
        if page { Icon::Globe } else { Icon::File },
        colors.dim,
    );
    let id = ui.make_persistent_id("viewer-address-input");
    // Consume before the composer can interpret Enter as a send.
    submitted |= ui.memory(|memory| memory.has_focus(id))
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let editor = egui::Rect::from_min_max(
        egui::pos2(field.left() + 28.0, field.top() + 4.0),
        egui::pos2(
            (field.right() - 32.0).max(field.left() + 28.0),
            field.bottom() - 4.0,
        ),
    );
    let response = ui.put(
        editor,
        egui::TextEdit::singleline(address)
            .frame(false)
            .font(FontId::proportional(12.0))
            .hint_text("Open a URL or file path…")
            .id(id),
    );
    let go = egui::Rect::from_min_max(egui::pos2(field.right() - 28.0, field.top()), field.max);
    submitted |= ui
        .scope_builder(egui::UiBuilder::new().max_rect(go), |ui| {
            icon_button(ui, Icon::ArrowRight, "Go to address", false).clicked()
        })
        .inner;
    ui.painter().rect_stroke(
        field,
        6,
        Stroke::new(
            1.0,
            if response.has_focus() {
                colors.accent
            } else {
                colors.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::new("browser-address-field"), field);
        data.insert_temp(
            egui::Id::new("browser-address-editor"),
            (response.id, response.rect),
        )
    });
    if focus {
        response.request_focus();
    }
    submitted
}
