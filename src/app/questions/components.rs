//! Shared shortcut-card geometry. Explicit row heights avoid filling a scroll
//! area's unbounded remaining height with right-aligned actions.
use super::*;

pub(super) fn right_aligned<R>(
    ui: &mut egui::Ui,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
        Layout::right_to_left(Align::Center),
        content,
    )
}

fn text(
    ui: &egui::Ui,
    label: &str,
    description: &str,
    width: f32,
) -> (std::sync::Arc<egui::Galley>, std::sync::Arc<egui::Galley>) {
    let colors = theme::palette(ui.ctx());
    (
        ui.painter().layout(
            label.into(),
            FontId::proportional(13.0),
            colors.text,
            width.max(40.0),
        ),
        ui.painter().layout(
            description.into(),
            FontId::proportional(11.5),
            colors.muted,
            width.max(40.0),
        ),
    )
}

pub(in crate::app) fn row_height(ui: &egui::Ui, label: &str, description: &str, width: f32) -> f32 {
    let (title, detail) = text(ui, label, description, width - 70.0);
    (16.0
        + title.size().y
        + if description.is_empty() {
            0.0
        } else {
            3.0 + detail.size().y
        })
    .max(38.0)
}

pub(in crate::app) fn choice(
    ui: &mut egui::Ui,
    number: usize,
    label: &str,
    description: &str,
    checked: bool,
    focused: bool,
) -> egui::Response {
    tagged_choice(ui, number, label, "", description, checked, focused)
}

/// `choice` with a short green tag after the label, such as "Recommended".
pub(in crate::app) fn tagged_choice(
    ui: &mut egui::Ui,
    number: usize,
    label: &str,
    tag: &str,
    description: &str,
    checked: bool,
    focused: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let width = ui.available_width();
    let (title, detail) = text(ui, label, description, width - 70.0);
    let height = row_height(ui, label, description, width);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let active = checked || focused || response.has_focus();
    // Borderless hover-highlighted list row with subtle violet left accent rail (Option 1).
    if active {
        ui.painter().rect_filled(rect, 8, colors.accent_bg);
        let rail = egui::Rect::from_min_size(
            rect.left_top() + egui::vec2(0.0, 4.0),
            Vec2::new(2.5, (rect.height() - 8.0).max(8.0)),
        );
        ui.painter().rect_filled(rail, 2, colors.accent);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 8, colors.hover);
    }
    let badge = egui::Rect::from_min_size(rect.min + egui::vec2(10.0, 8.0), Vec2::splat(20.0));
    ui.painter().rect_filled(
        badge,
        5,
        if active {
            colors.accent.linear_multiply(0.24)
        } else {
            prompt_ui::subtle(ui.ctx())
        },
    );
    ui.painter().text(
        badge.center(),
        egui::Align2::CENTER_CENTER,
        number.to_string(),
        FontId::proportional(10.5),
        if active { colors.accent } else { colors.muted },
    );
    let pos = rect.min + egui::vec2(39.0, 8.0);
    let detail_pos = pos + egui::vec2(0.0, title.size().y + 3.0);
    if !tag.is_empty() {
        ui.painter().text(
            pos + egui::vec2(title.size().x + 7.0, title.size().y / 2.0),
            egui::Align2::LEFT_CENTER,
            tag,
            FontId::proportional(11.0),
            colors.green,
        );
    }
    ui.painter().galley(pos, title, colors.text);
    if !description.is_empty() {
        ui.painter().galley(detail_pos, detail, colors.muted);
    }
    if checked {
        let c = rect.right_center() - egui::vec2(16.0, 0.0);
        ui.painter().add(egui::Shape::line(
            vec![
                c + egui::vec2(-4.0, 0.0),
                c + egui::vec2(-1.0, 3.0),
                c + egui::vec2(4.0, -3.0),
            ],
            Stroke::new(1.5, colors.green),
        ));
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), checked, label)
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(in crate::app) fn inline_custom_input(
    ui: &mut egui::Ui,
    draft: &mut String,
    id: egui::Id,
    width: f32,
    focus: bool,
    hint: &str,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let focused = focus || ui.memory(|m| m.has_focus(id));
    egui::Frame::new()
        .fill(prompt_ui::subtle(ui.ctx()))
        .stroke(Stroke::new(
            1.0,
            if focused {
                colors.accent
            } else {
                colors.border
            },
        ))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(10, 0))
        .show(ui, |ui| {
            // Same height as the buttons beside it.
            ui.set_width((width - 22.0).max(60.0));
            let response = ui.add(
                egui::TextEdit::singleline(draft)
                    .id(id)
                    .frame(false)
                    .min_size(Vec2::new(0.0, 30.0))
                    .vertical_align(Align::Center)
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(12.5))
                    .char_limit(4000)
                    .hint_text(RichText::new(hint).color(colors.dim)),
            );
            if focus {
                response.request_focus();
            }
            response
        })
        .inner
}

/// Skip and Submit share one width, so the pair stays put between questions.
pub(super) fn submit(ui: &mut egui::Ui, enabled: bool, last: bool) -> egui::Response {
    prompt_ui::sized_button(
        ui,
        if last { "Submit" } else { "Next" },
        prompt_ui::Button::Primary,
        enabled,
        prompt_ui::ACTION_WIDTH,
        true,
    )
}

pub(super) fn skip(ui: &mut egui::Ui) -> egui::Response {
    prompt_ui::sized_button(
        ui,
        "Skip",
        prompt_ui::Button::Secondary,
        true,
        prompt_ui::ACTION_WIDTH,
        false,
    )
}
