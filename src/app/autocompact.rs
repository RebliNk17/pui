//! `/autocompact`: a token limit for auto-compaction, scoped by model and chat.
use super::*;

#[cfg(test)]
mod tests;

pub(super) const COMMAND: &str = "/autocompact";
pub(super) const RECOMMENDED: u64 = 400_000;
/// Tokens, menu description, question description.
pub(super) const PRESETS: [(u64, &str, &str); 4] = [
    (
        250_000,
        "Lowest cost, summarizes most often",
        "Lowest cost, summarizes most often",
    ),
    (
        RECOMMENDED,
        "Recommended: focused and cheaper, with room for large tasks",
        "Keeps long chats focused and cheaper, with room for large tasks",
    ),
    (
        600_000,
        "Keeps more detail, costs more per message",
        "Keeps more detail, costs more per message",
    ),
    (
        800_000,
        "Keeps the most detail, highest cost",
        "Keeps the most detail, highest cost",
    ),
];
const RANGE: std::ops::RangeInclusive<u64> = 100_000..=10_000_000;
const RANGE_ERROR: &str = "Enter a value from 100k to 10m";
const MAX_LIMITS: usize = 64;

/// Applies to every chat unless `session` or `since` narrows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) struct Limit {
    pub tokens: u64,
    /// `provider/id`; every model with a larger context window when absent.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    /// Also applies to chats created from this time (Unix milliseconds).
    #[serde(default)]
    pub since: Option<i64>,
}
impl Limit {
    fn replaces(&self, old: &Self) -> bool {
        let model = self.model.is_none() || self.model == old.model;
        let all_chats = self.session.is_none() && self.since.is_none();
        model
            && (all_chats
                || old.since.is_none() && old.session.is_some() && self.session == old.session)
    }
}
pub(super) fn add(limits: &mut Vec<Limit>, limit: Limit) {
    limits.retain(|old| !limit.replaces(old));
    limits.push(limit);
    let excess = limits.len().saturating_sub(MAX_LIMITS);
    limits.drain(..excess);
}

/// Accepts `600k`, `1.5m`, `250000` and `250,000`.
pub(super) fn parse(text: &str) -> Result<u64, &'static str> {
    let text = text.trim().to_lowercase().replace([',', '_'], "");
    let (number, unit) = match text.strip_suffix('k') {
        Some(number) => (number, 1_000.0),
        None => match text.strip_suffix('m') {
            Some(number) => (number, 1_000_000.0),
            None => (text.as_str(), 1.0),
        },
    };
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err(RANGE_ERROR);
    }
    let tokens = (number.parse::<f64>().map_err(|_| RANGE_ERROR)? * unit).round() as u64;
    RANGE.contains(&tokens).then_some(tokens).ok_or(RANGE_ERROR)
}
pub(super) fn label(tokens: u64) -> String {
    if tokens >= 1_000_000 && tokens % 10_000 == 0 {
        format!("{}m", tokens as f64 / 1_000_000.0)
    } else if tokens % 1_000 == 0 {
        format!("{}k", tokens / 1_000)
    } else {
        tokens.to_string()
    }
}
/// `/autocompact` alone or followed by an argument.
pub(super) fn is_command(draft: &str) -> bool {
    draft
        .strip_prefix(COMMAND)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}
pub(super) fn awaiting_value(draft: &str) -> bool {
    draft.trim_end() == COMMAND
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Size,
    Models,
    Chats,
}
struct Choice {
    label: String,
    description: String,
    enabled: bool,
}
impl Choice {
    fn new(label: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: description.into(),
            enabled: true,
        }
    }
}
/// Up to three short questions; the size is skipped when it was typed.
pub(super) struct Card {
    /// Pi session ID; the card only shows in the chat that opened it.
    session: String,
    page: Page,
    asks_size: bool,
    tokens: u64,
    text: String,
    error: Option<&'static str>,
    all_models: bool,
    selected: usize,
    /// The custom size field is active.
    editing: bool,
    focus: bool,
}
impl Card {
    fn go(&mut self, page: Page) {
        self.page = page;
        // The recommended answer starts highlighted on every page.
        self.selected = match page {
            Page::Size => PRESETS
                .iter()
                .position(|(tokens, ..)| *tokens == RECOMMENDED)
                .unwrap_or(0),
            _ => 0,
        };
        self.editing = false;
        self.error = None;
        self.focus = true;
    }
    fn choices(&self, model: &str, window: u64, percent: u32) -> Vec<Choice> {
        let size = label(self.tokens);
        match self.page {
            Page::Size => PRESETS
                .iter()
                .map(|(tokens, _, reason)| Choice::new(label(*tokens), *reason))
                .collect(),
            Page::Models => {
                // An unknown window (0) is left to the adapter to check.
                let fits = window == 0 || window > self.tokens;
                let mut only = Choice::new(
                    format!("Only {model}"),
                    if fits {
                        "Other models keep their current limit".into()
                    } else {
                        format!("Not available: its context window is {}", label(window))
                    },
                );
                only.enabled = fits;
                vec![
                    Choice::new(
                        format!("All models above {size}"),
                        format!("Smaller models stay at {percent}%"),
                    ),
                    only,
                ]
            }
            Page::Chats => vec![
                Choice::new("All chats", "Existing and new"),
                Choice::new(
                    "This chat and new ones",
                    "Other existing chats don't change",
                ),
                Choice::new("Only this chat", ""),
            ],
        }
    }
}

