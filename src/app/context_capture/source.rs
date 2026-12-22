//! Same-label source selection only; immutable snapshots retain no full file copy.
use super::*;
use std::{ops::Range, path::Path, sync::Arc};

#[derive(Clone)]
struct SourceMenu {
    owner: egui::Id,
    response: egui::Id,
    selected: Option<Arc<Snippet>>,
    excerpt: Option<Arc<Snippet>>,
    kind: Kind,
    seen: u64,
    position: egui::Pos2,
    context_menu: bool,
}
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Source,
    Diff,
    Rendered,
    Console,
}
impl Kind {
    fn action(self) -> &'static str {
        match self {
            Self::Source => "Add selected source to chat",
            Self::Diff => "Add selected diff to chat",
            Self::Rendered => "Quote selected text to chat",
            Self::Console => "Add selected console text to chat",
        }
    }
    fn hint(self) -> &'static str {
        match self {
            Self::Source => {
                "Selection is one source widget only. Adds up to 24 KiB to the draft; never sends."
            }
            Self::Diff => {
                "Select content within one diff hunk. Gutters are excluded. Adds up to 24 KiB to the draft; never sends."
            }
            Self::Rendered => {
                "One rendered paragraph, code block or table cell only—not exact Markdown source. Adds up to 24 KiB to the draft; never sends."
            }
            Self::Console => {
                "Select text within one console message. No whole-message fallback; adds only to your draft, never sends."
            }
        }
    }
}

fn key() -> egui::Id {
    egui::Id::new("source-context-menu")
}

const DEMO_TEXT: &str = "// Read-only source selection fixture\nlet chosen = \"literal Unicode: 世界\";\n// Adding context does not send or run code.\n";
pub(in crate::app) fn demo(ctx: &egui::Context) -> &'static str {
    ctx.data_mut(|data| data.insert_temp(key().with("demo"), true));
    DEMO_TEXT
}
pub(in crate::app) fn clear(ctx: &egui::Context) {
    if let Some(menu) = ctx.data_mut(|data| {
        let menu = data.get_temp::<SourceMenu>(key());
        data.remove::<SourceMenu>(key());
        menu
    }) {
        egui::Popup::close_id(ctx, menu.owner);
    }
}

pub(super) fn inputs(ctx: &egui::Context) {
    let Some(menu) = ctx.data(|data| data.get_temp::<SourceMenu>(key())) else {
        return;
    };
    if !egui::Popup::is_id_open(ctx, menu.owner)
        || ctx.memory(|memory| memory.top_modal_layer().is_some())
    {
        clear(ctx);
        return;
    }
    if ctx.read_response(menu.response).is_none() {
        clear(ctx);
        return;
    }
    let escape = ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter);
        input.consume_key(egui::Modifiers::COMMAND, egui::Key::Backspace);
        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
    });
    if escape {
        clear(ctx);
        ctx.memory_mut(|memory| memory.request_focus(menu.response));
    }
}

pub(super) fn finish(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    if ctx.data(|data| {
        data.get_temp::<SourceMenu>(key())
            .is_some_and(|menu| menu.seen != pass)
    }) {
        clear(ctx);
    }
}

/// Character offsets are from the original label text (never byte indices or rendered line numbers).
fn selected(source: &str, range: Range<usize>, path: &Path, first_line: usize) -> Option<Snippet> {
    if range.start >= range.end {
        return None;
    }
    let mut start = None;
    let mut end = None;
    let mut line = first_line;
    let mut start_line = first_line;
    let mut end_line = first_line;
    let mut count = 0;
    for (index, (byte, character)) in source.char_indices().enumerate() {
        if index == range.start {
            start = Some(byte);
            start_line = line;
        }
        if index == range.end {
            end = Some(byte);
            break;
        }
        if index >= range.start {
            end_line = line;
        }
        if character == '\n' || character == '\r' && source.as_bytes().get(byte + 1) != Some(&b'\n')
        {
            line += 1;
        }
        count = index + 1;
    }
    if range.end == count {
        end.get_or_insert(source.len());
    }
    let text = source.get(start?..end?)?;
    let text = bounded(text);
    let label = format!(
        "{}:{}–{} · selected source",
        path.display(),
        start_line,
        end_line
    );
    Some(Snippet {
        label,
        text,
        ask: None,
    })
}
pub(super) fn bounded(source: &str) -> String {
    // Retain one extra scalar as truncation evidence; queue() adds the shared marker once.
    let mut end = source.len().min(MAX_BYTES + 4);
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    source[..end].to_owned()
}
fn enqueue(ctx: &egui::Context, snippet: &Snippet) {
    // Shared queue sanitizes labels and performs the final bound/marker once.
    queue(ctx, &snippet.label, &snippet.text);
}

