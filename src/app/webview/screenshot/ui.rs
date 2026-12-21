//! Quiet Mac screenshot utility. No keyboard shortcut can authorize capture/add.
use super::*;

#[derive(Default)]
pub(super) struct Decision {
    pub cancel: bool,
    pub capture: bool,
    pub review: bool,
    pub add: bool,
}

fn button(ui: &mut egui::Ui, label: &str, kind: prompt_ui::Button, enabled: bool) -> bool {
    let display = if ui.available_width() < 180.0 {
        match label {
            "Capture viewport" => "Capture\nviewport",
            "Add image to draft" => "Add image\nto draft",
            "Back to editing" => "Back to\nediting",
            _ => label,
        }
    } else {
        label
    };
    let response = prompt_ui::button(ui, display, kind, enabled);
    if label == "Cancel"
        && ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::new("screenshot-focus-cancel")))
            .unwrap_or(false)
    {
        response.request_focus();
    }
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(egui::Id::new(("screenshot-control", label)), response.rect);
        d.insert_temp(egui::Id::new(("screenshot-control-id", label)), response.id);
    });
    // Never let modifier chords act as consent, even via pointer activation.
    response.clicked()
        && ui.is_enabled()
        && enabled
        && ui.input(|i| {
            i.modifiers.is_none()
                && !i.events.iter().any(
                    |e| matches!(e, egui::Event::Key { pressed: true, modifiers, .. } if !modifiers.is_none()),
                )
        })
}

fn color_button(ui: &mut egui::Ui, color: AnnotationColor, selected: bool) -> bool {
    let label = color.label();
    let display = format!("   {label}");
    let kind = if selected {
        prompt_ui::Button::Primary
    } else {
        prompt_ui::Button::Secondary
    };
    let response = prompt_ui::button(ui, &display, kind, true);
    let swatch_center = egui::pos2(response.rect.left() + 11.0, response.rect.center().y);
    ui.painter()
        .circle_filled(swatch_center, 4.5, color.color32());
    ui.painter().circle_stroke(
        swatch_center,
        4.5,
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(190)),
    );
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(egui::Id::new(("screenshot-control", label)), response.rect);
        d.insert_temp(egui::Id::new(("screenshot-control-id", label)), response.id);
    });
    response.clicked()
        && ui.is_enabled()
        && ui.input(|i| {
            i.modifiers.is_none()
                && !i.events.iter().any(
                    |e| matches!(e, egui::Event::Key { pressed: true, modifiers, .. } if !modifiers.is_none()),
                )
        })
}

