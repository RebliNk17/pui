//! The task rail acts on intent IDs, including intents that do not have a run.
use super::*;

pub(in crate::app::factory::ui) fn tone(s: TaskState, c: &theme::Palette) -> Color32 {
    match s {
        TaskState::Blocked | TaskState::NeedsHuman => c.amber,
        TaskState::Failed | TaskState::Interrupted => c.red,
        TaskState::Running => c.blue,
        TaskState::Shipped => c.green,
        _ => c.muted,
    }
}

pub(in crate::app::factory::ui) fn allow_motion(ui: &egui::Ui) -> bool {
    ui.style().animation_time > 0. && theme::allow_motion(ui.ctx())
}
pub(in crate::app::factory::ui) fn status_icon(
    ui: &egui::Ui,
    rect: egui::Rect,
    state: TaskState,
    color: Color32,
    motion: bool,
) {
    let p = ui.painter();
    let mid = rect.center();
    let stroke = Stroke::new(1.5, color);
    let icon = match state {
        TaskState::Interrupted => {
            p.circle_stroke(mid, 7., stroke);
            for x in [-2., 2.] {
                p.line_segment([mid + egui::vec2(x, -3.), mid + egui::vec2(x, 3.)], stroke);
            }
            return;
        }
        TaskState::Blocked => {
            p.add(egui::Shape::closed_line(
                vec![
                    mid + egui::vec2(0., -7.),
                    mid + egui::vec2(7., 6.),
                    mid + egui::vec2(-7., 6.),
                ],
                stroke,
            ));
            p.line_segment(
                [mid - egui::vec2(0., 2.5), mid + egui::vec2(0., 1.5)],
                stroke,
            );
            p.circle_filled(mid + egui::vec2(0., 4.), 0.9, color);
            return;
        }
        TaskState::Running if motion => {
            egui::Spinner::new().color(color).paint_at(ui, rect);
            return;
        }
        TaskState::Running => Icon::Play,
        TaskState::Queued => Icon::Clock,
        TaskState::Shipped => Icon::Check,
        TaskState::NeedsHuman => Icon::Shield,
        TaskState::Draft => Icon::Edit,
        TaskState::Cancelled => Icon::Stop,
        TaskState::Failed => Icon::Close,
    };
    icons::draw(ui, rect, icon, color);
}

