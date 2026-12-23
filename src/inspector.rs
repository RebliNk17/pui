//! Compact session sections: collapse, hide and drag to reorder.
use crate::icons::{self, Icon};
use eframe::egui::{self, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Card {
    Workflow,
    Environment,
    Context,
    Connectors,
    Outputs,
    Pulls,
    Jira,
    Changes,
    BackgroundTasks,
}
impl Card {
    pub const ALL: [Self; 9] = [
        Self::Environment,
        Self::Context,
        Self::Outputs,
        Self::Workflow,
        Self::Connectors,
        Self::Pulls,
        Self::Jira,
        Self::Changes,
        Self::BackgroundTasks,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Workflow => "Workflow",
            Self::Environment => "Environment",
            Self::Context => "Context",
            Self::Connectors => "Connectors",
            Self::Outputs => "Outputs",
            Self::Pulls => "Pull requests",
            Self::Jira => "Jira tickets",
            Self::Changes => "Changes",
            Self::BackgroundTasks => "Background tasks",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CardLayout {
    pub order: Vec<Card>,
    pub hidden: BTreeSet<Card>,
    pub collapsed: BTreeSet<Card>,
}
impl Default for CardLayout {
    fn default() -> Self {
        Self {
            order: Card::ALL.to_vec(),
            hidden: BTreeSet::from([Card::Changes, Card::Workflow]),
            collapsed: BTreeSet::new(),
        }
    }
}
impl CardLayout {
    pub fn normalize(&mut self) {
        let mut seen = BTreeSet::new();
        self.order.retain(|id| seen.insert(*id));
        for id in Card::ALL {
            if seen.insert(id) {
                self.order.push(id);
            }
        }
    }
    pub fn move_to(&mut self, source: Card, target: Card) {
        if source == target {
            return;
        }
        let Some(index) = self.order.iter().position(|c| *c == target) else {
            return;
        };
        self.order.retain(|c| *c != source);
        self.order.insert(index.min(self.order.len()), source);
    }
    pub fn menu(&mut self, ui: &mut egui::Ui) {
        crate::theme::menu_controls(ui);
        ui.set_min_width(200.0);
        ui.label(crate::theme::caption(ui, "SHOW"));
        ui.add_space(5.0);
        for card in Card::ALL {
            let mut visible = !self.hidden.contains(&card);
            if ui.checkbox(&mut visible, card.label()).changed() {
                if visible {
                    self.hidden.remove(&card);
                } else {
                    self.hidden.insert(card);
                }
            }
        }
        ui.separator();
        if ui.button("Collapse all cards").clicked() {
            self.collapsed.extend(Card::ALL);
            ui.close();
        }
        if ui.button("Expand all cards").clicked() {
            self.collapsed.clear();
            ui.close();
        }
        if ui.button("Reset to defaults").clicked() {
            *self = Self::default();
            ui.close();
        }
    }
}

#[cfg(test)]
pub fn stack(
    ui: &mut egui::Ui,
    layout: &mut CardLayout,
    summary: impl Fn(Card) -> String,
    header_action: Option<(Card, &str)>,
    context_fraction: Option<f32>,
    contents: impl FnMut(&mut egui::Ui, Card),
) -> Option<Card> {
    stack_actions(
        ui,
        layout,
        summary,
        |card| header_action.and_then(|(target, label)| (target == card).then_some(label)),
        context_fraction,
        contents,
    )
}

pub fn stack_actions<'a>(
    ui: &mut egui::Ui,
    layout: &mut CardLayout,
    summary: impl Fn(Card) -> String,
    header_action: impl Fn(Card) -> Option<&'a str>,
    context_fraction: Option<f32>,
    mut contents: impl FnMut(&mut egui::Ui, Card),
) -> Option<Card> {
    let colors = crate::theme::palette(ui.ctx());
    let visible: Vec<_> = layout
        .order
        .iter()
        .copied()
        .filter(|c| !layout.hidden.contains(c))
        .collect();
    if visible.is_empty() {
        ui.label(crate::theme::small(ui, "All cards are hidden."));
        ui.menu_button("Customize session details", |ui| layout.menu(ui));
    }
    let mut dropped = None;
    let mut move_by = None;
    let mut action = None;
    for (index, card) in visible.iter().copied().enumerate() {
        let id = ui.make_persistent_id(("inspector-card", card));
        let collapsed = layout.collapsed.contains(&card);
        let width = ui.available_width();
        let dragging = ui.ctx().is_being_dragged(id.with("grip"));
        let drag_layer = egui::LayerId::new(egui::Order::Tooltip, id);
        let layer = if dragging { drag_layer } else { ui.layer_id() };
        let source = ui.scope_builder(egui::UiBuilder::new().id_salt(card).layer_id(layer), |ui| {
            // 10px padding and a 1px border on each side. Missing the border made every card 2px
            // wider than the last, until the stack pushed the whole pane wider on each repaint.
            let inner_w = (width - 22.0).max(40.0);
            let frame = egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(
                    1.0,
                    if dragging {
                        colors.accent.gamma_multiply(0.55)
                    } else {
                        colors.border.gamma_multiply(0.85)
                    },
                ))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(10, 6));
            frame.show(ui, |ui| {
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = 20.0;
                ui.spacing_mut().button_padding = egui::vec2(6.0, 3.0);
                ui.horizontal(|ui| {
                    let button = header_action(card);
                    let gear = button.is_none() && !collapsed && card == Card::Connectors;
                    let grip_width = 18.0;
                    let button_width = 44.0;
                    let gear_width = ui.spacing().interact_size.y;
                    let spacing_x = ui.spacing().item_spacing.x;
                    let label_width = (ui.available_width()
                        - grip_width
                        - spacing_x
                        - if button.is_some() {
                            button_width + spacing_x
                        } else if gear {
                            gear_width + spacing_x
                        } else {
                            0.0
                        })
                    .max(30.0);
                    let (rect, response) = ui.allocate_exact_size(
                        Vec2::new(label_width, crate::theme::COMPACT_HEIGHT),
                        Sense::click(),
                    );
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::CollapsingHeader,
                            true,
                            !collapsed,
                            card.label(),
                        )
                    });
                    if response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(rect, 6, colors.surface);
                    }
                    let mut title_job = egui::text::LayoutJob::simple_singleline(
                        card.label().into(),
                        egui::FontId::proportional(12.0),
                        colors.text,
                    );
                    title_job.wrap.max_width = (rect.width() - 20.0).max(1.0);
                    title_job.wrap.max_rows = 1;
                    title_job.wrap.break_anywhere = true;
                    let title = ui.painter().layout_job(title_job);
                    if title.elided {
                        response.clone().on_hover_text(card.label());
                    }
                    let title_pos = rect.left_center() + egui::vec2(20.0, -title.size().y / 2.0);
                    let summary_left = title_pos.x + title.size().x + 8.0;
                    ui.painter().galley(title_pos, title, colors.text);
                    icons::chevron(
                        ui,
                        egui::Rect::from_center_size(
                            rect.left_center() + egui::vec2(7.0, 0.0),
                            Vec2::splat(12.0),
                        ),
                        !collapsed,
                        if response.hovered() || response.has_focus() {
                            colors.muted
                        } else {
                            colors.dim
                        },
                    );
                    if collapsed {
                        let text = summary(card);
                        // Keep all collapsed right-hand summaries (and the Context ring)
                        // aligned to one exact right edge (`rect.right()`), strictly to the
                        // left of `grip_rect` so the hover-only move handle never overlaps `64%`.
                        if let Some(fraction) = context_fraction.filter(|_| card == Card::Context) {
                            context_ring(ui, rect, fraction, &text);
                        } else if rect.right() - summary_left < 12.0 {
                            // No room beside the title: keep one row, summary on hover.
                            response.clone().on_hover_text(text);
                        } else {
                            let right = rect.right();
                            let mut job = egui::text::LayoutJob::simple_singleline(
                                text.clone(),
                                egui::FontId::proportional(11.0),
                                colors.muted,
                            );
                            job.wrap.max_width = (right - summary_left).max(1.0);
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            let galley = ui.painter().layout_job(job);
                            if galley.elided {
                                response.clone().on_hover_text(text);
                            }
                            let ink_right = galley
                                .rows
                                .first()
                                .map_or(galley.size().x, |row| row.rect().right());
                            let pos = egui::pos2(
                                right - ink_right,
                                rect.center().y - galley.size().y / 2.0,
                            );
                            ui.painter().galley(pos, galley, colors.muted);
                        }
                    }
                    if response.clicked()
                        || (response.has_focus()
                            && ui.input_mut(|i| {
                                i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
                                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                            }))
                    {
                        if collapsed {
                            layout.collapsed.remove(&card);
                        } else {
                            layout.collapsed.insert(card);
                        }
                    }
                    response.context_menu(|ui| layout.menu(ui));
                    let mut action_hot = false;
                    if let Some(label) = button {
                        let (btn_rect, btn_resp) = ui.allocate_exact_size(
                            Vec2::new(button_width, crate::theme::COMPACT_HEIGHT),
                            Sense::click(),
                        );
                        let btn_resp = btn_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let hot = btn_resp.hovered() || btn_resp.has_focus();
                        action_hot = hot;
                        if hot {
                            ui.painter().rect_filled(
                                egui::Rect::from_center_size(
                                    btn_rect.center(),
                                    Vec2::new(button_width, 22.0),
                                ),
                                5,
                                colors.hover,
                            );
                        }
                        let text_color = if hot { colors.text } else { colors.muted };
                        let galley = ui.painter().layout_no_wrap(
                            label.to_owned(),
                            egui::FontId::proportional(11.0),
                            text_color,
                        );
                        ui.painter().galley(
                            egui::pos2(
                                btn_rect.right() - galley.size().x - 6.0,
                                btn_rect.center().y - galley.size().y / 2.0,
                            ),
                            galley,
                            text_color,
                        );
                        btn_resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
                        });
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                egui::Id::new(("inspector-header-action", card)),
                                btn_rect,
                            )
                        });
                        if btn_resp.clicked() {
                            action = Some(card);
                        }
                    } else if gear {
                        let gear_resp = icons::button(ui, Icon::Settings, "Manage connectors");
                        action_hot = gear_resp.hovered() || gear_resp.has_focus();
                        if gear_resp.clicked() {
                            action = Some(card);
                        }
                    }
                    let (grip_rect, _) = ui.allocate_exact_size(
                        Vec2::new(grip_width, crate::theme::COMPACT_HEIGHT),
                        Sense::hover(),
                    );
                    let grip = ui.interact(grip_rect, id.with("grip"), Sense::click_and_drag());
                    let grip_hot = grip.hovered() || grip.has_focus() || dragging;
                    if response.hovered() || response.has_focus() || action_hot || grip_hot {
                        let tint = if grip_hot {
                            colors.muted
                        } else {
                            colors.dim.gamma_multiply(0.85)
                        };
                        icons::draw(ui, grip_rect, Icon::Grip, tint);
                    }
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::new(("inspector-header-rect", card)), rect);
                        d.insert_temp(egui::Id::new(("inspector-grip-rect", card)), grip_rect);
                        d.insert_temp(egui::Id::new(("inspector-grip-id", card)), grip.id);
                    });
                    grip.dnd_set_drag_payload(card);
                    let grip = grip.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(
                        "Hold and drag to reorder · arrow keys move · right-click for options",
                    );
                    if grip.has_focus() {
                        ui.memory_mut(|m| {
                            m.set_focus_lock_filter(
                                grip.id,
                                egui::EventFilter {
                                    vertical_arrows: true,
                                    ..Default::default()
                                },
                            )
                        });
                        if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) && index > 0 {
                            move_by = Some((card, visible[index - 1]));
                        }
                        if ui.input(|i| i.key_pressed(egui::Key::ArrowDown))
                            && index + 1 < visible.len()
                        {
                            move_by = Some((card, visible[index + 1]));
                        }
                    }
                    grip.context_menu(|ui| {
                        crate::theme::menu_controls(ui);
                        if ui
                            .add_enabled(index > 0, egui::Button::new("Move up"))
                            .clicked()
                        {
                            move_by = Some((card, visible[index - 1]));
                            ui.close();
                        }
                        if ui
                            .add_enabled(index + 1 < visible.len(), egui::Button::new("Move down"))
                            .clicked()
                        {
                            move_by = Some((card, visible[index + 1]));
                            ui.close();
                        }
                        if ui.button("Hide card").clicked() {
                            layout.hidden.insert(card);
                            ui.close();
                        }
                        ui.separator();
                        layout.menu(ui);
                    });
                });
                if !collapsed {
                    ui.add_space(4.0);
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    contents(ui, card);
                }
            });
        });
        if dragging {
            if let Some(pointer) = ui.ctx().pointer_interact_pos() {
                let offset_id = id.with("drag-offset");
                let offset = ui.ctx().data_mut(|d| {
                    *d.get_temp_mut_or_insert_with(offset_id, || egui::vec2(width - 28.0, 25.0))
                });
                let delta = pointer - offset - source.response.rect.min;
                ui.ctx().transform_layer_shapes(
                    drag_layer,
                    egui::emath::TSTransform::from_translation(delta),
                );
                ui.painter().rect_stroke(
                    source.response.rect,
                    0,
                    Stroke::new(1.0, colors.border),
                    egui::StrokeKind::Inside,
                );
            }
        }
        if let Some(payload) = source.response.dnd_hover_payload::<Card>() {
            if *payload != card {
                let rect = source.response.rect;
                let y = if layout.order.iter().position(|c| c == payload.as_ref())
                    < layout.order.iter().position(|c| *c == card)
                {
                    rect.bottom() + 4.0
                } else {
                    rect.top() - 4.0
                };
                ui.painter().line_segment(
                    [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                    Stroke::new(2.0, colors.accent),
                );
            }
        }
        if let Some(payload) = source.response.dnd_release_payload::<Card>() {
            dropped = Some((*payload, card));
        }
        if index + 1 < visible.len() {
            ui.add_space(7.0);
        }
    }
    if let Some((source, target)) = dropped.or(move_by) {
        layout.move_to(source, target);
    }
    action
}

