//! The composer's settings row: where the chat runs on the left, how it runs on
//! the right. It is always one row; as space runs out, labels give way to icons
//! in a fixed order, and the model name shortens last.

use super::model_picker::model_label;
use super::*;

/// Minimum free space kept between the left and right groups.
const GROUP_GAP: f32 = 8.0;
pub(super) const SPACING: f32 = 2.0;
/// Width of any control reduced to its icon.
pub(super) const ICON_CHIP: f32 = 26.0;
/// One text size, icon size and center line for the whole row.
pub(super) const TEXT: f32 = 11.5;
pub(super) const ICON: f32 = 10.5;
/// Icon center and label start, from the left edge of a control.
pub(super) const ICON_CENTER: f32 = 11.5;
pub(super) const LABEL_START: f32 = 21.5;
const PADDING: f32 = 6.0;
const MAX_LABEL: f32 = 130.0;
/// Prefer icons elsewhere before shortening the model name below this.
const MODEL_COMFORT: f32 = 150.0;
const MODEL_TIGHT: f32 = 64.0;
const ATTEMPTS: f32 = 28.0;
const RING: f32 = 24.0;

/// Natural widths; `None` means the control is not shown for this chat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Widths {
    pub environment: Option<f32>,
    pub location: Option<f32>,
    pub branch: Option<f32>,
    pub attempts: Option<f32>,
    pub ring: Option<f32>,
    pub model: f32,
    pub effort: f32,
    pub permission: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Layout {
    /// Environment and Local/Remote show icons only.
    pub place_icons: bool,
    pub branch_icon: bool,
    pub effort_icon: bool,
    pub permission_icon: bool,
    pub hide_ring: bool,
    pub model: f32,
}

fn used_without_model(w: &Widths, l: &Layout) -> f32 {
    let icon = |compact: bool, width: f32| if compact { ICON_CHIP } else { width };
    let items = [
        w.environment.map(|x| icon(l.place_icons, x)),
        w.location.map(|x| icon(l.place_icons, x)),
        w.branch.map(|x| icon(l.branch_icon, x)),
        w.attempts,
        w.ring.filter(|_| !l.hide_ring),
        Some(icon(l.effort_icon, w.effort)),
        Some(icon(l.permission_icon, w.permission)),
    ];
    items.iter().flatten().map(|x| x + SPACING).sum::<f32>() + GROUP_GAP
}

pub(super) fn layout(available: f32, w: &Widths) -> Layout {
    let mut result = Layout::default();
    for level in 0..=5 {
        result.place_icons = level >= 1;
        result.branch_icon = level >= 2;
        result.effort_icon = level >= 3;
        result.permission_icon = level >= 4;
        result.hide_ring = level >= 5;
        let room = available - used_without_model(w, &result);
        let wanted = w.model.min(if level < 3 {
            MODEL_COMFORT
        } else {
            MODEL_TIGHT
        });
        result.model = w.model.min(room).max(ICON_CHIP);
        // The last level still shows the model, as its logo if need be.
        if room >= wanted || (level == 4 && room >= ICON_CHIP) {
            break;
        }
    }
    result
}

/// Popup frames add margins/strokes beyond the requested width. Keep a gutter
/// so composer popups never spill into a neighbouring native browser page,
/// which would hide the page while the popup is open.
const POPUP_GUTTER: f32 = 16.0;

/// Shift a popup anchor horizontally so a `TOP_START` popup of `width`
/// stays inside `bounds` (the chat pane).
pub(super) fn fit_anchor(anchor: egui::Rect, width: f32, bounds: egui::Rect) -> egui::Rect {
    let left = anchor
        .left()
        .min(bounds.right() - width - POPUP_GUTTER)
        .max(bounds.left());
    anchor.translate(Vec2::new(left - anchor.left(), 0.0))
}

pub(super) struct Chip<'a> {
    pub icon: Icon,
    pub label: &'a str,
    pub a11y: &'a str,
    pub tip: &'a str,
    pub compact: bool,
    pub highlight: bool,
}

/// Row text centered on its capital letters, like the icons beside it. Centering
/// the line box instead leaves the text visibly low.
pub(super) fn row_text(ui: &egui::Ui, text: &str, rect: egui::Rect, font: FontId, color: Color32) {
    let capital = ui
        .painter()
        .layout_no_wrap("H".into(), font.clone(), color)
        .mesh_bounds
        .center()
        .y;
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap.max_width = rect.width().max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        egui::pos2(rect.left(), rect.center().y - capital),
        galley,
        color,
    );
}

pub(super) fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(text.into(), FontId::proportional(TEXT), Color32::WHITE)
        .size()
        .x
        .ceil()
}

fn chip_width(ui: &egui::Ui, label: &str) -> f32 {
    text_width(ui, label).min(MAX_LABEL) + LABEL_START + PADDING
}

/// An icon with a label, or just the icon when `compact`.
pub(super) fn chip(ui: &mut egui::Ui, id: &str, chip: Chip<'_>) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let width = if chip.compact {
        ICON_CHIP
    } else {
        chip_width(ui, chip.label)
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::hover());
    let response = ui.interact(rect, composer_text::widget_id(ui.ctx(), id), Sense::click());
    let hot = response.hovered() || response.has_focus();
    if chip.highlight || hot {
        ui.painter().rect_filled(
            rect,
            6,
            if chip.highlight {
                colors.accent_bg
            } else {
                colors.hover
            },
        );
    }
    let color = if hot { colors.text } else { colors.muted };
    let icon_center = if chip.compact {
        rect.center()
    } else {
        egui::pos2(rect.left() + ICON_CENTER, rect.center().y)
    };
    icons::draw_fitted(
        ui,
        icon_center,
        ICON,
        chip.icon,
        if chip.highlight { colors.accent } else { color },
    );
    if !chip.compact {
        row_text(
            ui,
            chip.label,
            egui::Rect::from_min_max(
                egui::pos2(rect.left() + LABEL_START, rect.top()),
                egui::pos2(rect.right() - PADDING, rect.bottom()),
            ),
            FontId::proportional(TEXT),
            color,
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, chip.a11y));
    let tip = if chip.compact {
        format!("{}\n{}", chip.label, chip.tip)
    } else {
        chip.tip.to_owned()
    };
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