fn state_at(i: usize) -> Option<TaskState> {
    i.checked_sub(1).and_then(|i| STATES.get(i).copied())
}
fn label(i: usize) -> &'static str {
    state_at(i).map_or("All states", TaskState::label)
}
fn filter_field(ui: &mut egui::Ui, desk: &mut DeskState) {
    let colors = theme::palette(ui.ctx());
    let active = desk.filter.is_some();
    let current = desk.filter.map_or("All states", TaskState::label);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(34.), Sense::click());
    let hot = response.hovered() || response.has_focus();
    ui.painter().rect(
        rect,
        7.,
        if active {
            colors.accent_bg
        } else if hot {
            colors.hover
        } else {
            colors.bg
        },
        Stroke::new(
            1.,
            if active || hot {
                colors.accent.gamma_multiply(0.55)
            } else {
                colors.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    icons::draw(
        ui,
        egui::Rect::from_center_size(rect.center(), Vec2::splat(15.)),
        Icon::Sliders,
        if active {
            colors.accent
        } else if hot {
            colors.text
        } else {
            colors.muted
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            format!("Filter tasks ({current})"),
        )
    });
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("Filter tasks by status · {current}"));
    let id = response.id.with("options");
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    let locked = egui::EventFilter {
        vertical_arrows: true,
        escape: open,
        ..Default::default()
    };
    if response.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter_current(response.id, locked));
    }
    let mut set = None;
    if !open && (response.clicked() || response.has_focus() && key(egui::Key::ArrowDown)) {
        set = Some(true);
        desk.filter_prefix.clear();
        desk.filter_cursor = desk
            .filter
            .and_then(|s| STATES.iter().position(|x| *x == s))
            .map_or(0, |i| i + 1);
        ui.memory_mut(|m| {
            m.request_focus_with_filter(
                response.id,
                egui::EventFilter {
                    escape: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
    } else if open {
        if key(egui::Key::Escape) {
            set = Some(false);
            response.request_focus();
        } else if key(egui::Key::Enter) || key(egui::Key::Space) {
            desk.filter = state_at(desk.filter_cursor);
            set = Some(false);
            response.request_focus();
        } else if response.clicked() || ui.input(|i| i.key_pressed(egui::Key::Tab)) {
            set = Some(false);
        } else if key(egui::Key::ArrowDown) {
            desk.filter_cursor = (desk.filter_cursor + 1).min(STATES.len());
        } else if key(egui::Key::ArrowUp) {
            desk.filter_cursor = desk.filter_cursor.saturating_sub(1);
        } else if key(egui::Key::Home) {
            desk.filter_cursor = 0;
        } else if key(egui::Key::End) {
            desk.filter_cursor = STATES.len();
        }
        let (typed, now) = ui.input(|i| {
            (
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
                i.time,
            )
        });
        if !typed.trim().is_empty() {
            if now - desk.prefix_at > 0.8 {
                desk.filter_prefix.clear();
            }
            desk.filter_prefix.push_str(&typed.to_lowercase());
            desk.prefix_at = now;
            if let Some(i) = (0..=STATES.len())
                .find(|i| label(*i).to_lowercase().starts_with(&desk.filter_prefix))
            {
                desk.filter_cursor = i;
            }
        }
    }
    egui::Popup::menu(&response)
        .id(id)
        .open_memory(set.map(egui::SetOpenCommand::Bool))
        .frame(prompt_ui::popup(ui.ctx()))
        .show(|ui| {
            theme::menu_controls(ui);
            for i in 0..=STATES.len() {
                let r = ui.selectable_label(desk.filter_cursor == i, label(i));
                if r.clicked() {
                    desk.filter = state_at(i);
                    response.request_focus();
                    ui.close();
                }
            }
        });
}
impl Pui {
    pub(super) fn task_list(&mut self, ui: &mut egui::Ui) {
        let search_id = egui::Id::new("factory-task-search");
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 18,
                right: 18,
                top: 24,
                bottom: 15,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Tasks").size(23.).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.new_factory_draft_action(ui)
                    });
                });
                ui.add_space(9.);
                let editing = ui
                    .memory(|m| m.focused())
                    .is_some_and(|id| egui::TextEdit::load_state(ui.ctx(), id).is_some());
                if ui.is_enabled()
                    && !editing
                    && !egui::Popup::is_any_open(ui.ctx())
                    && ui.memory(|m| m.top_modal_layer().is_none())
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Slash))
                {
                    self.factory.desk.focus_row = false;
                    ui.memory_mut(|m| m.request_focus(search_id));
                    ui.input_mut(|i| {
                        i.events
                            .retain(|e| !matches!(e,egui::Event::Text(t) if t=="/"))
                    });
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    // 34px filter button, 8px gap and the search box's own 1px border on each side.
                    let w = (ui.available_width() - 34. - 8. - 2.).max(60.);
                    let escape = ui.is_enabled()
                        && (ui.memory(|m| {
                            m.has_focus(search_id) || m.focus_lost_by_escape(search_id)
                        }))
                        && ui
                            .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                    let c = theme::palette(ui.ctx());
                    let focused = ui.memory(|m| m.has_focus(search_id));
                    // Vertically centered single-line search bar (exact centerline for icon, text, and `/` badge).
                    let search_frame = egui::Frame::new()
                        .fill(c.bg)
                        .stroke(Stroke::new(1., if focused { c.accent } else { c.border }))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::ZERO)
                        .show(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(w, 32.),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.;
                                    ui.add_space(9.);
                                    let (ic_rect, _) =
                                        ui.allocate_exact_size(Vec2::splat(13.), Sense::hover());
                                    icons::draw(ui, ic_rect, Icon::Search, c.muted);
                                    let badge_reserve = if w > 100. { 26. } else { 8. };
                                    let input_w = (ui.available_width() - badge_reserve).max(24.);
                                    let edit = ui.add(
                                        egui::TextEdit::singleline(&mut self.factory.desk.search)
                                            .id(search_id)
                                            .frame(false)
                                            .hint_text(
                                                RichText::new("Find a task…")
                                                    .size(12.5)
                                                    .color(c.dim),
                                            )
                                            .font(FontId::proportional(12.5))
                                            .desired_width(input_w),
                                    );
                                    if w > 100. {
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.add_space(7.);
                                                let (shortcut, _) = ui.allocate_exact_size(
                                                    Vec2::splat(16.),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_stroke(
                                                    shortcut,
                                                    4.,
                                                    Stroke::new(1., c.border),
                                                    egui::StrokeKind::Inside,
                                                );
                                                ui.painter().text(
                                                    shortcut.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    "/",
                                                    FontId::monospace(10.),
                                                    c.muted,
                                                );
                                            },
                                        );
                                    }
                                    edit
                                },
                            )
                            .inner
                        });
                    let search = search_frame
                        .inner
                        .on_hover_text("Find by task, state or step ( / )");
                    if escape {
                        self.factory.desk.search.clear();
                        search.request_focus();
                    }
                    filter_field(ui, &mut self.factory.desk);
                });
            });
        let rows = rows(&self.factory);
        let preferred = rows
            .iter()
            .find(|r| Some(&r.id) == self.factory.desk.selected.as_ref())
            .or_else(|| {
                rows.iter()
                    .find(|r| r.run.is_some() && r.run == self.factory.selected_run)
            })
            .or_else(|| rows.first());
        choose(&mut self.factory, preferred);
        let motion = allow_motion(ui);
        egui::TopBottomPanel::bottom("factory-task-count")
            .exact_height(35.)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(18, 0)))
            .show_inside(ui, |ui| {
                let rect = ui.available_rect_before_wrap();
                ui.painter().hline(
                    rect.expand2(Vec2::new(18., 0.)).x_range(),
                    rect.top(),
                    Stroke::new(1., theme::palette(ui.ctx()).border),
                );
                ui.allocate_ui_with_layout(
                    rect.size(),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(theme::small(
                                ui,
                                format!(
                                    "{} tasks · grouped by pipeline stage",
                                    self.factory.store.intents.len()
                                ),
                            ))
                            .truncate(),
                        );
                    },
                );
            });
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(8, 0))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("factory-task-list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if rows.is_empty() {
                            ui.add_space(12.);
                            if self.factory.store.intents.is_empty() {
                                ui.label("No tasks yet.");
                                ui.label(theme::small(ui, "Choose New task to describe some work, or send a chat here from the sidebar."));
                                return;
                            }
                            ui.label("No matching tasks.");
                            if action_pill(ui, "Clear filters", theme::palette(ui.ctx()).muted, false, true).clicked() {
                                self.factory.desk.search.clear();
                                self.factory.desk.filter = None;
                                ui.memory_mut(|m| m.request_focus(search_id));
                            }
                            return;
                        }
                        for (i, name) in PHASES.iter().enumerate() {
                            let count = rows.iter().filter(|r| r.phase == i).count();
                            if count == 0
                                && (!self.factory.desk.search.is_empty()
                                    || self.factory.desk.filter.is_some())
                            {
                                continue;
                            }
                            if i != 0 {
                                ui.add_space(5.);
                            }
                            egui::Frame::NONE
                                .inner_margin(egui::Margin::symmetric(10, 0))
                                .show(ui, |ui| {
                                    let c = theme::palette(ui.ctx());
                                    ui.spacing_mut().interact_size.y = 15.;
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(name.to_uppercase())
                                                .size(10.)
                                                .strong()
                                                .color(if count == 0 { c.dim } else { c.muted }),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(if count == 0 {
                                                        "0 tasks".into()
                                                    } else {
                                                        format!("{count:02}")
                                                    })
                                                    .monospace()
                                                    .size(10.)
                                                    .color(c.dim),
                                                );
                                            },
                                        );
                                    });
                                });
                            for r in rows.iter().filter(|r| r.phase == i) {
                                let selected = self.factory.desk.selected.as_ref() == Some(&r.id);
                                let response = ui
                                    .push_id(&r.id, |ui| task_row(ui, r, selected, motion))
                                    .inner;
                                if selected && std::mem::take(&mut self.factory.desk.focus_row) {
                                    response.request_focus();
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() {
                                    choose(&mut self.factory, Some(r));
                                    self.factory.desk.detail_open = true;
                                    self.factory.desk.focus_back = true;
                                }
                            }
                        }
                    });
            });
    }
}
fn task_row(ui: &mut egui::Ui, row: &Row, selected: bool, motion: bool) -> egui::Response {
    let c = theme::palette(ui.ctx());
    let width = ui.available_width().max(90.);
    let color = tone(row.status, c);
    let meta = egui::WidgetText::from(
        RichText::new(&row.location)
            .monospace()
            .size(10.)
            .color(c.muted),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (width * 0.42).max(44.),
        egui::TextStyle::Body,
    );
    let title_width = width - 46. - meta.size().x;
    let stacked = title_width < 115.;
    let job = egui::WidgetText::from(RichText::new(&row.title).size(13.).strong().color(c.text))
        .into_layout_job(ui.style(), egui::FontSelection::Default, Align::Min);
    let mut job = std::sync::Arc::unwrap_or_clone(job);
    // Two lines at most; the full title is on hover.
    job.wrap.max_width = if stacked { width - 44. } else { title_width };
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = false;
    let title = ui.fonts(|f| f.layout_job(job));
    let elided = title.elided;
    let height = title.size().y + if stacked { meta.size().y + 2. } else { 0. };
    let (rect, res) =
        ui.allocate_exact_size(Vec2::new(width, (height + 14.).max(40.)), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if selected {
            c.accent_bg
        } else if res.hovered() {
            c.hover
        } else {
            Color32::TRANSPARENT
        };
        p.rect_filled(rect, 7., fill);
        if res.has_focus() || selected {
            p.rect_stroke(
                rect,
                7.,
                Stroke::new(
                    1.,
                    if res.has_focus() {
                        c.accent
                    } else {
                        c.accent.gamma_multiply(0.5)
                    },
                ),
                egui::StrokeKind::Inside,
            );
        }
        if selected {
            p.rect_filled(
                egui::Rect::from_min_max(
                    rect.min + Vec2::new(1., 4.),
                    egui::pos2(rect.left() + 4., rect.bottom() - 4.),
                ),
                2.,
                c.accent,
            );
        }
        status_icon(
            ui,
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + 18., rect.center().y),
                Vec2::splat(15.),
            ),
            row.status,
            color,
            motion,
        );
        let left = rect.left() + 34.;
        let top = rect.center().y - height * 0.5;
        let meta_pos = if stacked {
            egui::pos2(left, top + title.size().y + 2.)
        } else {
            egui::pos2(
                rect.right() - 10. - meta.size().x,
                rect.center().y - meta.size().y * 0.5,
            )
        };
        p.galley(meta_pos, meta, c.muted);
        p.galley(egui::pos2(left, top), title, c.text);
    }
    res.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            true,
            selected,
            format!("{}, {}, {}", row.title, row.status.label(), row.location),
        )
    });
    let res = if elided {
        res.on_hover_text(&row.title)
    } else {
        res
    };
    if res.enabled() && res.has_focus() && !res.hovered() {
        res.show_tooltip_text(row.status.label());
    }
    res.on_hover_text(format!("{} · {}", row.status.label(), row.id))
}
