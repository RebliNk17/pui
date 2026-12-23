//! Claude Code-style inline ghost-text auto-complete for the composer.
//! Purely local and zero-latency (history, wrap-up prompts, workspace files,
//! assistant identifiers, and common development continuations), gated by
//! `Settings::text_autocomplete` in Settings → General.
use super::*;

#[derive(Default)]
pub(super) struct TextAutocomplete {
    /// Exact draft string for which the user pressed Escape to dismiss the ghost text.
    dismissed_for: Option<String>,
}

impl TextAutocomplete {
    pub fn clear_dismissed_if_changed(&mut self, draft: &str) {
        if self.dismissed_for.as_deref() != Some(draft) {
            self.dismissed_for = None;
        }
    }
}

const PHRASE_CONTINUATIONS: &[(&str, &str)] = &[
    ("run the ", "full test suite"),
    ("run ", "the tests"),
    ("push to ", "master, only your changes"),
    ("push ", "to master"),
    ("commit and ", "push to master"),
    ("commit ", "these changes"),
    ("fix the ", "bug in "),
    ("fix ", "the failing tests"),
    ("explain how ", "this works end to end"),
    ("explain ", "how this works"),
    ("review ", "the current changes"),
    ("write tests ", "for the new changes"),
    ("add unit tests ", "for this feature"),
    ("check why ", "this is failing"),
    ("let's ", "implement this"),
    ("lets ", "implement this"),
    (
        "create ",
        "a new build and install it in /Applications/Pui.app",
    ),
    ("build and ", "install in /Applications/Pui.app"),
];

fn extract_recent_backtick_tokens(messages: &[Message]) -> Vec<String> {
    let mut out = Vec::new();
    for msg in messages.iter().rev().take(6) {
        if msg.role != "assistant" {
            continue;
        }
        let mut rest = msg.text.as_str();
        while let Some(open) = rest.find('`') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('`') else {
                break;
            };
            let token = after[..close].trim();
            if token.len() >= 4
                && token.len() <= 72
                && !token.contains(['\n', '\r', ' '])
                && !out.iter().any(|existing| existing == token)
            {
                out.push(token.to_owned());
                if out.len() >= 24 {
                    return out;
                }
            }
            rest = &after[close + 1..];
        }
    }
    out
}

fn first_line_bounded(suffix: &str, max_chars: usize) -> Option<String> {
    let line = suffix.lines().next().unwrap_or("").trim_end();
    if line.is_empty() {
        return None;
    }
    let clipped: String = line.chars().take(max_chars).collect();
    (!clipped.trim().is_empty()).then_some(clipped)
}