pub(crate) const CONTEXT_RING_RADIUS: f32 = 11.0;

/// Collapsed Context summary: a usage ring with the percentage inside. The
/// unfilled track is the context that is still left.
fn context_ring(ui: &egui::Ui, row: egui::Rect, fraction: f32, text: &str) {
    let colors = crate::theme::palette(ui.ctx());
    let radius = CONTEXT_RING_RADIUS;
    let stroke = 2.0;
    // Outer right edge of the stroked circle lands at exact `row.right()` (`center.x + radius + stroke * 0.5`).
    let center = row.right_center() - egui::vec2(radius + stroke * 0.5, 0.0);
    let painter = ui.painter();
    painter.circle_stroke(center, radius, egui::Stroke::new(stroke, colors.hover));
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.005 {
        let sweep = fraction * std::f32::consts::TAU;
        let segments = (fraction * 40.0).ceil().max(4.0) as usize;
        let start = -std::f32::consts::FRAC_PI_2;
        let points = (0..=segments)
            .map(|i| {
                let angle = start + sweep * i as f32 / segments as f32;
                center + radius * egui::vec2(angle.cos(), angle.sin())
            })
            .collect();
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(stroke, colors.blue),
        ));
    }
    // Shrink the label so "100%" / "~89%" stay inside the ring.
    let mut size = 9.0;
    let galley = loop {
        let galley = painter.layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(size),
            colors.muted,
        );
        if galley.size().x <= (radius - stroke) * 2.0 - 2.0 || size <= 6.5 {
            break galley;
        }
        size -= 0.5;
    };
    painter.galley(center - galley.size() / 2.0, galley, colors.muted);
}

