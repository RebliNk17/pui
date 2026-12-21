//! The task rail acts on intent IDs, including intents that do not have a run.
use super::*;

pub(super) fn tone(s: TaskState, c: &theme::Palette) -> Color32 {
    match s {
        TaskState::Blocked | TaskState::NeedsHuman => c.amber,
        TaskState::Failed | TaskState::Interrupted => c.red,
        TaskState::Running => c.blue,
        TaskState::Shipped => c.green,
        _ => c.muted,
    }
}

pub(super) fn allow_motion(ui: &egui::Ui) -> bool {
    if ui.style().animation_time <= 0. {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        !objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}
pub(super) fn status_icon(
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
    let response = ui
        .button(desk.filter.map_or("All states", TaskState::label))
        .on_hover_text("Filter tasks by status");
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
        ui.horizontal(|ui| {
            ui.label(RichText::new("Tasks").size(18.).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.new_factory_draft_action(ui)
            });
        });
        ui.add_space(5.);
        let search_id = ui.make_persistent_id("factory-task-search");
        let editing = ui
            .memory(|m| m.focused())
            .is_some_and(|id| egui::TextEdit::load_state(ui.ctx(), id).is_some());
        if !editing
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
            let w = (ui.available_width() - 104.).max(75.);
            let escape = (ui
                .memory(|m| m.has_focus(search_id) || m.focus_lost_by_escape(search_id)))
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            let search = ui
                .add(
                    theme::text_field(&mut self.factory.desk.search, "Find a task…")
                        .id(search_id)
                        .desired_width(w),
                )
                .on_hover_text("Find by task, state or step ( / )");
            if escape {
                self.factory.desk.search.clear();
                search.request_focus();
            }
            filter_field(ui, &mut self.factory.desk);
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
        egui::ScrollArea::vertical()
            .id_salt("factory-task-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if rows.is_empty() {
                    ui.add_space(12.);
                    ui.label("No matching tasks.");
                    if ui.button("Clear filters").clicked() {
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
                    ui.add_space(9.);
                    ui.label(theme::caption(
                        ui,
                        format!("{}  ·  {count}", name.to_uppercase()),
                    ));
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
    }
}
fn task_row(ui: &mut egui::Ui, row: &Row, selected: bool, motion: bool) -> egui::Response {
    let c = theme::palette(ui.ctx());
    let width = ui.available_width().max(90.);
    let color = tone(row.status, c);
    let title = egui::WidgetText::from(RichText::new(&row.title).size(13.).strong().color(c.text))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Wrap),
            width - 44.,
            egui::TextStyle::Body,
        );
    let meta = egui::WidgetText::from(theme::small(ui, &row.location)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width - 44.,
        egui::TextStyle::Body,
    );
    let (rect, res) = ui.allocate_exact_size(
        Vec2::new(width, title.size().y + meta.size().y + 14.),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if selected {
            c.accent_bg
        } else if res.hovered() {
            c.hover
        } else {
            c.sidebar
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
        status_icon(
            ui,
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + 16., rect.top() + 15.),
                Vec2::splat(15.),
            ),
            row.status,
            color,
            motion,
        );
        let origin = rect.min + egui::vec2(32., 6.);
        p.galley(origin + egui::vec2(0., title.size().y + 2.), meta, c.muted);
        p.galley(origin, title, c.text);
    }
    res.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            true,
            selected,
            format!("{}, {}, {}", row.title, row.status.label(), row.location),
        )
    });
    if res.has_focus() && !res.hovered() {
        res.show_tooltip_text(row.status.label());
    }
    res.on_hover_text(format!("{} · {}", row.status.label(), row.id))
}