/// Pure suggestion engine: given `draft` (cursor at end) and contextual sources,
/// returns the ghost continuation suffix to append if accepted.
pub(super) fn suggest_continuation(
    draft: &str,
    past_user_prompts: &[&str],
    changed_files: &[&str],
    recent_tokens: &[String],
    branch: &str,
) -> Option<String> {
    if draft.is_empty() || draft.starts_with('/') || draft.ends_with('\n') {
        return None;
    }
    let current_line = draft.rsplit('\n').next().unwrap_or(draft);
    if current_line.chars().count() < 2 || current_line.chars().count() > 160 {
        return None;
    }
    // Do not compete with @file mention trigger.
    if current_line
        .split_whitespace()
        .last()
        .is_some_and(|w| w.starts_with('@'))
    {
        return None;
    }

    let lower_line = current_line.to_lowercase();

    // 1. Exact case-insensitive prefix match against recent user prompts (most recent first).
    if draft == current_line && current_line.chars().count() >= 3 {
        for prompt in past_user_prompts.iter().rev() {
            let clean = prompt.trim();
            if clean.len() > current_line.len() && clean.to_lowercase().starts_with(&lower_line) {
                let byte_offset: usize = clean
                    .chars()
                    .take(current_line.chars().count())
                    .map(char::len_utf8)
                    .sum();
                if let Some(rest) = clean.get(byte_offset..)
                    && let Some(bounded) = first_line_bounded(rest, 90)
                {
                    return Some(bounded);
                }
            }
        }
    }

    // 2. Contextual file-target phrases when draft ends with a file-oriented verb + space.
    if let Some(top_file) = changed_files.first().copied().filter(|f| !f.is_empty()) {
        for trigger in [
            "in ",
            "update ",
            "refactor ",
            "check ",
            "open ",
            "tests for ",
            "fix the bug in ",
        ] {
            if lower_line.ends_with(trigger) && lower_line.len() >= 5 {
                return Some(top_file.to_owned());
            }
        }
    }

    // 3. Trailing partial token (>= 3 chars) matching changed workspace files, branch, or recent backticked identifiers.
    if !current_line.ends_with(char::is_whitespace) {
        let last_word = current_line
            .rsplit(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '"' | '\'' | '`'))
            .next()
            .unwrap_or("");
        if last_word.chars().count() >= 3 {
            let lw_lower = last_word.to_lowercase();
            for path in changed_files {
                let candidates = [
                    *path,
                    std::path::Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(""),
                ];
                for cand in candidates {
                    if cand.len() > last_word.len() && cand.to_lowercase().starts_with(&lw_lower) {
                        let skip: usize = cand
                            .chars()
                            .take(last_word.chars().count())
                            .map(char::len_utf8)
                            .sum();
                        if let Some(suffix) = cand.get(skip..)
                            && !suffix.is_empty()
                        {
                            return Some(suffix.to_owned());
                        }
                    }
                }
            }
            if !branch.is_empty()
                && branch.len() > last_word.len()
                && branch.to_lowercase().starts_with(&lw_lower)
            {
                let skip: usize = branch
                    .chars()
                    .take(last_word.chars().count())
                    .map(char::len_utf8)
                    .sum();
                if let Some(suffix) = branch.get(skip..)
                    && !suffix.is_empty()
                {
                    return Some(suffix.to_owned());
                }
            }
            for tok in recent_tokens {
                if tok.len() > last_word.len() && tok.to_lowercase().starts_with(&lw_lower) {
                    let skip: usize = tok
                        .chars()
                        .take(last_word.chars().count())
                        .map(char::len_utf8)
                        .sum();
                    if let Some(suffix) = tok.get(skip..)
                        && !suffix.is_empty()
                    {
                        return Some(suffix.to_owned());
                    }
                }
            }
        }
    }

    // 4. Common development phrase continuations (both exact phrase prefix and mid-phrase prefix).
    for &(prefix, continuation) in PHRASE_CONTINUATIONS {
        let full = format!("{prefix}{continuation}");
        if full.len() > current_line.len() && full.starts_with(&lower_line) {
            let skip: usize = full
                .chars()
                .take(current_line.chars().count())
                .map(char::len_utf8)
                .sum();
            if let Some(suffix) = full.get(skip..)
                && !suffix.is_empty()
            {
                return Some(suffix.to_owned());
            }
        }
    }

    None
}

/// Extract the next word chunk (including any leading spaces and word characters)
/// for partial `Alt+Right` acceptance.
pub(super) fn next_word_chunk(suggestion: &str) -> &str {
    let mut idx = 0;
    let mut saw_non_space = false;
    for (byte_pos, ch) in suggestion.char_indices() {
        if ch.is_whitespace() {
            if saw_non_space {
                return &suggestion[..byte_pos];
            }
        } else {
            saw_non_space = true;
        }
        idx = byte_pos + ch.len_utf8();
    }
    &suggestion[..idx]
}

