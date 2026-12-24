//! Composer completion is cursor-aware, keyboard-first and filename-only.
use super::*;
use egui::{
    text::{CCursor, CCursorRange},
    widgets::text_edit::TextEditState,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const LOCAL: &[(&str, &str)] = &[
    ("new", "Start a new chat"),
    ("btw", "Independent side chat; optional question draft"),
    (
        "main",
        "Return from a side chat to its originating conversation",
    ),
    ("model", "Choose model and thinking effort"),
    ("settings", "Open Pui settings"),
    (
        "hooks",
        "Open lifecycle hooks manager (PreToolUse, PostToolUse, Stop)",
    ),
    (
        "memory",
        "Open learned memories manager, or /memory <note> to save now",
    ),
    (
        "insights",
        "Open session analytics, spend, cache & friction dashboard",
    ),
    (
        "personas",
        "Manage and spawn custom agent personas (.claude/agents/*.md)",
    ),
    (
        "marketplace",
        "Browse and 1-click install MCP servers, skills, hooks & personas",
    ),
    (
        "factory",
        "Send this chat to Software Factory Intent Studio (or open Factory)",
    ),
    (
        "teleport",
        "Teleport this session + branch/diff to Cloud or a portable bundle",
    ),
    ("compact", "Compact context; optional instructions"),
    (
        "autocompact",
        "Set the token limit for auto-compacting (100k to 10m)",
    ),
    (
        "ultrareview",
        "Launch parallel multi-agent deep code review of current branch/changes",
    ),
    (
        "reload",
        "Reload resources in this chat; keeps history and draft",
    ),
    ("stop", "Stop the agent and clear waiting messages"),
    ("files", "Toggle workspace files"),
    ("browser", "Toggle Chromium browser"),
    ("terminal", "Toggle workspace terminal"),
    ("help", "Show composer help"),
];

#[derive(Clone, Debug, PartialEq)]
struct Token {
    start: usize,
    end: usize,
    query: String,
    file: bool,
    /// The /autocompact argument.
    value: bool,
}
fn token(text: &str, cursor: usize) -> Option<Token> {
    let cursor = text
        .char_indices()
        .nth(cursor)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let before = &text[..cursor];
    let start = before
        .rfind(char::is_whitespace)
        .map(|i| i + before[i..].chars().next().unwrap().len_utf8())
        .unwrap_or(0);
    let word = &before[start..];
    let file = word.starts_with('@');
    let value = !file && before[..start].trim_end() == autocompact::COMMAND;
    if !(file || value || start == 0 && word.starts_with('/')) {
        return None;
    }
    let end = text[cursor..]
        .find(char::is_whitespace)
        .map(|n| cursor + n)
        .unwrap_or(text.len());
    Some(Token {
        start,
        end,
        query: word[usize::from(!value)..].to_lowercase(),
        file,
        value,
    })
}
fn cursor(ctx: &egui::Context, text: &str) -> Option<usize> {
    let state = TextEditState::load(ctx, composer_text::widget_id(ctx, "composer"))?;
    let range = state.cursor.char_range()?;
    range.single().map(|c| c.index.min(text.chars().count()))
}
/// A plain path, quoted when it contains spaces.
fn path_reference(path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    if path.chars().any(char::is_whitespace) {
        format!("{} ", serde_json::to_string(path.as_ref()).unwrap())
    } else {
        format!("{path} ")
    }
}
#[derive(Clone)]
struct Choice {
    label: String,
    description: String,
    insert: String,
    agent: bool,
}
const ROW_HEIGHT: f32 = 26.0;

fn completion_row(
    ui: &mut egui::Ui,
    choice: &Choice,
    selected: bool,
    file: bool,
    value: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            5,
            if selected {
                colors.selection_bg
            } else {
                colors.hover
            },
        );
    }
    let mut content = rect.shrink2(egui::vec2(8.0, 0.0));
    if choice.agent {
        icons::draw(
            ui,
            egui::Rect::from_center_size(
                content.left_center() + egui::vec2(6.0, 0.0),
                Vec2::splat(13.0),
            ),
            Icon::Agents,
            colors.muted,
        );
        content.min.x += 19.0;
    }
    let description_left = content.left()
        + if value {
            70.0
        } else {
            content.width() * if choice.agent { 0.6 } else { 0.36 }
        };
    let show_description = value || (!file || choice.agent) && content.width() >= 320.0;
    let label_right = if show_description {
        description_left - 12.0
    } else {
        content.right()
    };
    let paint = |text: &str, left: f32, right: f32, font: FontId, color: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
        job.wrap.max_width = (right - left).max(0.0);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(left, content.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
    };
    paint(
        &choice.label,
        content.left(),
        label_right,
        if value {
            FontId::new(12.0, egui::FontFamily::Name("body-bold".into()))
        } else {
            FontId::proportional(12.0)
        },
        colors.text,
    );
    if show_description {
        paint(
            &choice.description,
            description_left,
            content.right(),
            FontId::proportional(if value { 12.0 } else { 11.0 }),
            if selected { colors.text } else { colors.muted },
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            &choice.label,
        )
    });
    response.on_hover_text(format!("{}\n{}", choice.label, choice.description))
}