pub(super) fn show(ctx: &egui::Context, editor: &mut Editor, can_add: bool) -> Decision {
    let mut decision = Decision::default();
    let width = (ctx.screen_rect().width() - 80.0).clamp(60.0, 720.0);
    // Re-size the anchored surface immediately on viewport/zoom changes.
    // Reusing a much wider Area's prior size can center it outside a narrow
    // window for one frame before egui learns the new content dimensions.
    let id = egui::Id::new((
        "browser-screenshot",
        width.to_bits(),
        ctx.screen_rect().height().to_bits(),
    ));
    let layer = egui::LayerId::new(egui::Order::Foreground, id);
    if ctx.memory(|m| {
        m.top_modal_layer()
            .is_some_and(|top| top != layer && Some(top) != editor.modal_layer)
    }) {
        return decision;
    }
    if editor.modal_layer != Some(layer) {
        editor.focus_cancel = true;
    }
    editor.modal_layer = Some(layer);
    ctx.data_mut(|d| {
        d.insert_temp(
            egui::Id::new("screenshot-focus-cancel"),
            std::mem::take(&mut editor.focus_cancel),
        )
    });
    let response = prompt_ui::modal(ctx, id, width, |ui| {
        prompt_ui::heading(
            ui,
            "Page screenshot",
            "Current browser viewport only · never the desktop or other tabs",
        );
        egui::ScrollArea::vertical()
            .id_salt("screenshot-body")
            .max_height((ctx.screen_rect().height() - 210.0).max(80.0))
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(theme::small(
                        ui,
                        "Visible page content may include private information. Nothing is redacted automatically. Capture stays in memory; review before explicitly adding it to this chat draft. Nothing is sent or saved.",
                    ))
                    .wrap(),
                );
                if let Some(error) = &editor.error {
                    ui.add(egui::Label::new(theme::small(ui, error)).wrap());
                }
                match editor.phase {
                    Phase::Disclosure => {
                        ui.add(
                            egui::Label::new(theme::small(
                                ui,
                                "Capture is limited to the current viewport (source ≤16 MP), reduced to ≤1 MP to share the application’s 64 MiB image budget. Crop and annotations affect frozen pixels only; annotations are not redaction.",
                            ))
                            .wrap(),
                        );
                    }
                    Phase::Capturing | Phase::Rendering => {
                        ui.label(theme::small(
                            ui,
                            if matches!(editor.phase, Phase::Capturing) {
                                "Capturing and decoding the current viewport…"
                            } else {
                                "Preparing the edited image for review…"
                            },
                        ));
                    }
                    Phase::Editing => {
                        ui.horizontal_wrapped(|ui| {
                            for (tool, label) in [
                                (Tool::Crop, "Crop"),
                                (Tool::Rectangle, "Rectangle"),
                                (Tool::Arrow, "Arrow"),
                                (Tool::Highlight, "Highlight"),
                                (Tool::Callout, "Callout"),
                            ] {
                                let kind = if editor.tool == tool {
                                    prompt_ui::Button::Primary
                                } else {
                                    prompt_ui::Button::Secondary
                                };
                                if button(ui, label, kind, true) {
                                    editor.tool = tool;
                                }
                            }
                            if button(
                                ui,
                                "Undo",
                                prompt_ui::Button::Secondary,
                                !editor.history.is_empty(),
                            ) && let Some(previous) = editor.history.pop()
                            {
                                editor.edits = Some(previous);
                            }
                            if button(ui, "Reset", prompt_ui::Button::Secondary, true)
                                && let Some(frozen) = &editor.frozen
                            {
                                editor.edits = Some(Edits::full(&frozen.pixels));
                                editor.history.clear();
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(theme::small(ui, "Color"));
                            for color in AnnotationColor::ALL {
                                if color_button(ui, color, editor.color == color) {
                                    editor.color = color;
                                    if editor.tool == Tool::Crop {
                                        editor.tool = Tool::Rectangle;
                                    }
                                }
                            }
                        });
                        if editor.tool == Tool::Callout {
                            let next_badge = editor
                                .edits
                                .as_ref()
                                .map_or(1, Edits::next_callout_badge);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(theme::small(ui, format!("Badge #{next_badge}")));
                                ui.add(
                                    egui::TextEdit::singleline(&mut editor.callout_label)
                                        .id_salt("screenshot-callout-label")
                                        .char_limit(pixels::MAX_CALLOUT_LABEL)
                                        .desired_width(ui.available_width().max(80.0))
                                        .hint_text("Optional label (max 32 chars) · click or drag on image"),
                                );
                            });
                        }
                        ui.add(
                            egui::Label::new(theme::small(
                                ui,
                                "Drag on the frozen image (or click to place a numbered Callout). Highlight is a translucent marker, never redaction. Up to 32 annotations; Undo retains the last 32 edits.",
                            ))
                            .wrap(),
                        );
                        canvas(ui, editor);
                    }
                    Phase::Review => {
                        ui.add(
                            egui::Label::new(theme::small(
                                ui,
                                "Review the exact image below. Check for private information; adding it does not send the message.",
                            ))
                            .wrap(),
                        );
                        if let Some(texture) = &editor.review_texture {
                            preview(ui, texture);
                        }
                        if !can_add {
                            ui.add(
                                egui::Label::new(theme::small(
                                    ui,
                                    "This draft changed or has no attachment slots. Cancel and capture again for the current draft.",
                                ))
                                .wrap(),
                            );
                        }
                    }
                }
            });
        ui.add_space(10.0);
        // Primary actions stay in the normal wrapping layout, not a nested
        // right-to-left footer (which can overflow at large accessibility zoom).
        ui.vertical(|ui| match editor.phase {
            Phase::Disclosure => {
                decision.capture = button(
                    ui,
                    "Capture viewport",
                    prompt_ui::Button::Primary,
                    editor.error.is_none(),
                )
            }
            Phase::Editing => {
                decision.review = button(ui, "Review image", prompt_ui::Button::Primary, true)
            }
            Phase::Review => {
                if button(ui, "Back to editing", prompt_ui::Button::Secondary, true) {
                    editor.review = None;
                    editor.review_texture = None;
                    editor.phase = Phase::Editing;
                }
                decision.add = button(
                    ui,
                    "Add image to draft",
                    prompt_ui::Button::Primary,
                    can_add && matches!(editor.phase, Phase::Review),
                );
            }
            _ => {}
        });
        prompt_ui::footer(ui, |ui| {
            decision.cancel = button(ui, "Cancel", prompt_ui::Button::Secondary, true);
        });
        // Escape belongs to this utility. Other underlying send/approval/stop
        // chords are drained after controls; none are screenshot consent.
        if prompt_ui::keyboard_available(ui) {
            decision.cancel |=
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            ui.input_mut(|i| {
                i.events.retain(|event| {
                    !matches!(
                        event,
                        egui::Event::Key { .. }
                            | egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Copy
                            | egui::Event::Cut
                    )
                })
            });
        }
    });
    decision.cancel |= response.backdrop_response.clicked();
    decision
}