impl Pui {
    pub(super) fn model_logo(&self) -> &str {
        super::model_picker::logo(&self.state.provider, &self.state.model)
    }

    pub(super) fn model_chip_width(&self, ui: &egui::Ui) -> f32 {
        let logo = if icons::has_provider_logo(self.model_logo()) {
            LABEL_START
        } else {
            PADDING
        };
        text_width(ui, &model_label(&self.state)) + logo + PADDING
    }

    pub(super) fn effort_chip_width(&self, ui: &egui::Ui) -> f32 {
        text_width(ui, &thinking_label(&self.state.thinking)) + LABEL_START + PADDING
    }

    pub(super) fn composer_settings_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let side = self.side_chat.rendering;
        let environment = (!side).then(|| self.environment_label());
        let location = self.run_location_visible();
        let branch = self.composer_branch_label();
        let attempts = self.parallel_attempts_eligible();
        let ring = self.demo || crate::context::usage_fraction(&self.state).is_some();
        let widths = Widths {
            environment: environment.as_deref().map(|label| chip_width(ui, label)),
            location: location.then(|| {
                let remote = self.active_cloud_host().is_some();
                chip_width(ui, Self::run_location_label(remote))
            }),
            branch: branch.as_deref().map(|label| chip_width(ui, label)),
            attempts: attempts.then_some(ATTEMPTS),
            ring: ring.then_some(RING),
            model: self.model_chip_width(ui),
            effort: self.effort_chip_width(ui),
            permission: self.permission_chip_width(ui),
        };
        let row = layout(ui.available_width(), &widths);
        let response = ui.horizontal(|ui| {
            ui.set_height(26.0);
            theme::compact_controls(ui);
            ui.spacing_mut().item_spacing.x = SPACING;
            if let Some(label) = &environment {
                self.environment_chip(ui, label, row.place_icons);
            }
            if location {
                self.run_location_chip(ui, row.place_icons);
            }
            if let Some(label) = &branch {
                self.composer_branch_chip(ui, ctx, label, row.branch_icon);
            }
            if attempts {
                self.parallel_attempts_selector(ui);
            }
            if ring && !row.hide_ring {
                self.composer_context_ring(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                self.permission_button_sized(ui, row.permission_icon);
                self.effort_button_sized(ui, row.effort_icon);
                self.model_button_sized(ui, row.model);
            });
        });
        #[cfg(test)]
        ctx.data_mut(|d| {
            d.insert_temp(
                composer_text::widget_id(ctx, "composer-settings-row"),
                response.response.rect,
            );
        });
        let _ = response;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widths() -> Widths {
        Widths {
            environment: Some(52.0),
            location: Some(62.0),
            branch: Some(76.0),
            attempts: Some(ATTEMPTS),
            ring: Some(RING),
            model: 96.0,
            effort: 52.0,
            permission: 48.0,
        }
    }

    #[test]
    fn wide_row_shows_every_label() {
        assert_eq!(
            layout(800.0, &widths()),
            Layout {
                model: 96.0,
                ..Default::default()
            }
        );
    }

    #[test]
    fn narrowing_turns_labels_into_icons_in_order_and_never_overflows() {
        let w = widths();
        let mut last = [false; 5];
        for available in (215..=800).rev().map(|x| x as f32) {
            let l = layout(available, &w);
            assert!(
                used_without_model(&w, &l) + l.model <= available + 0.01,
                "overflow at {available}: {l:?}"
            );
            let now = [
                l.place_icons,
                l.branch_icon,
                l.effort_icon,
                l.permission_icon,
                l.hide_ring,
            ];
            assert!(
                now.is_sorted_by(|a, b| a >= b),
                "order at {available}: {l:?}"
            );
            assert!(
                last.iter().zip(&now).all(|(was, is)| !was || *is),
                "label returned while narrowing at {available}: {l:?}"
            );
            last = now;
        }
        // The reported narrow pane: places become icons, the model stays readable.
        let l = layout(300.0, &w);
        assert!(l.place_icons && l.model >= MODEL_TIGHT, "{l:?}");
    }

    #[test]
    fn popup_anchor_stays_inside_the_chat_pane() {
        let bounds = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(530.0, 900.0));
        let button = egui::Rect::from_min_size(egui::pos2(270.0, 860.0), Vec2::new(40.0, 28.0));
        let fitted = fit_anchor(button, 275.0, bounds);
        assert_eq!(fitted.right() - fitted.left(), button.width());
        assert!(fitted.left() + 275.0 + POPUP_GUTTER <= bounds.right());
        assert_eq!(fitted.top(), button.top());
        // Already fits: untouched. Pane narrower than popup: pinned left.
        let narrow = egui::Rect::from_min_size(egui::pos2(20.0, 860.0), Vec2::new(40.0, 28.0));
        assert_eq!(fit_anchor(narrow, 275.0, bounds), narrow);
        let tiny = egui::Rect::from_min_max(egui::pos2(10.0, 0.0), egui::pos2(200.0, 900.0));
        assert_eq!(fit_anchor(button, 275.0, tiny).left(), 10.0);
    }
}
