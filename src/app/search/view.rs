//! Search palette rendering. Icons, titles and headings share the search field's left edge.
use super::*;

pub(super) const ROW: f32 = 34.0;
const HEADER: f32 = 30.0;
/// How far the selection extends past the text on each side.
const BLEED: f32 = 10.0;
const TEXT_LEFT: f32 = 27.0;

impl Kind {
    fn heading(self) -> &'static str {
        match self {
            Kind::Chat => "Chats",
            Kind::Message => "Messages",
            Kind::Setting => "Settings",
            Kind::File => "Files",
            Kind::Command => "Commands",
            Kind::Slash => "Slash commands and skills",
            Kind::Model => "Models",
            Kind::Provider => "Providers",
            Kind::Job => "Scheduled tasks",
            Kind::Factory => "Software Factory",
        }
    }
    fn icon(self) -> Icon {
        match self {
            Kind::Chat => Icon::Message,
            Kind::Message => Icon::Quote,
            Kind::Setting => Icon::Sliders,
            Kind::File => Icon::File,
            Kind::Command => Icon::Command,
            Kind::Slash => Icon::Slash,
            Kind::Model | Kind::Provider => Icon::Spark,
            Kind::Job => Icon::Clock,
            Kind::Factory => Icon::Board,
        }
    }
}

/// `text` with every query word tinted.
fn highlighted(
    job: &mut egui::text::LayoutJob,
    text: &str,
    query: &str,
    size: f32,
    color: Color32,
    mark: Color32,
) {
    let mut ranges: Vec<_> = query
        .split_whitespace()
        .flat_map(|word| crate::markdown::find_case_insensitive_ranges(text, word))
        .collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut append = |text: &str, color| {
        if !text.is_empty() {
            job.append(
                text,
                0.0,
                egui::TextFormat {
                    font_id: FontId::proportional(size),
                    color,
                    ..Default::default()
                },
            );
        }
    };
    let mut at = 0;
    for range in ranges {
        let start = range.start.max(at);
        if range.end <= start {
            continue;
        }
        append(&text[at..start], color);
        append(&text[start..range.end], mark);
        at = range.end;
    }
    append(&text[at..], color);
}