fn preview(ui: &mut egui::Ui, texture: &egui::TextureHandle) {
    let size = texture.size_vec2();
    let scale = (ui.available_width() / size.x).min(360.0 / size.y).min(1.0);
    ui.image((texture.id(), size * scale));
}

fn paint_callout_overlay(
    painter: &egui::Painter,
    center: egui::Pos2,
    target: Option<egui::Pos2>,
    color: AnnotationColor,
    badge: u8,
    label: &str,
) {
    let fill = color.color32();
    if let Some(t) = target
        && (t - center).length() >= 8.0
    {
        painter.line_segment([center, t], egui::Stroke::new(2.0, fill));
        painter.circle_filled(t, 2.5, fill);
    }
    painter.circle_filled(center, 9.0, fill);
    painter.circle_stroke(
        center,
        9.0,
        egui::Stroke::new(1.2, egui::Color32::from_white_alpha(230)),
    );
    let fg = color.badge_fg();
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        badge.clamp(1, 9).to_string(),
        FontId::proportional(11.0),
        egui::Color32::from_rgb(fg[0], fg[1], fg[2]),
    );
    if !label.is_empty() {
        let galley = painter.layout_no_wrap(
            label.to_owned(),
            FontId::monospace(10.5),
            egui::Color32::from_rgb(250, 250, 248),
        );
        let pill = egui::Rect::from_min_size(
            egui::pos2(center.x + 12.0, center.y - galley.size().y / 2.0 - 3.0),
            galley.size() + egui::vec2(10.0, 6.0),
        );
        painter.rect_filled(
            pill,
            4,
            egui::Color32::from_rgba_unmultiplied(24, 24, 28, 228),
        );
        painter.rect_stroke(
            pill,
            4,
            egui::Stroke::new(1.0, fill),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            pill.min + egui::vec2(5.0, 3.0),
            galley,
            egui::Color32::from_rgb(250, 250, 248),
        );
    }
}