impl Pui {
    pub(super) fn active_ghost_suggestion(&mut self, ctx: &egui::Context) -> Option<String> {
        if !self.prefs.settings.text_autocomplete
            || self.draft.is_empty()
            || self.completion_active(ctx)
            || autocompact::awaiting_value(&self.draft)
            || self.attention.open
            || self.model_picker_open
            || self.effort_picker_open
        {
            return None;
        }
        self.text_autocomplete
            .clear_dismissed_if_changed(&self.draft);
        if self.text_autocomplete.dismissed_for.as_deref() == Some(self.draft.as_str()) {
            return None;
        }

        let id = composer_text::widget_id(ctx, "composer");
        if !ctx.memory(|m| m.has_focus(id)) {
            return None;
        }
        let char_len = self.draft.chars().count();
        if let Some(state) = egui::TextEdit::load_state(ctx, id)
            && let Some(range) = state.cursor.char_range()
            && (range.primary != range.secondary || range.primary.index != char_len)
        {
            return None;
        }

        let past_prompts: Vec<&str> = self
            .state
            .messages
            .iter()
            .filter(|m| m.role == "user" && !crate::transcript::is_host_completion_message(&m.text))
            .map(crate::transcript::user_display_text)
            .collect();
        let mut changed_files: Vec<&str> = self.outputs.iter().map(|f| f.path.as_str()).collect();
        for f in &self.workspace.files {
            if !changed_files.contains(&f.path.as_str()) {
                changed_files.push(f.path.as_str());
            }
        }
        let recent_tokens = extract_recent_backtick_tokens(&self.state.messages);
        suggest_continuation(
            &self.draft,
            &past_prompts,
            &changed_files,
            &recent_tokens,
            &self.workspace.branch,
        )
    }