/// One line for every result type: icon, title, then where it lives.
pub(super) fn result_row(
    ui: &mut egui::Ui,
    hit: &Hit,
    query: &str,
    selected: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            7,
            if selected {
                colors.accent_bg
            } else {
                colors.hover
            },
        );
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let content = rect.shrink2(egui::vec2(BLEED, 0.0));
    let center = content.center().y;
    let quiet = if selected { colors.muted } else { colors.dim };
    let icon = egui::pos2(content.left() + 8.0, center);
    match &hit.action {
        Some(catalog::Action::Model { provider, .. } | catalog::Action::Provider(provider)) => {
            icons::draw_provider(
                ui,
                egui::Rect::from_center_size(icon, Vec2::splat(15.0)),
                provider,
            );
        }
        _ => icons::draw_fitted(ui, icon, 14.0, hit.kind.icon(), colors.muted),
    }

    let (title, context) = match hit.kind {
        // The passage is what was searched for; its chat says where it is.
        Kind::Message => (hit.detail.as_str(), hit.candidate.title.clone()),
        Kind::Chat => (
            hit.candidate.title.as_str(),
            sessions::project_name(&hit.candidate.project),
        ),
        Kind::File => match hit.candidate.title.rsplit_once('/') {
            Some((folder, name)) => (name, folder.to_owned()),
            None => (hit.candidate.title.as_str(), String::new()),
        },
        _ => (hit.candidate.title.as_str(), hit.detail.clone()),
    };
    let mut meta = egui::text::LayoutJob::default();
    let small = |color| egui::TextFormat {
        font_id: FontId::proportional(11.5),
        color,
        ..Default::default()
    };
    if let Some(event) = hit.attention {
        meta.append(event.short_label(), 0.0, small(event.color(colors)));
        if !context.is_empty() {
            meta.append(" · ", 0.0, small(quiet));
        }
    }
    meta.append(&context, 0.0, small(quiet));
    let width = content.width() - TEXT_LEFT;
    meta.wrap.max_width = (width * 0.38).clamp(1.0, 230.0);
    meta.wrap.max_rows = 1;
    meta.wrap.break_anywhere = true;
    let meta = painter.layout_job(meta);

    let mut job = egui::text::LayoutJob::default();
    let marks = if hit.kind == Kind::File {
        files::query(query).map_or("", |(path, _)| path.rsplit('/').next().unwrap_or(path))
    } else {
        query
    };
    highlighted(&mut job, title, marks, 13.0, colors.text, colors.accent);
    job.wrap.max_width = (width - meta.size().x - 16.0).max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let title = painter.layout_job(job);
    painter.galley(
        egui::pos2(content.left() + TEXT_LEFT, center - title.size().y / 2.0),
        title,
        colors.text,
    );
    painter.galley(
        egui::pos2(
            content.right() - meta.size().x,
            center - meta.size().y / 2.0,
        ),
        meta,
        quiet,
    );
    let mut tooltip = format!("{}\n{}", hit.candidate.title, hit.detail);
    if let Some(event) = hit.attention {
        tooltip.push_str(&format!(
            "\n{} when search opened · unread",
            event.short_label()
        ));
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

/// Returns true when "Show all" was clicked.
fn group_heading(ui: &egui::Ui, rect: egui::Rect, id: egui::Id, group: &Group) -> bool {
    let colors = theme::palette(ui.ctx());
    let content = rect.shrink2(egui::vec2(BLEED, 0.0));
    // Optically nearer to the rows it names than to the group above.
    let y = content.center().y + 3.0;
    ui.painter().text(
        egui::pos2(content.left(), y),
        egui::Align2::LEFT_CENTER,
        group.kind.heading(),
        FontId::proportional(11.5),
        colors.muted,
    );
    if group.total <= group.shown {
        return false;
    }
    let galley = ui.painter().layout_no_wrap(
        format!("Show all {}", group.total),
        FontId::proportional(11.5),
        colors.muted,
    );
    let pos = egui::pos2(content.right() - galley.size().x, y - galley.size().y / 2.0);
    let target = egui::Rect::from_min_size(pos, galley.size()).expand2(egui::vec2(6.0, 4.0));
    let response = ui
        .interact(target, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = if response.hovered() {
        colors.text
    } else {
        colors.muted
    };
    ui.painter()
        .galley_with_override_text_color(pos, galley, color);
    response.clicked()
}

fn filter(ui: &mut egui::Ui, scope: Scope, selected: bool) -> bool {
    let colors = theme::palette(ui.ctx());
    let galley = ui.painter().layout_no_wrap(
        scope.label().into(),
        FontId::proportional(12.0),
        colors.text,
    );
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + egui::vec2(20.0, 10.0), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            6,
            if selected {
                colors.accent_bg
            } else {
                colors.hover
            },
        );
    }
    ui.painter().galley_with_override_text_color(
        rect.center() - galley.size() / 2.0,
        galley,
        if selected || response.hovered() {
            colors.text
        } else {
            colors.muted
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, scope.label())
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn escape_key(ui: &mut egui::Ui) -> bool {
    let colors = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::new(32.0, 20.0), Sense::click());
    ui.painter().rect(
        rect,
        5,
        if response.hovered() {
            colors.hover
        } else {
            Color32::TRANSPARENT
        },
        Stroke::new(1.0, colors.border),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "esc",
        FontId::proportional(11.0),
        colors.muted,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Close (Esc)")
        .clicked()
}

fn divider(ui: &egui::Ui) {
    let edge = ui.max_rect().x_range().expand(prompt_ui::PALETTE_MARGIN);
    ui.painter().hline(
        edge,
        ui.cursor().top(),
        Stroke::new(1.0, theme::palette(ui.ctx()).border),
    );
}

impl Pui {
    fn search_empty_text(&self) -> &'static str {
        if self.search_working() {
            "Searching…"
        } else if self.search.trim().is_empty() {
            match self.spotlight.scope {
                Scope::Messages => "Type to search the text of your conversations.",
                Scope::Tasks => "No scheduled or Software Factory tasks yet.",
                Scope::Files => "No files in this workspace.",
                _ => "Type to search.",
            }
        } else if self.spotlight.scope == Scope::All {
            "No results. Try another name or phrase."
        } else {
            "No results here. Press Tab to try another filter."
        }
    }
    fn search_working(&self) -> bool {
        self.spotlight.rx.is_some() || self.spotlight.files.pending()
    }
    fn search_status(&self) -> String {
        let search = &self.spotlight;
        if let Some(notice) = &search.notice {
            return notice.clone();
        }
        if search.scope == Scope::Files
            && let Some(note) = search.files.note()
        {
            return note.into();
        }
        if self.search_working() {
            return "Searching…".into();
        }
        let count = search.hits.len();
        let mut status = format!("{count} result{}", if count == 1 { "" } else { "s" });
        if search.messages.limited || search.messages.unreadable > 0 {
            status.push_str(" · some history was not searched, refine to see more");
        }
        status
    }

    pub(in crate::app) fn spotlight(&mut self, ctx: &egui::Context) {
        if !self.search_open || self.search_blocked() {
            return;
        }
        self.refresh_search(ctx);
        let mut activate = None;
        let mut close = false;
        let response = prompt_ui::palette(ctx, egui::Id::new("spotlight-search"), 644.0, |ui| {
            let colors = theme::palette(ctx);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // Reserve navigation keys before TextEdit can treat them as caret
            // movement or submit them to a previously focused control.
            let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
            let up = pressed(egui::Modifiers::NONE, egui::Key::ArrowUp);
            let down = pressed(egui::Modifiers::NONE, egui::Key::ArrowDown);
            let enter = pressed(egui::Modifiers::NONE, egui::Key::Enter);
            let back = pressed(egui::Modifiers::SHIFT, egui::Key::Tab);
            let next = pressed(egui::Modifiers::NONE, egui::Key::Tab);
            let keyboard = prompt_ui::keyboard_available(ui);
            let full = ui.available_width();
            let compact = full < 460.0;

            ui.allocate_ui_with_layout(
                Vec2::new(full, 52.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_height(52.0);
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    icons::draw_fitted(ui, icon.center(), 15.0, Icon::Search, colors.muted);
                    ui.add_space(TEXT_LEFT - 16.0);
                    let width = (ui.available_width() - 32.0 - 10.0).max(60.0);
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .id(egui::Id::new("spotlight-query"))
                            .hint_text(match self.spotlight.scope {
                                Scope::Files => "File name or path, optionally :line",
                                _ if compact => "Search everything…",
                                _ => "Search chats, messages, settings, files…",
                            })
                            .char_limit(256)
                            .font(FontId::proportional(16.0))
                            .margin(egui::Margin::ZERO)
                            .desired_width(width)
                            .min_size(Vec2::new(width, 34.0))
                            .vertical_align(Align::Center)
                            .lock_focus(true)
                            .frame(false),
                    );
                    if self.focus_search {
                        // Asking again would drop the field's hold on Tab.
                        if !input.has_focus() {
                            input.request_focus();
                        }
                        self.focus_search = false;
                    }
                    if input.changed() {
                        self.spotlight.changed_at = ui.input(|i| i.time);
                        self.spotlight.selected = 0;
                        self.spotlight.notice = None;
                        self.refresh_search(ctx);
                    }
                    ui.add_space(10.0);
                    close |= escape_key(ui);
                },
            );
            divider(ui);
            ui.add_space(10.0);
            let mut scope = self.spotlight.scope;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                for item in Scope::ALL {
                    if filter(ui, item, self.spotlight.scope == item) {
                        scope = item;
                    }
                }
            });
            ui.add_space(4.0);
            if keyboard && (next || back) {
                scope = scope.step(next);
            }

            let mut moved = false;
            if keyboard {
                let count = self.spotlight.hits.len();
                for (pressed, forward) in [(down, true), (up, false)] {
                    if pressed && count > 0 {
                        self.spotlight.selected =
                            (self.spotlight.selected + if forward { 1 } else { count - 1 }) % count;
                        moved = true;
                    }
                }
                if enter {
                    activate = self.spotlight.hits.get(self.spotlight.selected).cloned();
                }
            }

            // A fixed height: results arriving or changing never move the window.
            let chrome = if compact { 270.0 } else { 210.0 };
            let height = (ctx.screen_rect().height() - chrome).clamp(110.0, 420.0);
            let (area, _) = ui.allocate_exact_size(Vec2::new(full, height), Sense::hover());
            let area = area.expand2(egui::vec2(BLEED, 0.0));
            let mut list = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("spotlight-list")
                    .max_rect(area)
                    .layout(Layout::top_down(Align::LEFT)),
            );
            // The default 3pt clip margin lets rows show above the sticky heading.
            list.visuals_mut().clip_rect_margin = 0.0;
            let query = self.search.trim().to_owned();
            let mut sticky = None;
            let mut show_all = None;
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt("spotlight-results")
                .max_height(height)
                .auto_shrink([false, false]);
            if std::mem::take(&mut self.spotlight.scroll_top) {
                scroll = scroll.vertical_scroll_offset(0.0);
            }
            scroll.show(&mut list, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                if self.spotlight.hits.is_empty() {
                    ui.add_space(height * 0.5 - 20.0);
                    ui.vertical_centered(|ui| {
                        ui.set_max_width(full);
                        ui.add(
                            egui::Label::new(
                                RichText::new(self.search_empty_text())
                                    .size(12.5)
                                    .color(colors.muted),
                            )
                            .wrap(),
                        );
                    });
                }
                let mut index = 0;
                for (number, group) in self.spotlight.groups.iter().enumerate() {
                    let (rect, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), HEADER),
                        Sense::hover(),
                    );
                    if rect.top() <= area.top() + 1.0 {
                        sticky = Some(number);
                    }
                    if group_heading(ui, rect, ui.id().with(("show-all", number)), group) {
                        show_all = Some(group.kind.scope());
                    }
                    for hit in self.spotlight.hits.iter().skip(index).take(group.shown) {
                        let selected = self.spotlight.selected == index;
                        let response = result_row(ui, hit, &query, selected);
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(egui::Id::new(("spotlight-row", index)), response.rect)
                        });
                        if moved && selected {
                            // Clears the sticky heading when moving up.
                            let mut target = response.rect;
                            target.min.y -= HEADER;
                            ui.scroll_to_rect_animation(
                                target,
                                None,
                                egui::style::ScrollAnimation::none(),
                            );
                        }
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                &hit.candidate.title,
                            )
                        });
                        if response.clicked() {
                            activate = Some(hit.clone());
                        }
                        index += 1;
                    }
                }
            });
            if let Some(group) = sticky.and_then(|n| self.spotlight.groups.get(n)) {
                let rect = egui::Rect::from_min_size(area.min, Vec2::new(area.width(), HEADER));
                // Cover the rows underneath for clicks as well as paint.
                list.interact(
                    rect,
                    list.id().with("spotlight-sticky-header"),
                    Sense::click(),
                );
                list.painter()
                    .rect_filled(rect, 0, prompt_ui::background(ctx));
                #[cfg(test)]
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("spotlight-sticky"), rect));
                if group_heading(&list, rect, list.id().with("sticky-show-all"), group) {
                    show_all = Some(group.kind.scope());
                }
            }

            divider(ui);
            ui.allocate_ui_with_layout(
                Vec2::new(full, 38.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.set_min_height(38.0);
                    let text = |text: String| RichText::new(text).size(11.5).color(colors.muted);
                    if !compact {
                        ui.label(text("↑ ↓ select    Tab filter    Enter open".into()));
                        ui.add_space(16.0);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let status = self.search_status();
                        ui.add(egui::Label::new(text(status.clone())).truncate())
                            .on_hover_text(status);
                    });
                },
            );
            if let Some(kind_scope) = show_all {
                scope = kind_scope;
            }
            if scope != self.spotlight.scope {
                self.spotlight.scope = scope;
                self.spotlight.selected = 0;
                self.spotlight.scroll_top = true;
                self.spotlight.notice = None;
                activate = None;
                self.focus_search = true;
                ctx.request_repaint();
            }
        });
        if response.should_close() || close {
            self.close_search();
        } else if let Some(hit) = activate {
            self.activate_search_hit(hit);
        }
    }
}