fn canvas(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(texture) = &editor.texture else {
        return;
    };
    let size = texture.size_vec2();
    let scale = (ui.available_width() / size.x).min(360.0 / size.y).min(1.0);
    let response =
        ui.add(egui::Image::new((texture.id(), size * scale)).sense(egui::Sense::click_and_drag()));
    let rect = response.rect;
    #[cfg(test)]
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::new("screenshot-canvas"), rect));
    let pixel = |p: egui::Pos2| {
        [
            (((p.x - rect.left()) / scale).floor().max(0.0) as u32).min(size.x as u32 - 1),
            (((p.y - rect.top()) / scale).floor().max(0.0) as u32).min(size.y as u32 - 1),
        ]
    };
    if editor.tool == Tool::Callout
        && response.clicked()
        && ui.input(|i| i.modifiers.is_none())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let pt = pixel(pos);
        editor.edit(Tool::Callout, pt, pt);
    }
    if response.drag_started()
        && ui.input(|i| i.modifiers.is_none())
        && let Some(pos) = response.interact_pointer_pos()
    {
        editor.drag = Some(pixel(pos));
    }
    if response.drag_stopped()
        && let Some(from) = editor.drag.take()
        && let Some(pos) = response.interact_pointer_pos()
    {
        editor.edit(editor.tool, from, pixel(pos));
    }
    let point = |p: [u32; 2]| rect.min + egui::vec2(p[0] as f32, p[1] as f32) * scale;
    if let Some(edits) = &editor.edits {
        let r = edits.crop;
        ui.painter().rect_stroke(
            egui::Rect::from_min_size(
                point([r.x, r.y]),
                egui::vec2(r.w as f32, r.h as f32) * scale,
            ),
            0,
            egui::Stroke::new(2.0, theme::palette(ui.ctx()).accent),
            egui::StrokeKind::Inside,
        );
        for mark in &edits.marks {
            let (a, b) = (point(mark.from), point(mark.to));
            let c = mark.color.color32();
            let stroke = egui::Stroke::new(2.0, c);
            match mark.tool {
                Tool::Rectangle => {
                    ui.painter().rect_stroke(
                        egui::Rect::from_two_pos(a, b),
                        0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
                Tool::Arrow => {
                    ui.painter().arrow(a, b - a, stroke);
                }
                Tool::Highlight => {
                    let box_rect = egui::Rect::from_two_pos(a, b);
                    let [r, g, bl, _] = mark.color.rgba();
                    ui.painter().rect_filled(
                        box_rect,
                        0,
                        egui::Color32::from_rgba_unmultiplied(r, g, bl, 72),
                    );
                    ui.painter().rect_stroke(
                        box_rect,
                        0,
                        egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(r, g, bl, 196),
                        ),
                        egui::StrokeKind::Inside,
                    );
                }
                Tool::Callout => {
                    let target = (mark.from != mark.to).then_some(b);
                    paint_callout_overlay(
                        ui.painter(),
                        a,
                        target,
                        mark.color,
                        mark.badge,
                        &mark.label,
                    );
                }
                Tool::Crop => {}
            }
        }
    }
    if let Some(from) = editor.drag
        && let Some(pos) = response.interact_pointer_pos()
    {
        let a = point(from);
        let c = editor.color.color32();
        let stroke = egui::Stroke::new(2.0, c);
        match editor.tool {
            Tool::Arrow => {
                ui.painter().arrow(a, pos - a, stroke);
            }
            Tool::Highlight => {
                let box_rect = egui::Rect::from_two_pos(a, pos);
                let [r, g, bl, _] = editor.color.rgba();
                ui.painter().rect_filled(
                    box_rect,
                    0,
                    egui::Color32::from_rgba_unmultiplied(r, g, bl, 72),
                );
                ui.painter()
                    .rect_stroke(box_rect, 0, stroke, egui::StrokeKind::Inside);
            }
            Tool::Callout => {
                let next = editor.edits.as_ref().map_or(1, Edits::next_callout_badge);
                paint_callout_overlay(
                    ui.painter(),
                    a,
                    Some(pos),
                    editor.color,
                    next,
                    &pixels::sanitize_callout_label(&editor.callout_label),
                );
            }
            Tool::Crop | Tool::Rectangle => {
                ui.painter().rect_stroke(
                    egui::Rect::from_two_pos(a, pos),
                    0,
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}