pub fn detail(ui: &mut egui::Ui, label: &str, value: &str) {
    let colors = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(40.0), 18.0),
        Sense::hover(),
    );
    let painter = ui.painter();
    let label_galley = painter.layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(10.5),
        colors.muted,
    );
    let max_val_w = (rect.width() - label_galley.size().x - 10.0).max(16.0);
    let mut val_job = egui::text::LayoutJob::simple_singleline(
        value.to_owned(),
        egui::FontId::proportional(10.5),
        colors.text,
    );
    val_job.wrap.max_width = max_val_w;
    val_job.wrap.max_rows = 1;
    val_job.wrap.break_anywhere = true;
    val_job.wrap.overflow_character = Some('…');
    let val_galley = painter.layout_job(val_job);
    let elided = val_galley.elided;
    painter.galley(
        egui::pos2(rect.left(), rect.center().y - label_galley.size().y / 2.0),
        label_galley,
        colors.muted,
    );
    painter.galley(
        egui::pos2(
            rect.right() - val_galley.size().x,
            rect.center().y - val_galley.size().y / 2.0,
        ),
        val_galley,
        colors.text,
    );
    if elided {
        response.on_hover_text(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(ctx: &egui::Context, layout: &mut CardLayout, events: Vec<egui::Event>) {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(350.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    stack(
                        ui,
                        layout,
                        |_| "Idle".into(),
                        None,
                        None,
                        |ui, _| {
                            ui.label("Card body");
                        },
                    )
                });
            },
        );
    }
    #[test]
    fn card_header_click_collapses_and_reopens() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut layout = CardLayout::default();
        frame(&ctx, &mut layout, vec![]);
        let pos = egui::pos2(65.0, 33.0);
        for expected in [true, false] {
            frame(
                &ctx,
                &mut layout,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            frame(
                &ctx,
                &mut layout,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert_eq!(layout.collapsed.contains(&Card::Environment), expected);
        }
    }
    #[test]
    fn cards_fit_short_and_long_content_without_nested_scrollbars_and_fully_collapse() {
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            theme.apply(&ctx);
            let mut layout = CardLayout {
                hidden: Card::ALL
                    .into_iter()
                    .filter(|c| *c != Card::Environment)
                    .collect(),
                ..Default::default()
            };
            let mut height = 0.0;
            let mut renders = 0;
            let mut render = |layout: &mut CardLayout, long: bool| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(350.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let start = ui.cursor().top();
                            stack(
                                ui,
                                layout,
                                |_| "Idle".into(),
                                None,
                                None,
                                |ui, _| {
                                    renders += 1;
                                    for _ in 0..if long { 80 } else { 1 } {
                                        ui.label("Card body");
                                    }
                                },
                            );
                            height = ui.cursor().top() - start;
                        });
                    },
                );
                height
            };
            let short = render(&mut layout, false);
            let long = render(&mut layout, true);
            assert!(short < 110.0, "Short card must shrink to content: {short}");
            assert!(
                long > 800.0,
                "Long body must fit full content naturally without an inner 420pt scrollbar cap: {long}"
            );
            layout.collapsed.insert(Card::Environment);
            let collapsed = render(&mut layout, true);
            assert!(
                (collapsed - (crate::theme::COMPACT_HEIGHT + 20.0)).abs() < 3.0,
                "Collapsed card must contain only its header, card margin, and spacing: {collapsed}"
            );
            assert_eq!(renders, 2, "Collapsed content must not be rendered");
        }
    }
    #[test]
    fn nested_card_bodies_keep_their_height_below_the_sidebar_viewport() {
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            for viewport_height in [360.0, 600.0] {
                let ctx = egui::Context::default();
                crate::theme::install(&ctx);
                theme.apply(&ctx);
                let mut layout = CardLayout::default();
                for _ in 0..3 {
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(350.0, viewport_height),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                egui::ScrollArea::vertical().show(ui, |ui| {
                                    let mut last_body_bottom = 0.0_f32;
                                    stack(ui, &mut layout, |_| String::new(), None, None, |ui, card| {
                                        for _ in 0..if card == Card::Environment { 8 } else { 2 } {
                                            ui.label("Card content must fit, even below the viewport.");
                                        }
                                        last_body_bottom = ui.min_rect().bottom();
                                    });
                                    assert!(
                                        ui.min_rect().bottom() >= last_body_bottom,
                                        "The outer sidebar must include the last card's entire body"
                                    );
                                });
                            });
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn environment_detail_rows_are_compact() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut layout = CardLayout::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                stack(
                    ui,
                    &mut layout,
                    |_| String::new(),
                    None,
                    None,
                    |ui, card| {
                        if card == Card::Environment {
                            let top = ui.cursor().top();
                            for label in ["Repository", "Branch", "Started", "Cost"] {
                                detail(ui, label, "value");
                            }
                            assert!(ui.cursor().top() - top <= 120.0);
                        }
                    },
                );
            });
        });
    }

    #[test]
    fn right_click_header_opens_visibility_menu() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut layout = CardLayout::default();
        frame(&ctx, &mut layout, vec![]);
        frame(&ctx, &mut layout, vec![]);
        let pos = egui::pos2(65.0, 33.0);
        frame(
            &ctx,
            &mut layout,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        frame(
            &ctx,
            &mut layout,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(egui::Popup::is_any_open(&ctx));
        assert!(!layout.collapsed.contains(&Card::Environment));
    }
    #[test]
    fn dragging_grip_reorders_cards() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut layout = CardLayout::default();
        frame(&ctx, &mut layout, vec![]);
        frame(&ctx, &mut layout, vec![]);
        let bounds = |kind, card| {
            ctx.data(|d| {
                d.get_temp::<egui::Rect>(egui::Id::new((kind, card)))
                    .unwrap()
            })
        };
        let start = bounds("inspector-grip-rect", Card::Environment).center();
        let end = bounds("inspector-header-rect", Card::Context).center();
        frame(
            &ctx,
            &mut layout,
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        frame(&ctx, &mut layout, vec![egui::Event::PointerMoved(end)]);
        frame(&ctx, &mut layout, vec![egui::Event::PointerMoved(end)]);
        frame(
            &ctx,
            &mut layout,
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_ne!(
            layout.order[0],
            Card::Environment,
            "drag should move Environment below another card"
        );
    }
    #[test]
    fn contents_of_any_width_never_resize_a_resizable_side_panel() {
        for right in [false, true] {
            for content in [120.0, 302.0, 900.0] {
                let ctx = egui::Context::default();
                for _ in 0..20 {
                    let _ = ctx.run(Default::default(), |ctx| {
                        let panel = if right {
                            egui::SidePanel::right("any-pane")
                        } else {
                            egui::SidePanel::left("any-pane")
                        };
                        let panel = panel
                            .resizable(true)
                            .default_width(300.0)
                            .width_range(220.0..=600.0)
                            .show(ctx, |ui| {
                                ui.allocate_exact_size(Vec2::new(content, 20.0), Sense::hover());
                            });
                        assert_eq!(panel.response.rect.width(), 300.0, "{right} {content}");
                    });
                }
            }
        }
    }
    #[test]
    fn many_cards_never_widen_a_side_panel_while_it_repaints() {
        for collapsed in [false, true] {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut layout = CardLayout::default();
            layout.hidden.clear();
            if collapsed {
                layout.collapsed.extend(Card::ALL);
            }
            let mut widths = vec![];
            for _ in 0..30 {
                let _ = ctx.run(Default::default(), |ctx| {
                    let panel = egui::SidePanel::right("details-growth")
                        .default_width(300.0)
                        .width_range(220.0..=600.0)
                        .show(ctx, |ui| {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width() - 12.0);
                                    stack(
                                        ui,
                                        &mut layout,
                                        |_| "1".into(),
                                        None,
                                        None,
                                        |ui, _| {
                                            detail(ui, "Branch", "a-long-branch-name-that-is-cut");
                                        },
                                    );
                                });
                        });
                    widths.push(panel.response.rect.width());
                });
            }
            assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
        }
    }
    #[test]
    fn collapsed_summary_shares_the_title_row_with_the_header_action() {
        for (width, fits) in [(184.0, false), (280.0, true), (400.0, true)] {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut layout = CardLayout {
                collapsed: Card::ALL.into_iter().collect(),
                ..Default::default()
            };
            let mut labels: Vec<(String, egui::Rect)> = vec![];
            for _ in 0..2 {
                let output = ctx.run(Default::default(), |ctx| {
                    egui::SidePanel::left("summary-row-test")
                        .exact_width(width)
                        .show(ctx, |ui| {
                            stack_actions(
                                ui,
                                &mut layout,
                                |card| if card == Card::Pulls { "3" } else { "" }.into(),
                                |card| (card == Card::Pulls).then_some("View"),
                                None,
                                |_, _| panic!("collapsed body rendered"),
                            );
                        });
                });
                labels = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some((
                            t.galley.text().to_owned(),
                            t.galley.rect.translate(t.pos.to_vec2()),
                        )),
                        _ => None,
                    })
                    .collect();
            }
            let find = |text: &str| labels.iter().find(|(s, _)| s == text).map(|(_, r)| *r);
            let title = find("Pull requests").unwrap();
            let view = find("View").unwrap();
            match find("3") {
                Some(count) => {
                    assert!(
                        (count.center().y - title.center().y).abs() < 1.5,
                        "{labels:?}"
                    );
                    assert!(count.left() > title.right() && count.right() < view.left());
                }
                None => assert!(!fits, "count missing at {width}: {labels:?}"),
            }
        }
    }
    #[test]
    fn flat_sections_and_collapsed_context_fit_narrow_themed_panels() {
        fn inspect(
            shape: &egui::Shape,
            labels: &mut Vec<(String, egui::Rect)>,
            rects: &mut Vec<egui::epaint::RectShape>,
            circles: &mut Vec<egui::epaint::CircleShape>,
            arcs: &mut Vec<egui::epaint::PathShape>,
            lines: &mut usize,
        ) {
            match shape {
                egui::Shape::Text(t) => labels.push((
                    t.galley.text().into(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                egui::Shape::Rect(r) => rects.push(r.clone()),
                egui::Shape::Circle(c) => circles.push(*c),
                egui::Shape::Path(p) => arcs.push(p.clone()),
                egui::Shape::LineSegment { points, stroke }
                    if (points[1].x - points[0].x).abs() > 100.0 && stroke.width == 1.0 =>
                {
                    *lines += 1
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        inspect(s, labels, rects, circles, arcs, lines);
                    }
                }
                _ => {}
            }
        }
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            for zoom in [1.0, 1.5] {
                for width in [184.0, 280.0, 400.0] {
                    for fraction in [None, Some(0.0), Some(0.35), Some(1.0)] {
                        let ctx = egui::Context::default();
                        crate::theme::install(&ctx);
                        theme.apply(&ctx);
                        ctx.set_zoom_factor(zoom);
                        let mut layout = CardLayout {
                            collapsed: Card::ALL.into_iter().collect(),
                            ..Default::default()
                        };
                        let mut labels = vec![];
                        let mut rects = vec![];
                        let mut circles = vec![];
                        let mut arcs = vec![];
                        let mut lines = 0;
                        for _ in 0..2 {
                            let output = ctx.run(
                                egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(900.0, 900.0),
                                    )),
                                    ..Default::default()
                                },
                                |ctx| {
                                    egui::SidePanel::left("compact-section-test")
                                        .exact_width(width + 16.0)
                                        .frame(egui::Frame::new().inner_margin(8))
                                        .show(ctx, |ui| {
                                            stack(
                                                ui,
                                                &mut layout,
                                                |card| {
                                                    if card == Card::Context {
                                                        if fraction.is_some() {
                                                            "35%"
                                                        } else {
                                                            "Not reported"
                                                        }
                                                    } else {
                                                        "Waiting for permission to run a tool"
                                                    }
                                                    .into()
                                                },
                                                None,
                                                fraction,
                                                |_, _| panic!("collapsed body rendered"),
                                            );
                                        });
                                },
                            );
                            labels.clear();
                            rects.clear();
                            circles.clear();
                            arcs.clear();
                            lines = 0;
                            for s in output.shapes {
                                inspect(
                                    &s.shape,
                                    &mut labels,
                                    &mut rects,
                                    &mut circles,
                                    &mut arcs,
                                    &mut lines,
                                );
                            }
                        }
                        let title = labels.iter().find(|(s, _)| s == "Context").unwrap().1;
                        let summary = labels
                            .iter()
                            .find(|(s, _)| {
                                s == if fraction.is_some() {
                                    "35%"
                                } else {
                                    "Not reported"
                                }
                            })
                            .unwrap()
                            .1;
                        assert!(
                            summary.left() > title.right(),
                            "Context summary overlaps title at {width}/{zoom}: {labels:?}"
                        );
                        assert!(
                            labels
                                .iter()
                                .all(|(_, r)| r.right() <= width + 9.0 && r.left() >= 7.0),
                            "Text overflow at {width}/{zoom}: {labels:?}"
                        );
                        let environment =
                            labels.iter().find(|(s, _)| s == "Environment").unwrap().1;
                        assert!(
                            labels
                                .iter()
                                .filter(|(_, r)| (r.center().y - environment.center().y).abs()
                                    < 1.0
                                    && r.left() > environment.left())
                                .all(|(_, r)| r.left() >= environment.right() + 7.0),
                            "Long status must not collide with its title: {labels:?}"
                        );
                        assert_eq!(
                            lines, 0,
                            "A2 uses rounded cards instead of flat horizontal rules"
                        );
                        assert!(
                            rects
                                .iter()
                                .filter(|r| r.stroke.width > 0.0 && r.rect.height() > 20.0)
                                .count()
                                >= 7,
                            "each visible A2 section renders inside a rounded card"
                        );
                        let colors = crate::theme::palette(&ctx);
                        let fills: Vec<_> = arcs
                            .iter()
                            .filter(|p| {
                                p.stroke.color == egui::epaint::ColorMode::Solid(colors.blue)
                            })
                            .collect();
                        if let Some(fraction) = fraction {
                            let ring = circles
                                .iter()
                                .find(|c| c.radius == CONTEXT_RING_RADIUS)
                                .expect("context ring");
                            let inner = egui::Rect::from_center_size(
                                ring.center,
                                egui::Vec2::splat(ring.radius * 2.0),
                            );
                            assert!(
                                inner.contains_rect(summary),
                                "percentage must sit inside the ring: {summary:?} {inner:?}"
                            );
                            assert_eq!(fills.len(), usize::from(fraction > 0.0));
                        } else {
                            assert!(fills.is_empty());
                            assert!(circles.is_empty());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn repeated_keyboard_reorder_keeps_focus_on_the_same_section() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut layout = CardLayout::default();
        frame(&ctx, &mut layout, vec![]);
        let id = ctx.data(|d| {
            d.get_temp::<egui::Id>(egui::Id::new(("inspector-grip-id", Card::Environment)))
                .unwrap()
        });
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&ctx, &mut layout, vec![]);
        for key in [
            egui::Key::ArrowDown,
            egui::Key::ArrowDown,
            egui::Key::ArrowUp,
        ] {
            frame(
                &ctx,
                &mut layout,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(ctx.memory(|m| m.has_focus(id)));
            frame(
                &ctx,
                &mut layout,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        assert_eq!(layout.order[1], Card::Environment);
    }

    #[test]
    fn old_card_heights_are_ignored_without_losing_visibility_or_order() {
        let restored: CardLayout = serde_json::from_str(r#"{"heights":{"Outputs":800},"collapsed":["Context"],"hidden":["Changes"],"order":["Workflow","Environment"]}"#).unwrap();
        assert!(restored.collapsed.contains(&Card::Context));
        assert!(restored.hidden.contains(&Card::Changes));
        assert_eq!(restored.order[0], Card::Workflow);
        assert!(
            serde_json::to_value(restored)
                .unwrap()
                .get("heights")
                .is_none()
        );
    }
    #[test]
    fn move_both_directions_and_preserve_hidden() {
        let mut l = CardLayout::default();
        l.move_to(Card::Environment, Card::Outputs);
        assert_eq!(
            l.order[..3],
            [Card::Context, Card::Outputs, Card::Environment]
        );
        l.move_to(Card::Environment, Card::Context);
        assert_eq!(l.order[0], Card::Environment);
        assert!(l.hidden.contains(&Card::Changes));
    }
    #[test]
    fn normalize_old_preferences_without_duplicates() {
        let mut l = CardLayout {
            order: vec![Card::Context, Card::Context],
            ..Default::default()
        };
        l.normalize();
        assert_eq!(l.order.len(), Card::ALL.len());
        assert_eq!(l.order[0], Card::Context);
    }
}
