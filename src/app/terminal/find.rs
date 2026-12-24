//! Compact in-terminal find bar (Cmd+F) with scrollback search and cell highlighting.
use super::*;
use crate::terminal::SearchMatch;

const MAX_MATCHES: usize = 2_000;

#[derive(Default)]
pub(super) struct TerminalFind {
    pub open: bool,
    pub query: String,
    pub focus_input: bool,
    pub active: usize,
    pub matches: Vec<SearchMatch>,
    pub jump_requested: bool,
    last_query: String,
    last_tab_id: u64,
    last_seq: u64,
}

impl TerminalFind {
    pub(super) fn input_id() -> egui::Id {
        egui::Id::new("terminal-find-input")
    }

    pub(super) fn open(&mut self) {
        self.open = true;
        self.focus_input = true;
        if !self.matches.is_empty() {
            self.jump_requested = true;
        }
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.focus_input = false;
        self.jump_requested = false;
        self.matches.clear();
        self.last_query.clear();
    }

    pub(super) fn invalidate(&mut self) {
        self.matches.clear();
        self.active = 0;
        self.last_seq = u64::MAX;
    }

    pub(super) fn next(&mut self) {
        if self.matches.is_empty() {
            return;
        }
        self.active = (self.active + 1) % self.matches.len();
        self.jump_requested = true;
    }

    pub(super) fn prev(&mut self) {
        if self.matches.is_empty() {
            return;
        }
        self.active = (self.active + self.matches.len() - 1) % self.matches.len();
        self.jump_requested = true;
    }

    pub(super) fn sync<CB: vt100::Callbacks>(
        &mut self,
        tab_id: u64,
        seq: u64,
        parser: &mut vt100::Parser<CB>,
    ) {
        if !self.open {
            return;
        }
        if self.query.is_empty() {
            self.matches.clear();
            self.active = 0;
            self.last_query.clear();
            self.last_tab_id = tab_id;
            self.last_seq = seq;
            self.jump_requested = false;
            return;
        }
        let changed =
            self.query != self.last_query || self.last_tab_id != tab_id || self.last_seq != seq;
        if changed {
            let query_changed = self.query != self.last_query || self.last_tab_id != tab_id;
            self.matches = crate::terminal::search_matches(parser, &self.query, MAX_MATCHES);
            self.last_query = self.query.clone();
            self.last_tab_id = tab_id;
            self.last_seq = seq;
            if self.matches.is_empty() {
                self.active = 0;
            } else if query_changed {
                // Start at the most recent match (nearest bottom of terminal).
                self.active = self.matches.len() - 1;
                self.jump_requested = true;
            } else {
                self.active = self.active.min(self.matches.len() - 1);
            }
        }
        if self.jump_requested
            && let Some(found) = self.matches.get(self.active)
        {
            let offset = crate::terminal::scrollback_for_line(parser.screen(), found.line_from_top);
            parser.screen_mut().set_scrollback(offset);
            self.jump_requested = false;
        }
    }

    /// Render the slim search bar. Returns `true` when closed so caller restores PTY focus.
    pub(super) fn show_bar(&mut self, ui: &mut egui::Ui, controls: &mut Vec<egui::Id>) -> bool {
        let colors = theme::palette(ui.ctx());
        let mut closed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().interact_size.y = 22.0;
            icons::inline(ui, Icon::Search, colors.muted);
            let field_width = (ui.available_width() - 156.0).clamp(90.0, 260.0);
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id(Self::input_id())
                    .hint_text("Find in terminal…")
                    .font(FontId::proportional(11.5))
                    .margin(egui::Margin::symmetric(7, 3))
                    .desired_width(field_width),
            );
            controls.push(edit.id);
            if self.focus_input {
                edit.request_focus();
                self.focus_input = false;
            }
            if edit.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        edit.id,
                        egui::EventFilter {
                            escape: true,
                            ..Default::default()
                        },
                    )
                });
                let (enter, shift_enter, escape) = ui.input_mut(|input| {
                    let shift = input.modifiers.shift;
                    let esc = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                    let ret = if shift {
                        false
                    } else {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    };
                    let sret = if shift {
                        input.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter)
                    } else {
                        false
                    };
                    (ret, sret, esc)
                });
                if escape {
                    self.close();
                    closed = true;
                } else if shift_enter {
                    self.prev();
                } else if enter {
                    self.next();
                }
            }

            let count_label = if self.query.is_empty() {
                String::new()
            } else if self.matches.is_empty() {
                "0 matches".into()
            } else {
                format!("{} / {}", self.active + 1, self.matches.len())
            };
            if !count_label.is_empty() {
                ui.label(
                    RichText::new(count_label)
                        .size(11.0)
                        .color(if self.matches.is_empty() {
                            colors.dim
                        } else {
                            colors.muted
                        }),
                );
            }

            let has_matches = !self.matches.is_empty();
            let prev = ui
                .add_enabled_ui(has_matches, |ui| {
                    icons::button(ui, Icon::ArrowUp, "Previous match (Shift+Enter)")
                })
                .inner;
            controls.push(prev.id);
            if prev.clicked() {
                self.prev();
            }
            let next = ui
                .add_enabled_ui(has_matches, |ui| {
                    icons::button(ui, Icon::ArrowDown, "Next match (Enter)")
                })
                .inner;
            controls.push(next.id);
            if next.clicked() {
                self.next();
            }
            let close = icons::button(ui, Icon::Close, "Close find (Escape)");
            controls.push(close.id);
            if close.clicked() {
                self.close();
                closed = true;
            }
        });
        closed
    }
}
