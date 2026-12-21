//! Single-letter accelerators belong to the open chat menu, never the composer.
use super::*;

pub(super) fn read(ui: &egui::Ui) -> Option<egui::Key> {
    if !ui.is_enabled() || !prompt_ui::keyboard_available(ui) {
        return None;
    }
    let deepest =
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item.is_none());
    let mut shortcut = None;
    ui.input_mut(|input| {
        let cancelling = input.key_pressed(egui::Key::Escape);
        input.events.retain(|event| match event {
            // A key press also produces Text. Consume that even when closing the
            // menu so the accelerator cannot replace a focused draft or title.
            egui::Event::Text(_) | egui::Event::Paste(_) => false,
            egui::Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } if matches!(
                key,
                egui::Key::R
                    | egui::Key::P
                    | egui::Key::M
                    | egui::Key::A
                    | egui::Key::H
                    | egui::Key::D
            ) && (*modifiers == egui::Modifiers::NONE
                || *modifiers == egui::Modifiers::SHIFT) =>
            {
                if deepest && !cancelling && *pressed && !repeat && shortcut.is_none() {
                    shortcut = Some(*key);
                }
                false
            }
            _ => true,
        });
    });
    shortcut
}

/// Crisp Quiet Mac menu row with a monochrome 13px leading vector icon, aligned label,
/// optional right-aligned single-letter shortcut, and subtle hover highlight.
pub(super) fn icon_row(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    key: Option<egui::Key>,
    shortcut: Option<egui::Key>,
    danger: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let width = ui.available_width().clamp(170.0, 214.0);
    let height = 26.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hot = response.hovered() || response.has_focus();
    if hot {
        let fill = if danger {
            colors.red.gamma_multiply(0.14)
        } else {
            colors.hover
        };
        ui.painter().rect_filled(rect, 5, fill);
    }
    let icon_color = if danger {
        colors.red
    } else if hot {
        colors.text
    } else {
        colors.muted
    };
    let text_color = if danger { colors.red } else { colors.text };
    icons::draw(
        ui,
        egui::Rect::from_center_size(
            rect.left_center() + egui::vec2(13.0, 0.0),
            Vec2::splat(13.0),
        ),
        icon,
        icon_color,
    );
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), FontId::proportional(12.0), text_color);
    ui.painter().galley(
        egui::pos2(rect.left() + 27.0, rect.center().y - galley.size().y * 0.5),
        galley,
        text_color,
    );
    if let Some(k) = key {
        let hint = ui.painter().layout_no_wrap(
            k.name().to_owned(),
            FontId::proportional(10.5),
            colors.dim,
        );
        ui.painter().galley(
            egui::pos2(
                rect.right() - 8.0 - hint.size().x,
                rect.center().y - hint.size().y * 0.5,
            ),
            hint,
            colors.dim,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let _ = shortcut;
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    key: egui::Key,
    shortcut: Option<egui::Key>,
    danger: bool,
) -> bool {
    icon_row(ui, icon, label, Some(key), shortcut, danger).clicked() || shortcut == Some(key)
}

#[cfg(test)]
mod tests;