    /// Handle `Tab`, `Right`, `Alt+Right`, and `Escape` when an inline ghost suggestion is active.
    /// Returns `true` if a ghost suggestion is currently active (so `TextEdit` locks `Tab` focus).
    pub(super) fn handle_text_autocomplete_keys(&mut self, ctx: &egui::Context) -> bool {
        let Some(suggestion) = self.active_ghost_suggestion(ctx) else {
            return false;
        };

        let mut accept: Option<String> = None;
        let mut dismiss = false;
        ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
            {
                accept = Some(suggestion.clone());
            } else if i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowRight) {
                accept = Some(next_word_chunk(&suggestion).to_owned());
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                dismiss = true;
            }
        });

        if dismiss {
            self.text_autocomplete.dismissed_for = Some(self.draft.clone());
            return false;
        }

        if let Some(chunk) = accept
            && !chunk.is_empty()
        {
            self.draft.push_str(&chunk);
            self.text_autocomplete.dismissed_for = None;
            let id = composer_text::widget_id(ctx, "composer");
            if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
                let end = egui::text::CCursor::new(self.draft.chars().count());
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(end)));
                state.store(ctx, id);
            }
            return self.active_ghost_suggestion(ctx).is_some();
        }

        true
    }

    /// Paint the dimmed ghost continuation + subtle `Tab` pill directly after the caret.
    pub(super) fn paint_text_autocomplete(
        &mut self,
        ui: &egui::Ui,
        output: &egui::widgets::text_edit::TextEditOutput,
    ) {
        let ctx = ui.ctx();
        let Some(suggestion) = self.active_ghost_suggestion(ctx) else {
            return;
        };
        let composer_id = composer_text::widget_id(ctx, "composer");
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                composer_id,
                egui::EventFilter {
                    tab: true,
                    escape: true,
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
        let char_len = self.draft.chars().count();
        let caret = output
            .galley
            .pos_from_cursor(egui::text::CCursor::new(char_len))
            .translate(output.galley_pos.to_vec2());
        let clip = output.text_clip_rect.intersect(ui.clip_rect());
        let avail_w = (output.text_clip_rect.right() - caret.left() - 6.0).max(0.0);
        if avail_w < 28.0 {
            return;
        }

        let colors = theme::palette(ctx);
        let painter = ui.painter().with_clip_rect(clip);
        let tab_galley =
            painter.layout_no_wrap("Tab".into(), FontId::proportional(9.5), colors.muted);
        let tab_w = tab_galley.size().x + 9.0;
        let show_tab_badge = avail_w > tab_w + 48.0;
        let text_budget = if show_tab_badge {
            (avail_w - tab_w - 8.0).max(20.0)
        } else {
            avail_w
        };

        let mut job = egui::text::LayoutJob::simple_singleline(
            suggestion,
            FontId::proportional(14.0),
            colors.dim,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_budget);
        let ghost_galley = painter.layout_job(job);
        let ghost_pos = egui::pos2(caret.left(), caret.center().y - ghost_galley.size().y * 0.5);
        let ghost_w = ghost_galley.size().x;
        painter.galley(ghost_pos, ghost_galley, colors.dim);

        if show_tab_badge {
            let badge_rect = egui::Rect::from_min_size(
                egui::pos2(ghost_pos.x + ghost_w + 6.0, caret.center().y - 8.0),
                egui::vec2(tab_w, 16.0),
            );
            painter.rect(
                badge_rect,
                4,
                colors.surface,
                Stroke::new(1.0, colors.border),
                egui::StrokeKind::Inside,
            );
            painter.galley(
                badge_rect.center() - tab_galley.size() * 0.5,
                tab_galley,
                colors.muted,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_from_history_changed_files_tokens_and_phrases_and_chunks_words() {
        let history = ["push to master, only your changes", "run cargo clippy"];
        let files = ["src/inspector.rs", "src/markdown.rs"];
        let tokens = vec!["TextAutocomplete".to_owned(), "context_ring".to_owned()];

        assert_eq!(
            suggest_continuation("push to ", &history, &files, &tokens, "main").as_deref(),
            Some("master, only your changes")
        );
        assert_eq!(
            suggest_continuation("fix the bug in ", &[], &files, &tokens, "main").as_deref(),
            Some("src/inspector.rs")
        );
        assert_eq!(
            suggest_continuation("check context_r", &[], &files, &tokens, "main").as_deref(),
            Some("ing")
        );
        assert_eq!(
            suggest_continuation("explain how ", &[], &[], &[], "main").as_deref(),
            Some("this works end to end")
        );
        // Never triggers on slash commands or @mentions.
        assert!(suggest_continuation("/ul", &history, &files, &tokens, "main").is_none());
        assert!(suggest_continuation("look at @src", &history, &files, &tokens, "main").is_none());

        assert_eq!(next_word_chunk("master, only your changes"), "master,");
        assert_eq!(next_word_chunk(" the tests"), " the");
    }

    #[test]
    fn tab_accepts_escape_dismisses_and_settings_flag_disables_autocomplete() {
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        assert!(app.prefs.settings.text_autocomplete);

        app.draft = "run ".into();
        let composer_id = composer_text::widget_id(&ctx, "composer");
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                ..Default::default()
            },
            |ctx| {
                app.conversation(ctx);
                ctx.memory_mut(|m| m.request_focus(composer_id));
            },
        );
        // Place cursor at end of "run " and render one focused frame so EventFilter arms.
        if let Some(mut st) = egui::TextEdit::load_state(&ctx, composer_id) {
            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(app.draft.chars().count()),
            )));
            st.store(&ctx, composer_id);
        }
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                ..Default::default()
            },
            |ctx| {
                app.conversation(ctx);
            },
        );
        assert_eq!(
            app.active_ghost_suggestion(&ctx).as_deref(),
            Some("the full test suite")
        );

        // Escape dismisses without clearing draft.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: Some(egui::Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                app.conversation(ctx);
            },
        );
        assert_eq!(app.draft, "run ");
        assert!(app.active_ghost_suggestion(&ctx).is_none());

        // Typing a new character re-enables suggestions; settle 1 frame then Tab accepts full continuation.
        app.draft = "run t".into();
        if let Some(mut st) = egui::TextEdit::load_state(&ctx, composer_id) {
            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(app.draft.chars().count()),
            )));
            st.store(&ctx, composer_id);
        }
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                ..Default::default()
            },
            |ctx| {
                app.conversation(ctx);
            },
        );
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: Some(egui::Key::Tab),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                app.conversation(ctx);
            },
        );
        assert_eq!(app.draft, "run the full test suite");

        // Turning off Settings -> Inline text auto-complete suppresses suggestions.
        app.prefs.settings.text_autocomplete = false;
        app.draft = "push ".into();
        assert!(app.active_ghost_suggestion(&ctx).is_none());
    }
}