pub(in crate::app) fn offer(
    response: &egui::Response,
    path: &Path,
    source: &str,
    first_line: usize,
) {
    let ctx = &response.ctx;
    let demo = source == DEMO_TEXT
        && ctx
            .data_mut(|data| data.remove_temp::<bool>(key().with("demo")))
            .unwrap_or(false);
    menu(response, Kind::Source, demo, |range| {
        let range = if demo {
            let start = DEMO_TEXT.find('\n').unwrap() + 1;
            let end = start + DEMO_TEXT[start..].find('\n').unwrap();
            Some(DEMO_TEXT[..start].chars().count()..DEMO_TEXT[..end].chars().count())
        } else {
            range
        };
        let selected = range
            .and_then(|range| selected(source, range, path, first_line))
            .map(Arc::new);
        let excerpt = Arc::new(Snippet {
            label: format!("{}:{} · file excerpt", path.display(), first_line),
            text: bounded(source),
            ask: None,
        });
        (selected, Some(excerpt))
    });
}

pub(in crate::app) fn console_menu(
    response: &egui::Response,
    snapshot: impl FnOnce(Option<Range<usize>>) -> Option<(String, String)>,
) {
    menu(response, Kind::Console, false, |range| {
        let selected = snapshot(range).map(|(label, text)| {
            Arc::new(Snippet {
                label,
                text,
                ask: None,
            })
        });
        (selected, None)
    });
}

pub(super) fn menu(
    response: &egui::Response,
    kind: Kind,
    demo: bool,
    snapshot: impl FnOnce(Option<Range<usize>>) -> (Option<Arc<Snippet>>, Option<Arc<Snippet>>),
) {
    let ctx = &response.ctx;
    let owner = response.id.with("source-selection-menu");
    inputs(ctx);
    // Rendered replies: finishing a non-empty selection inside one paragraph opens the
    // quote popover directly (no right-click needed). Cross-label selections have no range.
    let auto = matches!(kind, Kind::Rendered)
        && !demo
        && !egui::Popup::is_id_open(ctx, owner)
        && ctx.input(|i| i.pointer.primary_released())
        && egui::text_selection::LabelSelectionState::load(ctx)
            .range_for_response(response)
            .is_some();
    // Freeze before creating the popup; its click may deselect the label next pass.
    if response.secondary_clicked() || demo || auto {
        // Opening-frame ownership precedes later inline approvals, including
        // secondary-click plus an approval/send/Stop chord in the same pass.
        ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter);
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::Backspace);
            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        });
        let context_menu = response.secondary_clicked();
        let range = egui::text_selection::LabelSelectionState::load(ctx)
            .range_for_response(response)
            .map(|range| range.as_sorted_char_range());
        let (selected, excerpt) = snapshot(range);
        let seen = ctx.cumulative_pass_nr();
        let position = if auto && !context_menu {
            // Float cleanly above the selected line so the popup never covers the text.
            let min_y = ctx.screen_rect().top() + 8.0;
            ctx.input(|i| i.pointer.interact_pos())
                .map(|p| egui::pos2(p.x - 12.0, (p.y - 60.0).max(min_y)))
                .unwrap_or_else(|| {
                    egui::pos2(
                        response.rect.left(),
                        (response.rect.top() - 52.0).max(min_y),
                    )
                })
        } else {
            response
                .interact_pointer_pos()
                .unwrap_or(response.rect.left_top() + egui::vec2(30.0, 80.0))
        };
        ctx.data_mut(|data| {
            data.insert_temp(
                key(),
                SourceMenu {
                    owner,
                    response: response.id,
                    selected,
                    excerpt,
                    kind,
                    seen,
                    position,
                    context_menu,
                },
            )
        });
    }
    if demo || auto {
        egui::Popup::open_id(ctx, owner);
    }
    if let Some(mut menu) = ctx
        .data(|data| data.get_temp::<SourceMenu>(key()))
        .filter(|menu| menu.owner == owner)
    {
        menu.seen = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| data.insert_temp(key(), menu));
    }
    if matches!(kind, Kind::Rendered) {
        rendered_popover(ctx, response, owner, demo);
        return;
    }
    let popup = egui::Popup::context_menu(response)
        .id(owner)
        .frame(prompt_ui::popup(ctx));
    let popup = if demo { popup.open_memory(None) } else { popup };
    let popup = if let Some(menu) = ctx
        .data(|data| data.get_temp::<SourceMenu>(key()))
        .filter(|menu| menu.owner == owner)
    {
        popup.at_position(menu.position)
    } else {
        popup
    };
    let shown = popup.show(|ui| {
        theme::menu_controls(ui);
        ui.set_width(240.0_f32.min((ctx.screen_rect().width() - 40.0).max(120.0)));
        let Some(menu) = ctx
            .data(|data| data.get_temp::<SourceMenu>(key()))
            .filter(|menu| menu.owner == owner)
        else {
            return;
        };
        if ui
            .add_enabled(
                menu.selected.is_some(),
                egui::Button::new("Copy").shortcut_text("⌘C").wrap(),
            )
            .clicked()
            && let Some(selected) = &menu.selected
        {
            ui.ctx().copy_text(selected.text.clone());
            ui.close();
        }
        let selection = ui.add_enabled(
            menu.selected.is_some(),
            egui::Button::new(menu.kind.action()).wrap(),
        );
        if response.secondary_clicked() && menu.selected.is_some() {
            ui.memory_mut(|memory| {
                memory.request_focus_with_filter(
                    selection.id,
                    egui::EventFilter {
                        escape: true,
                        ..Default::default()
                    },
                )
            });
        }
        if selection.clicked()
            && let Some(selected) = &menu.selected
        {
            enqueue(ctx, selected);
            ui.close();
        }
        if let Some(excerpt) = &menu.excerpt {
            if ui
                .add_enabled(
                    !excerpt.text.is_empty(),
                    egui::Button::new("Copy all").wrap(),
                )
                .clicked()
            {
                ui.ctx().copy_text(excerpt.text.clone());
                ui.close();
            }
            if ui
                .add_enabled(
                    !excerpt.text.is_empty(),
                    egui::Button::new("Add file excerpt to chat").wrap(),
                )
                .clicked()
            {
                enqueue(ctx, excerpt);
                ui.close();
            }
        }
        ui.add(egui::Label::new(theme::small(ui, menu.kind.hint())).wrap());
        #[cfg(test)]
        ctx.data_mut(|data| {
            data.insert_temp(egui::Id::new("source-context-selection"), selection.rect)
        });
    });
    // A new inline structured question may request focus later in this pass.
    // Let this popup consume its navigation/activation first, then remove only
    // keyboard/text events so no second surface can reuse them, even on close.
    if shown.is_some() {
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Ime(_)
                )
            })
        });
    }
    if !egui::Popup::is_id_open(ctx, owner)
        && ctx.data(|data| {
            data.get_temp::<SourceMenu>(key())
                .is_some_and(|menu| menu.owner == owner)
        })
    {
        clear(ctx);
    }
}