impl Pui {
    pub(super) fn open_autocompact(&mut self, args: &str) {
        if self.side_chat.rendering {
            self.state.notice = Some(
                "Expand this side chat before changing auto-compact. Your draft was kept.".into(),
            );
            return;
        }
        let typed = match (!args.is_empty()).then(|| parse(args)).transpose() {
            Ok(typed) => typed,
            Err(error) => {
                self.state.error = Some(format!("{error}. Your draft was kept."));
                return;
            }
        };
        let Some(session) = self
            .state
            .session_id
            .clone()
            .filter(|_| !self.state.model.is_empty())
        else {
            self.state.error = Some(
                "Wait for this chat to connect before changing auto-compact. Your draft was kept."
                    .into(),
            );
            return;
        };
        self.context_chips.clear();
        self.draft.clear();
        self.recall = Default::default();
        self.completions = Default::default();
        self.show_autocompact(session, typed);
    }
    pub(super) fn show_autocompact(&mut self, session: String, typed: Option<u64>) {
        let mut card = Card {
            session,
            page: Page::Size,
            asks_size: typed.is_none(),
            tokens: typed.unwrap_or(RECOMMENDED),
            text: String::new(),
            error: None,
            all_models: true,
            selected: 0,
            editing: false,
            focus: true,
        };
        card.go(if typed.is_some() {
            Page::Models
        } else {
            Page::Size
        });
        self.autocompact = Some(card);
        self.focus_composer = false;
    }
    pub(super) fn demo_autocompact(&mut self, page: &str) {
        self.prefs.hide_inspector = true;
        if page == "menu" {
            self.start_autocompact_draft();
            return;
        }
        self.show_autocompact(self.state.session_id.clone().unwrap_or_default(), None);
        if let Some(card) = self.autocompact.as_mut() {
            match page {
                "models" => card.go(Page::Models),
                "chats" => card.go(Page::Chats),
                _ => {}
            }
        }
    }
    fn start_autocompact_draft(&mut self) {
        self.draft = format!("{COMMAND} ");
        let ctx = self.ctx.clone();
        let id = composer_text::widget_id(&ctx, "composer");
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        let end = egui::text::CCursor::new(self.draft.chars().count());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(&ctx, id);
        self.focus_composer = true;
    }
    pub(super) fn autocompact_visible(&self) -> bool {
        !self.side_chat.rendering
            && self.autocompact.as_ref().is_some_and(|card| {
                card.session == self.state.session_id.as_deref().unwrap_or_default()
            })
    }
    /// Escape closes the card instead of stopping the agent.
    pub(super) fn autocompact_owns_escape(&self, ctx: &egui::Context) -> bool {
        self.autocompact_visible()
            && self.state.dialogs.is_empty()
            && !self.settings_open
            && !self.search_open
            && !self.attention.open
            && !self.model_picker_open
            && !self.effort_picker_open
            && !self.transcript.gallery.is_open()
            && !self.draft_images.gallery.is_open()
            && !self.terminals.focused(ctx)
            && !self.files.focused(ctx)
            && !self.completion_active(ctx)
    }
    fn active_model_window(&self) -> u64 {
        self.state
            .models
            .iter()
            .find(|m| m.id == self.state.model && m.provider == self.state.provider)
            .map(|m| m.context_window)
            .filter(|window| *window > 0)
            .unwrap_or(self.state.context_window as u64)
    }
    pub(super) fn autocompact_card(&mut self, ui: &mut egui::Ui) {
        if !self.autocompact_visible() {
            return;
        }
        self.focus_composer = false;
        let keyboard = self.autocompact_owns_escape(ui.ctx()) && prompt_ui::keyboard_available(ui);
        let window = self.active_model_window();
        let model = model_picker::model_label(&self.state);
        let percent = self.prefs.settings.compact_percent;
        let Some(card) = self.autocompact.as_mut() else {
            return;
        };
        let colors = theme::palette(ui.ctx());
        let choices = card.choices(&model, window, percent);
        let card_id = egui::Id::new("autocompact-card");
        let edit_id = egui::Id::new("autocompact-value");
        if card.focus && !card.editing && keyboard {
            ui.memory_mut(|m| m.request_focus(card_id));
            card.focus = false;
        }
        let mut chosen = None;
        let mut custom = false;
        let mut back = false;
        let mut moved = false;
        let mut entering = false;
        let cancel =
            keyboard && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let focused = ui.memory(|m| m.focused());
        if keyboard && card.editing && focused == Some(edit_id) {
            ui.input_mut(|i| {
                custom = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    card.editing = false;
                    card.focus = true;
                    card.selected = choices.len() - 1;
                }
            });
        } else if keyboard && !card.editing && focused.is_none_or(|id| id == card_id) {
            // Consume before the composer sees these keys.
            ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    card.selected = card.selected.saturating_sub(1);
                    moved = true;
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    if card.selected + 1 < choices.len() {
                        card.selected += 1;
                        moved = true;
                    } else if card.page == Page::Size {
                        card.editing = true;
                        card.focus = true;
                        entering = true;
                    }
                }
                back = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
                for (n, key) in [
                    egui::Key::Num1,
                    egui::Key::Num2,
                    egui::Key::Num3,
                    egui::Key::Num4,
                ]
                .into_iter()
                .enumerate()
                .take(choices.len())
                {
                    if i.consume_key(egui::Modifiers::NONE, key) {
                        chosen = Some(n);
                    }
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                    chosen = Some(card.selected);
                }
            });
        }
        // egui also moves its own focus for this arrow key; take focus next frame.
        let focus_edit = card.editing && card.focus && keyboard && !entering;
        if entering {
            ui.ctx().request_repaint();
        }
        let size = label(card.tokens);
        let (step, title, subtitle) = match card.page {
            Page::Size => (
                1,
                "When should chats auto-compact?".to_owned(),
                "Older messages are summarized at this size. The full chat stays saved.",
            ),
            Page::Models => (2, format!("Use {size} for which models?"), ""),
            Page::Chats => (3, "In which chats?".to_owned(), ""),
        };
        let progress = if card.asks_size {
            format!("{step} of 3")
        } else {
            format!("{} of 2", step - 1)
        };
        prompt_ui::compact_inline(ui.ctx()).show(ui, |ui| {
            prompt_ui::style(ui);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new((ui.available_width() - 52.0).max(80.0), 24.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(egui::Label::new(RichText::new(title).size(14.5).strong()).wrap());
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(progress).size(12.0).color(colors.dim));
                });
            });
            if !subtitle.is_empty() {
                ui.add(
                    egui::Label::new(RichText::new(subtitle).size(12.0).color(colors.muted)).wrap(),
                );
            }
            ui.add_space(3.0);
            let width = ui.available_width();
            let content: f32 = choices
                .iter()
                .map(|c| {
                    questions::components::row_height(ui, &c.label, &c.description, width) + 2.0
                })
                .sum();
            let height = content.min((ui.ctx().screen_rect().height() - 300.0).clamp(120.0, 600.0));
            egui::ScrollArea::vertical()
                .id_salt(("autocompact-choices", step))
                .min_scrolled_height(height)
                .max_height(height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.set_width(ui.available_width());
                    for (index, choice) in choices.iter().enumerate() {
                        let recommended = match card.page {
                            Page::Size => PRESETS[index].0 == RECOMMENDED,
                            _ => index == 0,
                        };
                        let selected = !card.editing && card.selected == index;
                        let row = ui
                            .add_enabled_ui(choice.enabled, |ui| {
                                questions::components::tagged_choice(
                                    ui,
                                    index + 1,
                                    &choice.label,
                                    if recommended { "Recommended" } else { "" },
                                    &choice.description,
                                    false,
                                    selected,
                                )
                            })
                            .inner;
                        if selected && moved {
                            row.scroll_to_me(Some(Align::Center));
                        }
                        if row.clicked() {
                            chosen = Some(index);
                        }
                    }
                });
            if card.page == Page::Size {
                ui.add_space(2.0);
                let edit = questions::components::inline_custom_input(
                    ui,
                    &mut card.text,
                    edit_id,
                    width,
                    focus_edit,
                    "Something else: 100k to 10m",
                );
                if focus_edit {
                    card.focus = false;
                } else if edit.gained_focus() {
                    card.editing = true;
                } else if edit.lost_focus() {
                    card.editing = false;
                }
                if edit.changed() {
                    card.error = None;
                }
                if let Some(error) = card.error {
                    ui.label(RichText::new(error).size(11.5).color(colors.red));
                }
            }
        });
        ui.add_space(6.0);
        if cancel {
            self.autocompact = None;
            self.focus_composer = true;
            return;
        }
        if back {
            match card.page {
                Page::Models if card.asks_size => card.go(Page::Size),
                Page::Chats => card.go(Page::Models),
                _ => {}
            }
            return;
        }
        if custom {
            match parse(&card.text) {
                Ok(tokens) => {
                    card.tokens = tokens;
                    card.go(Page::Models);
                }
                Err(error) => card.error = Some(error),
            }
            return;
        }
        let Some(index) = chosen.filter(|index| choices[*index].enabled) else {
            return;
        };
        match card.page {
            Page::Size => {
                card.tokens = PRESETS[index].0;
                card.go(Page::Models);
            }
            Page::Models => {
                card.all_models = index == 0;
                card.go(Page::Chats);
            }
            Page::Chats => self.set_autocompact(index),
        }
        ui.ctx().request_repaint();
    }
    /// `chats` is the answer index: all, this and new ones, or only this.
    fn set_autocompact(&mut self, chats: usize) {
        let Some(card) = self.autocompact.take() else {
            return;
        };
        let before = self.prefs.settings.clone();
        add(
            &mut self.prefs.settings.compact_limits,
            Limit {
                tokens: card.tokens,
                model: (!card.all_models)
                    .then(|| format!("{}/{}", self.state.provider, self.state.model)),
                session: (chats != 0).then_some(card.session),
                since: (chats == 1).then(|| chrono::Utc::now().timestamp_millis()),
            },
        );
        self.propagate_settings(&before);
        let value = label(card.tokens);
        let models = if card.all_models {
            format!("models above {value}")
        } else {
            model_picker::model_label(&self.state)
        };
        let chats = ["all chats", "this chat and new ones", "this chat"][chats];
        self.toasts.push(
            toasts::ToastKind::Success,
            toasts::ToastSource::Manual,
            format!("Auto-compact set to {value} for {models} in {chats}"),
            None,
            None,
            self.ctx.input(|i| i.time),
        );
        self.focus_composer = true;
    }
    /// Dimmed argument hint after `/autocompact` until a value is typed.
    pub(super) fn paint_autocompact_hint(
        &self,
        ui: &egui::Ui,
        output: &egui::widgets::text_edit::TextEditOutput,
    ) {
        if !awaiting_value(&self.draft) {
            return;
        }
        let caret = output
            .galley
            .pos_from_cursor(egui::text::CCursor::new(self.draft.chars().count()))
            .translate(output.galley_pos.to_vec2());
        let gap = if self.draft.ends_with(' ') { 0.0 } else { 5.0 };
        let left = caret.left() + gap;
        let width = output.text_clip_rect.right() - left - 6.0;
        if width < 28.0 {
            return;
        }
        let color = theme::palette(ui.ctx()).dim;
        let mut job = egui::text::LayoutJob::simple_singleline(
            "250k, 400k recommended, 600k, 800k or something else".into(),
            FontId::proportional(14.0),
            color,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        let painter = ui
            .painter()
            .with_clip_rect(output.text_clip_rect.intersect(ui.clip_rect()));
        let galley = painter.layout_job(job);
        let top = caret.center().y - galley.size().y * 0.5;
        painter.galley(egui::pos2(left, top), galley, color);
    }
    pub(super) fn autocompact_limits_row(&mut self, ui: &mut egui::Ui) {
        let limits = &self.prefs.settings.compact_limits;
        let description = match limits.last() {
            None => "None set. Type /autocompact in a chat to use a token limit instead of a percentage.".into(),
            Some(last) => format!(
                "{} set with /autocompact, most recently {}. They take priority over the percentage.",
                limits.len(),
                label(last.tokens)
            ),
        };
        let any = !limits.is_empty();
        settings::page_row(ui, "Token limits", &description, |ui| {
            if any
                && prompt_ui::button(ui, "Clear limits", prompt_ui::Button::Secondary, true)
                    .clicked()
            {
                self.prefs.settings.compact_limits.clear();
            }
        });
    }
}