type SearchResult = Result<(Vec<PathBuf>, bool), String>;
#[derive(Default)]
pub(super) struct View {
    token: Option<Token>,
    root: PathBuf,
    choices: Vec<Choice>,
    selected: usize,
    scroll_selection: bool,
    /// The selection was moved with the arrow keys.
    navigated: bool,
    dismissed: bool,
    rx: Option<Receiver<SearchResult>>,
    cancel: Arc<AtomicBool>,
    limited: bool,
    error: Option<String>,
    popup_rect: Option<egui::Rect>,
}
impl Drop for View {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl View {
    pub(super) fn dismiss(&mut self) {
        self.dismissed = true;
    }
    fn reset_search(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.rx = None;
        self.choices.clear();
        self.selected = 0;
        self.navigated = false;
        self.scroll_selection = true;
        self.limited = false;
        self.error = None;
        self.popup_rect = None;
        self.dismissed = false;
    }
}
impl Pui {
    pub(super) fn completion_active(&self, ctx: &egui::Context) -> bool {
        !self.completions.dismissed
            && ctx.memory(|m| m.has_focus(composer_text::widget_id(ctx, "composer")))
            && cursor(ctx, &self.draft)
                .and_then(|c| token(&self.draft, c))
                .is_some()
    }
    /// Called before TextEdit and history recall consume Up/Down/Enter/Escape.
    pub(super) fn completion_keys(&mut self, ctx: &egui::Context) {
        self.refresh_completions(ctx);
        if !self.completion_active(ctx) {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.completions.dismissed = true;
            return;
        }
        let count = self.completions.choices.len();
        for (key, down) in [(egui::Key::ArrowDown, true), (egui::Key::ArrowUp, false)] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) && count > 0 {
                self.completions.scroll_selection = true;
                self.completions.navigated = true;
                self.completions.selected = if down {
                    (self.completions.selected + 1) % count
                } else {
                    (self.completions.selected + count - 1) % count
                };
            }
        }
        if let Some(token) = self.completions.token.as_ref().filter(|t| t.value) {
            // Enter submits: with the highlighted value if one was picked or
            // partly typed, otherwise as typed (no value opens the card).
            let complete = self.completions.navigated
                || !token.query.is_empty() && autocompact::parse(&token.query).is_err();
            let tab = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
            let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
            if count > 0 && (tab || enter && complete) {
                self.accept_completion(ctx, self.completions.selected);
            }
            return;
        }
        if count > 0
            && ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
            })
        {
            self.accept_completion(ctx, self.completions.selected);
        }
    }
    fn refresh_completions(&mut self, ctx: &egui::Context) {
        // Keep candidates alive between pointer-down and pointer-up: clicking a
        // popup row temporarily moves focus away from the TextEdit.
        let popup_pointer = self.completions.popup_rect.is_some_and(|rect| {
            ctx.input(|i| i.pointer.interact_pos().is_some_and(|p| rect.contains(p)))
        });
        if !ctx.memory(|m| m.has_focus(composer_text::widget_id(ctx, "composer"))) && popup_pointer
        {
            return;
        }
        let current = if ctx.memory(|m| m.has_focus(composer_text::widget_id(ctx, "composer"))) {
            cursor(ctx, &self.draft).and_then(|c| token(&self.draft, c))
        } else {
            None
        };
        if self.completions.token != current || self.completions.root != self.prefs.cwd {
            self.completions.reset_search();
            self.completions.token = current;
            self.completions.root = self.prefs.cwd.clone();
            if let Some(t) = &self.completions.token {
                if t.file {
                    self.completions.choices = self
                        .tag_candidates(&t.query)
                        .into_iter()
                        .map(|(id, name, description)| Choice {
                            insert: format!("{} ", mentions::tag(&name, &id)),
                            label: name,
                            description,
                            agent: true,
                        })
                        .collect();
                    let root = self.prefs.cwd.clone();
                    let query = t.query.clone();
                    let cancel = self.completions.cancel.clone();
                    let ctx = ctx.clone();
                    let (tx, rx) = mpsc::channel();
                    self.completions.rx = Some(rx);
                    std::thread::spawn(move || {
                        let result = files::mention_paths(&root, &query, &cancel);
                        let _ = tx.send(result);
                        ctx.request_repaint();
                    });
                } else if t.value {
                    self.completions.choices = autocompact::PRESETS
                        .iter()
                        .map(|(tokens, description, _)| (autocompact::label(*tokens), description))
                        .filter(|(label, _)| label.starts_with(&t.query))
                        .map(|(label, description)| Choice {
                            insert: format!("{label} "),
                            label,
                            description: (*description).into(),
                            agent: false,
                        })
                        .collect();
                    let recommended = autocompact::label(autocompact::RECOMMENDED);
                    self.completions.selected = self
                        .completions
                        .choices
                        .iter()
                        .position(|c| c.label == recommended)
                        .unwrap_or(0);
                }
            }
        }
        let Some(t) = self.completions.token.clone() else {
            return;
        };
        if t.value {
            return;
        }
        if !t.file {
            self.completions.choices = LOCAL
                .iter()
                .map(|(name, description)| Choice {
                    label: format!("/{name}"),
                    description: (*description).into(),
                    insert: format!("/{name} "),
                    agent: false,
                })
                .chain(
                    self.state
                        .commands
                        .iter()
                        .filter(|c| {
                            !c.name.starts_with("pui-")
                                && !LOCAL.iter().any(|(name, _)| *name == c.name)
                        })
                        .map(|c| Choice {
                            label: format!("/{}", c.name),
                            description: c.description.clone().unwrap_or_default(),
                            insert: format!("/{} ", c.name),
                            agent: false,
                        }),
                )
                .filter(|c| c.label[1..].to_lowercase().contains(&t.query))
                .collect();
        } else if let Some(result) = self.completions.rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.completions.rx = None;
            match result {
                Ok((paths, limited)) => {
                    self.completions.limited = limited;
                    // Chats stay first; file results arrive after them.
                    self.completions
                        .choices
                        .extend(paths.into_iter().map(|path| {
                            let label = path
                                .strip_prefix(&self.prefs.cwd)
                                .unwrap_or(&path)
                                .display()
                                .to_string();
                            Choice {
                                label,
                                description: "Workspace file reference".into(),
                                insert: path_reference(&path),
                                agent: false,
                            }
                        }));
                }
                Err(error) => self.completions.error = Some(error),
            }
        }
        self.completions.selected = self
            .completions
            .selected
            .min(self.completions.choices.len().saturating_sub(1));
    }
    fn accept_completion(&mut self, ctx: &egui::Context, index: usize) {
        let Some(t) = self.completions.token.clone() else {
            return;
        };
        let Some(choice) = self.completions.choices.get(index) else {
            return;
        };
        let insert = choice.insert.clone();
        let end = self.draft[..t.start].chars().count() + insert.chars().count();
        self.context_chips.clear();
        self.draft.replace_range(t.start..t.end, &insert);
        let id = composer_text::widget_id(ctx, "composer");
        let mut state = TextEditState::load(ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(end))));
        state.store(ctx, id);
        self.completions.dismissed = true;
        self.focus_composer = true;
    }
    /// Inserts at the last cursor position (or the end), as a separate word.
    fn insert_word(&mut self, ctx: &egui::Context, word: &str) {
        let id = composer_text::widget_id(ctx, "composer");
        let at = TextEditState::load(ctx, id)
            .and_then(|state| state.cursor.char_range())
            .map_or(usize::MAX, |range| range.primary.index);
        let at = self
            .draft
            .char_indices()
            .nth(at)
            .map_or(self.draft.len(), |(byte, _)| byte);
        let (before, after) = self.draft.split_at(at);
        let space = |needed| if needed { " " } else { "" };
        let word = format!(
            "{}{word}",
            space(
                before
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_whitespace())
            )
        );
        let tail =
            space(!word.ends_with(' ') && after.chars().next().is_some_and(|c| !c.is_whitespace()));
        let end = before.chars().count() + word.chars().count();
        self.draft = format!("{before}{word}{tail}{after}");
        self.place_cursor(ctx, end);
    }
    fn place_cursor(&mut self, ctx: &egui::Context, at: usize) {
        let id = composer_text::widget_id(ctx, "composer");
        let mut state = TextEditState::load(ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(at))));
        state.store(ctx, id);
        self.focus_composer = true;
    }
    pub(super) fn insert_path(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        self.insert_word(ctx, &path_reference(path));
    }
    /// (name, description) of every command the composer accepts now.
    pub(super) fn slash_commands(&self) -> Vec<(String, String)> {
        LOCAL
            .iter()
            .map(|(name, description)| ((*name).to_owned(), (*description).to_owned()))
            .chain(
                self.state
                    .commands
                    .iter()
                    .filter(|c| {
                        !c.name.starts_with("pui-")
                            && !LOCAL.iter().any(|(name, _)| *name == c.name)
                    })
                    .map(|c| (c.name.clone(), c.description.clone().unwrap_or_default())),
            )
            .collect()
    }
    /// Puts `/name` in the composer without sending; a draft becomes its argument.
    pub(super) fn insert_command(&mut self, ctx: &egui::Context, name: &str) {
        let draft = self.draft.trim_start();
        let argument = if draft.starts_with('/') {
            draft
                .split_once(char::is_whitespace)
                .map_or("", |(_, rest)| rest.trim_start())
        } else {
            draft
        };
        self.draft = format!("/{name} {argument}");
        self.context_chips.clear();
        self.place_cursor(ctx, self.draft.chars().count());
        self.completions.token = None;
        self.completions.dismissed = true;
    }
    /// Opens the same suggestions as typing `/` or `@`, keeping the draft.
    pub(super) fn start_completion(&mut self, ctx: &egui::Context, trigger: char) {
        if trigger == '@' {
            self.insert_word(ctx, "@");
        } else {
            // Commands are only recognized at the start; the draft becomes the argument.
            if !self.draft.starts_with('/') {
                let gap = if self.draft.is_empty() { "" } else { " " };
                self.draft = format!("/{gap}{}", self.draft.trim_start());
            }
            self.place_cursor(ctx, 1);
        }
        self.completions.token = None;
        self.completions.dismissed = false;
    }
    pub(super) fn completion_popup(
        &mut self,
        ctx: &egui::Context,
        anchor: egui::Rect,
        layer: egui::LayerId,
    ) {
        self.refresh_completions(ctx);
        let pointer_in_popup = self.completions.popup_rect.is_some_and(|rect| {
            ctx.input(|i| i.pointer.interact_pos().is_some_and(|p| rect.contains(p)))
        });
        if self.completions.dismissed || (!self.completion_active(ctx) && !pointer_in_popup) {
            return;
        }
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                composer_text::widget_id(ctx, "composer"),
                egui::EventFilter {
                    tab: true,
                    escape: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                },
            )
        });
        let file = self.completions.token.as_ref().is_some_and(|t| t.file);
        let value = self
            .completions
            .token
            .as_ref()
            .filter(|t| t.value)
            .map(|t| t.query.clone());
        let width = anchor
            .width()
            .clamp(
                180.0,
                if value.is_some() {
                    620.0
                } else if file {
                    480.0
                } else {
                    440.0
                },
            )
            .min((ctx.screen_rect().width() - 16.0).max(0.0));
        let mut chosen = None;
        let mut reload = false;
        let mut open = true;
        let popup = egui::Popup::new(
            composer_text::widget_id(ctx, "composer-completions"),
            ctx.clone(),
            anchor,
            layer,
        )
        .open_bool(&mut open)
        .align(egui::emath::RectAlign::TOP_START)
        .align_alternatives(&[])
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(width)
        .frame(prompt_ui::popup(ctx).inner_margin(6))
        .gap(6.0)
        .show(|ui| {
            theme::menu_controls(ui);
            ui.set_width((width - 14.0).max(0.0));
            if self.completions.rx.is_some() {
                ui.label(theme::small(ui, "Finding workspace files…"));
            }
            if let Some(error) = &self.completions.error {
                ui.label(theme::small(ui, error));
            }
            if self.completions.choices.is_empty() && self.completions.rx.is_none() {
                let text = match value.as_deref().map(autocompact::parse) {
                    Some(Ok(tokens)) => {
                        format!("Press Enter to use {}", autocompact::label(tokens))
                    }
                    Some(Err(error)) => error.into(),
                    None => "No matches".into(),
                };
                ui.label(theme::small(ui, text));
            }
            egui::ScrollArea::vertical()
                .id_salt("composer-completion-results")
                .max_height((anchor.top() - 80.0).clamp(ROW_HEIGHT, 222.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (index, choice) in self.completions.choices.iter().enumerate() {
                        let selected = index == self.completions.selected;
                        let response = completion_row(ui, choice, selected, file, value.is_some());
                        if selected && self.completions.scroll_selection {
                            response.scroll_to_me(Some(Align::Center));
                        }
                        if response.clicked() {
                            chosen = Some(index);
                        }
                    }
                });
            if self.completions.limited {
                ui.label(theme::small(
                    ui,
                    "Search limited · type a more specific path",
                ));
            }
            if value.is_some() {
                return;
            }
            ui.separator();
            ui.horizontal(|ui| {
                let show_reload = !file
                    && self
                        .completions
                        .token
                        .as_ref()
                        .is_some_and(|t| t.query.starts_with("ski"));
                let hint = "↑↓ select · Tab / Enter insert · Esc dismiss";
                let hint_width =
                    (ui.available_width() - if show_reload { 153.0 } else { 0.0 }).max(0.0);
                ui.add_sized(
                    egui::vec2(hint_width, 22.0),
                    egui::Label::new(theme::small(ui, hint)).truncate(),
                );
                if show_reload {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if prompt_ui::text_link(
                            ui,
                            "Reload chat resources",
                            Icon::Refresh,
                            !self.resource_reload.pending(),
                        )
                        .on_hover_text(hint)
                        .clicked()
                        {
                            reload = true;
                        }
                    });
                }
            });
        });
        self.completions.popup_rect = popup.map(|p| p.response.rect);
        self.completions.scroll_selection = false;
        if let Some(index) = chosen {
            self.accept_completion(ctx, index);
        }
        if !open {
            self.completions.dismissed = true;
        }
        if reload {
            self.request_resource_reload();
        }
    }
    /// TUI built-ins do not execute over RPC. Handle supported equivalents here;
    /// leave extension commands, prompt templates and skills to Pi.
    pub(super) fn submit_command(&mut self) -> bool {
        let text = self.draft.trim();
        let Some(command) = text.strip_prefix('/') else {
            return false;
        };
        let (name, args) = command
            .split_once(char::is_whitespace)
            .unwrap_or((command, ""));
        if name.is_empty() || name.contains('/') {
            return false;
        }
        let args = args.trim().to_owned();
        if self.side_chat.rendering && matches!(name, "new" | "main" | "btw" | "reload") {
            self.state.notice = Some("Expand this side chat before starting/navigating conversations or reloading resources. Your draft was kept.".into());
            return true;
        }
        if name == "reload" {
            if !args.is_empty() {
                self.state.error =
                    Some("/reload does not take arguments. Your draft was kept.".into());
            } else {
                self.request_resource_reload();
            }
            return true;
        }
        if !LOCAL.iter().any(|(n, _)| *n == name) {
            if self.state.commands.iter().any(|c| c.name == name) || name.starts_with("pui-") {
                return false;
            }
            self.state.error = Some(format!(
                "Unknown or unavailable command /{name}. Type / to see supported commands; terminal-only Pi commands require the Pi CLI."
            ));
            return true;
        }
        if !self.draft_images.is_empty() {
            self.state.error = Some(
                "Remove attachments before running a Pui command. Your draft was kept.".into(),
            );
            return true;
        }
        if matches!(name, "new" | "compact")
            && (!self.state.ready()
                || self.loading_chat
                || self.history_pending.is_some()
                || self.restoring_code())
        {
            self.state.error = Some("Wait for the current operation to finish before running this command. Your draft was kept.".into());
            return true;
        }
        if name == "btw" {
            self.start_docked_side_chat(&args);
            return true;
        }
        if name == "autocompact" {
            self.open_autocompact(&args);
            return true;
        }
        if name == "ultrareview" {
            self.submit_ultrareview(&args);
            return true;
        }
        if !matches!(name, "compact" | "memory") && !args.is_empty() {
            self.state.error = Some(format!(
                "/{name} does not take arguments. Your draft was kept."
            ));
            return true;
        }
        if name == "main" {
            self.return_side_chat();
            return true;
        }
        let name = name.to_owned();
        if name == "compact" && (!self.connected || self.demo || !self.ultracode_ready) {
            self.state.error = Some("Connect to Pi before compacting. Your draft was kept.".into());
            return true;
        }
        self.context_chips.clear();
        self.draft.clear();
        self.recall = Default::default();
        self.completions = Default::default();
        match name.as_str() {
            "new" => self.new_session(),
            "model" => {
                self.effort_picker_open = false;
                self.model_picker_open = true;
                self.model_picker_focus = true;
                self.model_query.clear();
            }
            "settings" => self.settings_open = true,
            "hooks" => {
                self.settings_view.select("Hooks");
                self.settings_open = true;
            }
            "memory" => {
                if args.trim().is_empty() {
                    self.settings_view.select("Memory");
                    self.settings_open = true;
                } else {
                    let cwd = self.prefs.cwd.clone();
                    let sf = self.state.session_file.clone();
                    let added = self.power_tools.memory.add_memory(
                        args.trim(),
                        crate::memory::MemoryKind::Preference,
                        crate::memory::MemoryScope::Repo(cwd),
                        false,
                        sf,
                    );
                    if added.is_some() {
                        self.power_tools.persist_memory();
                        self.state.notice =
                            Some(format!("Saved to Pui Memory: \"{}\"", args.trim()));
                    } else {
                        self.state.notice = Some("That memory is already saved.".into());
                    }
                }
            }
            "insights" => {
                self.settings_view.select("Insights");
                self.settings_open = true;
                self.refresh_insights();
            }
            "personas" => {
                self.power_tools.refresh_profiles(&self.prefs.cwd);
                self.settings_view.select("Personas");
                self.settings_open = true;
            }
            "marketplace" => {
                self.settings_view.select("Marketplace");
                self.settings_open = true;
            }
            "factory" => {
                if self.state.messages.is_empty() {
                    self.open_factory();
                } else {
                    let title = self
                        .state
                        .chat_title()
                        .unwrap_or_else(|| self.state.session_name.clone());
                    let title = if title.trim().is_empty() {
                        "Chat intent".into()
                    } else {
                        title
                    };
                    let cwd = self.prefs.cwd.clone();
                    let path = self.state.session_file.as_ref().map(PathBuf::from);
                    let agent_id =
                        (!self.agents.active.is_empty()).then(|| self.agents.active.clone());
                    self.send_session_to_factory(title, cwd, path, agent_id);
                }
            }
            "teleport" => self.open_teleport_modal(),
            "compact" => self.send(json!({"type":"compact","customInstructions":args})),
            "stop" => self.stop(),
            "files" => {
                self.diff_rx = None;
                self.files.toggle(&self.ctx, &self.prefs.cwd);
                self.inspector_panel = false;
            }
            "browser" => {
                self.diff_rx = None;
                self.files.toggle_browser(&self.ctx, &self.prefs.cwd);
                self.inspector_panel = false;
            }
            "terminal" => self.terminals.toggle(&self.ctx, &self.prefs.cwd, self.demo),
            "help" => {
                self.diagnostics_open = true;
                self.state.notice = Some("Use / for Pui actions, Pi extension commands, prompts and skills. Use @ to reference workspace files. Attach any file with + or drag/drop; images can also be pasted. Enter/Tab inserts a completion; Enter again sends. Terminal-only commands such as /login require the Pi CLI.".into());
            }
            _ => unreachable!(),
        }
        true
    }
}

#[cfg(test)]
mod tests;