/// Rendered-reply quote popover: a quote icon (just quote) plus an optional question.
/// Enter with a question quotes and sends; ⌥Enter (or Enter on an empty field) only fills the draft.
fn rendered_popover(ctx: &egui::Context, response: &egui::Response, owner: egui::Id, demo: bool) {
    let field_id = owner.with("ask-field");
    let question_id = owner.with("ask-text");
    let secondary = response.secondary_clicked();
    let mut popup = egui::Popup::from_response(response)
        .id(owner)
        .kind(egui::PopupKind::Popup)
        .frame(prompt_ui::popup(ctx).inner_margin(4))
        // The opening (secondary) click must not immediately close the popover.
        .close_behavior(
            if secondary
                || ctx.input(|i| i.pointer.secondary_down() || i.pointer.secondary_released())
            {
                egui::PopupCloseBehavior::IgnoreClicks
            } else {
                egui::PopupCloseBehavior::CloseOnClickOutside
            },
        )
        .open_memory(if secondary || demo {
            Some(egui::SetOpenCommand::Bool(true))
        } else {
            None
        });
    if let Some(menu) = ctx
        .data(|data| data.get_temp::<SourceMenu>(key()))
        .filter(|menu| menu.owner == owner)
    {
        popup = popup.at_position(menu.position);
    }
    let shown = popup.show(|ui| {
        let colors = theme::palette(ui.ctx());
        let Some(menu) = ctx
            .data(|data| data.get_temp::<SourceMenu>(key()))
            .filter(|menu| menu.owner == owner)
        else {
            return;
        };
        let enabled = menu.selected.is_some();
        let width = if menu.context_menu {
            256.0_f32.min((ctx.screen_rect().width() - 40.0).max(160.0))
        } else {
            300.0_f32.min((ctx.screen_rect().width() - 40.0).max(160.0))
        };
        ui.set_width(width);

        // Full-width borderless Quiet Mac menu row with leading icon and right-aligned shortcut.
        let menu_row = |ui: &mut egui::Ui,
                        id_salt: &str,
                        icon: Icon,
                        label: &str,
                        shortcut: Option<&str>,
                        row_enabled: bool|
         -> egui::Response {
            let (rect, resp) = ui
                .push_id(id_salt, |ui| {
                    ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 28.0),
                        if row_enabled {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    )
                })
                .inner;
            let hot = row_enabled && (resp.hovered() || resp.has_focus());
            if hot {
                ui.painter().rect_filled(rect, 6, colors.hover);
            }
            let icon_color = if !row_enabled {
                colors.dim.gamma_multiply(0.5)
            } else if hot {
                colors.text
            } else {
                colors.muted
            };
            let text_color = if !row_enabled {
                colors.dim.gamma_multiply(0.55)
            } else {
                colors.text
            };
            icons::draw(
                ui,
                egui::Rect::from_center_size(
                    egui::pos2(rect.left() + 14.0, rect.center().y),
                    egui::vec2(13.0, 13.0),
                ),
                icon,
                icon_color,
            );
            let label_galley = ui.painter().layout_no_wrap(
                label.to_owned(),
                FontId::proportional(12.5),
                text_color,
            );
            ui.painter().galley(
                egui::pos2(rect.left() + 28.0, rect.center().y - label_galley.size().y * 0.5),
                label_galley,
                text_color,
            );
            if let Some(sc) = shortcut {
                let sc_color = if row_enabled {
                    colors.muted
                } else {
                    colors.dim.gamma_multiply(0.5)
                };
                let sc_galley = ui.painter().layout_no_wrap(
                    sc.to_owned(),
                    FontId::proportional(11.0),
                    sc_color,
                );
                ui.painter().galley(
                    egui::pos2(
                        rect.right() - 9.0 - sc_galley.size().x,
                        rect.center().y - sc_galley.size().y * 0.5,
                    ),
                    sc_galley,
                    sc_color,
                );
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, row_enabled, label)
            });
            if row_enabled {
                resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                resp
            }
        };

        if menu.context_menu {
            ui.spacing_mut().item_spacing.y = 2.0;
            if menu_row(ui, "ctx-copy", Icon::Copy, "Copy", Some("⌘C"), enabled).clicked()
                && let Some(selected) = &menu.selected
            {
                ui.ctx().copy_text(selected.text.clone());
                egui::Popup::close_id(ctx, owner);
                return;
            }
            if let Some(excerpt) = &menu.excerpt
                && menu_row(
                    ui,
                    "ctx-copy-block",
                    Icon::Copy,
                    "Copy block",
                    None,
                    !excerpt.text.is_empty(),
                )
                .clicked()
            {
                ui.ctx().copy_text(excerpt.text.clone());
                egui::Popup::close_id(ctx, owner);
                return;
            }
            let quote_item = menu_row(
                ui,
                "ctx-quote",
                Icon::Quote,
                "Quote in chat",
                Some("⇧⌘Q"),
                enabled,
            );
            if secondary && enabled {
                ui.memory_mut(|memory| {
                    memory.request_focus_with_filter(
                        quote_item.id,
                        egui::EventFilter {
                            escape: true,
                            ..Default::default()
                        },
                    )
                });
            }
            #[cfg(test)]
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::new("source-context-selection"), quote_item.rect)
            });
            if quote_item.clicked()
                && let Some(selected) = &menu.selected
            {
                enqueue(ctx, selected);
                egui::Popup::close_id(ctx, owner);
                return;
            }
            ui.add_space(3.0);
            let sep_y = ui.cursor().top();
            ui.painter().line_segment(
                [
                    egui::pos2(ui.cursor().left(), sep_y),
                    egui::pos2(ui.cursor().left() + ui.available_width(), sep_y),
                ],
                Stroke::new(1.0, colors.border),
            );
            ui.add_space(6.0);
        }
        let mut question = ui
            .ctx()
            .data(|d| d.get_temp::<String>(question_id))
            .unwrap_or_default();
        let mut submit: Option<(bool, bool)> = None; // (with question, send)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // In inline selection-bar mode (no context menu rows above), show the compact Quote icon button.
            if !menu.context_menu {
                let (rect, quote) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::click());
                let hot = enabled && (quote.hovered() || quote.has_focus());
                if hot {
                    ui.painter().rect_filled(rect, 6, colors.hover);
                }
                icons::draw(
                    ui,
                    egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 14.0)),
                    Icon::Quote,
                    if !enabled {
                        colors.dim
                    } else if hot {
                        colors.text
                    } else {
                        colors.muted
                    },
                );
                quote.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Just quote")
                });
                let quote = if enabled {
                    quote
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_ui(|ui| {
                            ui.set_max_width(240.0);
                            ui.label(
                                RichText::new("Just quote  ⇧⌘Q")
                                    .size(12.5)
                                    .color(colors.text),
                            );
                            ui.label(theme::small(ui, Kind::Rendered.hint()));
                        })
                } else {
                    quote
                };
                #[cfg(test)]
                ctx.data_mut(|data| {
                    data.insert_temp(egui::Id::new("source-context-selection"), rect)
                });
                if enabled && quote.clicked() {
                    submit = Some((false, false));
                }
            }
            let send_w = 26.0;
            let field_w = (ui.available_width() - send_w - 6.0).max(60.0);
            let field_focused = ui.memory(|m| m.has_focus(field_id));
            let field = egui::Frame::new()
                .fill(colors.bg)
                .stroke(Stroke::new(
                    1.0,
                    if field_focused {
                        colors.accent
                    } else {
                        colors.border
                    },
                ))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.set_width((field_w - 16.0).max(40.0));
                    ui.add_enabled(
                        enabled,
                        egui::TextEdit::singleline(&mut question)
                            .id(field_id)
                            .frame(false)
                            .hint_text("Ask about this…")
                            .desired_width(f32::INFINITY)
                            .font(FontId::proportional(12.0)),
                    )
                })
                .inner;
            // Enter belongs to this popover while it is open, even if the field is not focused.
            if enabled
                && submit.is_none()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && (field.lost_focus() || !field.has_focus())
            {
                let alt = ui.input(|i| {
                    i.modifiers.alt
                        || i.events.iter().any(|e| {
                            matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if modifiers.alt)
                        })
                });
                let has = !question.trim().is_empty();
                submit = Some((has, has && !alt));
            }
            let has = !question.trim().is_empty();
            let (rect, send) = ui.allocate_exact_size(egui::vec2(send_w, 26.0), Sense::click());
            ui.painter().rect_filled(
                rect,
                7,
                if has {
                    colors.accent
                } else {
                    colors.surface
                },
            );
            icons::draw(
                ui,
                egui::Rect::from_center_size(rect.center(), egui::vec2(13.0, 13.0)),
                Icon::ArrowUp,
                if has { colors.bg } else { colors.dim },
            );
            let send = if has {
                send.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                send
            };
            if has
                && send
                    .on_hover_text(
                        "Quote and send (↵). ⌥↵ adds both to your draft without sending.",
                    )
                    .clicked()
            {
                submit = Some((true, true));
            }
            // Focus the field when the selection popover opens so the user can type right away.
            if enabled
                && !menu.context_menu
                && !ui.ctx().memory(|m| m.had_focus_last_frame(field_id))
                && submit.is_none()
                && ui
                    .ctx()
                    .data(|d| d.get_temp::<bool>(owner.with("focused")))
                    .is_none()
            {
                ui.ctx().memory_mut(|m| m.request_focus(field_id));
                ui.ctx()
                    .data_mut(|d| d.insert_temp(owner.with("focused"), true));
            }
        });
        ui.ctx()
            .data_mut(|d| d.insert_temp(question_id, question.clone()));
        if let (Some((with_question, send)), Some(selected)) = (submit, &menu.selected) {
            let ask = with_question.then(|| super::Ask {
                question: question.trim().to_owned(),
                send,
            });
            super::queue_ask(ctx, &selected.label, &selected.text, ask);
            ui.ctx().data_mut(|d| {
                d.remove::<String>(question_id);
                d.remove::<bool>(owner.with("focused"));
            });
            egui::Popup::close_id(ctx, owner);
        }
    });
    let quote_shortcut = shown.is_some()
        && ctx.input_mut(|i| {
            i.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::Q,
            )
        });
    if quote_shortcut
        && let Some(selected) = ctx
            .data(|data| data.get_temp::<SourceMenu>(key()))
            .filter(|menu| menu.owner == owner)
            .and_then(|menu| menu.selected)
    {
        enqueue(ctx, &selected);
        egui::Popup::close_id(ctx, owner);
    }
    if shown.is_some() {
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Ime(_)
                )
            })
        });
    }
    if !egui::Popup::is_id_open(ctx, owner) {
        ctx.data_mut(|d| {
            d.remove::<String>(question_id);
            d.remove::<bool>(owner.with("focused"));
        });
        if ctx.data(|data| {
            data.get_temp::<SourceMenu>(key())
                .is_some_and(|menu| menu.owner == owner)
        }) {
            clear(ctx);
        }
    }
}

#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ui_tests;
