//! Explicit context actions append bounded excerpts to the draft, never directly to Pi.
use super::*;
pub(in crate::app) mod browser;
mod chips;
mod diff;
mod file_blocks;
pub(super) use chips::{Draft, SavedCard};
pub(crate) use file_blocks::offer as offer_file_block;
pub(super) use file_blocks::show as show_file_blocks;
mod rendered;
mod source;
pub(super) use diff::{demo as demo_diff, offer as offer_diff_selection};
pub(super) use rendered::demo as demo_rendered;
pub(crate) use rendered::offer as offer_rendered_selection;
pub(in crate::app) use source::console_menu as offer_console_selection;
pub(super) use source::{demo as demo_source, offer as offer_source_selection};

pub(super) fn clear_source(ctx: &egui::Context) {
    source::clear(ctx);
    file_blocks::clear(ctx);
    browser::clear(ctx);
    ctx.data_mut(|data| {
        data.remove::<Snippet>(egui::Id::new("pui-context-capture"));
        data.remove::<(PathBuf, String)>(egui::Id::new("pui-review-capture-owner"));
    });
}

pub(super) fn inputs(ctx: &egui::Context) {
    file_blocks::inputs(ctx);
    source::inputs(ctx);
}

pub(in crate::app) struct ParkedCapture {
    snippet: Option<Snippet>,
    owner: Option<(PathBuf, String)>,
}
pub(in crate::app) fn park_capture(ctx: &egui::Context) -> ParkedCapture {
    ctx.data_mut(|data| ParkedCapture {
        snippet: data.remove_temp(egui::Id::new("pui-context-capture")),
        owner: data.remove_temp(egui::Id::new("pui-review-capture-owner")),
    })
}
pub(in crate::app) fn restore_capture(ctx: &egui::Context, capture: ParkedCapture) {
    ctx.data_mut(|data| {
        if let Some(snippet) = capture.snippet {
            data.insert_temp(egui::Id::new("pui-context-capture"), snippet);
        }
        if let Some(owner) = capture.owner {
            data.insert_temp(egui::Id::new("pui-review-capture-owner"), owner);
        }
    });
}

#[derive(Clone, Default)]
struct Snippet {
    label: String,
    text: String,
    /// Optional question typed in the quote popover, placed after the quote.
    ask: Option<Ask>,
}

#[derive(Clone, Default)]
pub(super) struct Ask {
    pub question: String,
    /// Send immediately (only when the draft was otherwise empty).
    pub send: bool,
}
const MAX_BYTES: usize = 24 * 1024;

/// Bind file-render captures to the exact chat before any later conversation input.
pub(in crate::app) fn bind_file_owner(ctx: &egui::Context, root: &std::path::Path, session: &str) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new("pui-file-capture-owner"),
            (root.to_path_buf(), session.to_owned(), pass),
        )
    });
}
pub(in crate::app) fn queue_file_selection(ctx: &egui::Context, label: &str, source: &str) -> bool {
    let pass = ctx.cumulative_pass_nr();
    let owner = ctx.data(|data| {
        data.get_temp::<(PathBuf, String, u64)>(egui::Id::new("pui-file-capture-owner"))
    });
    let Some((root, session, _)) = owner.filter(|(_, _, bound)| *bound == pass) else {
        return false;
    };
    queue_review(ctx, &root, &session, label, source);
    true
}
pub(crate) fn queue(ctx: &egui::Context, label: &str, source: &str) {
    queue_parts(ctx, label, std::iter::once(source));
}

/// Queue a quote with an optional follow-up question from the quote popover.
pub(super) fn queue_ask(ctx: &egui::Context, label: &str, source: &str, ask: Option<Ask>) {
    queue(ctx, label, source);
    if let Some(ask) = ask.filter(|a| !a.question.is_empty()) {
        ctx.data_mut(|data| {
            let id = egui::Id::new("pui-context-capture");
            if let Some(mut snippet) = data.get_temp::<Snippet>(id) {
                snippet.ask = Some(Ask {
                    question: ask
                        .question
                        .chars()
                        .filter(|c| *c != '\r')
                        .take(4000)
                        .collect(),
                    send: ask.send,
                });
                data.insert_temp(id, snippet);
            }
        });
    }
}

pub(in crate::app) fn append_card_to_draft(
    chips: &mut Draft,
    draft: &str,
    label: &str,
    source: &str,
) -> Result<(), &'static str> {
    chips.append(
        draft,
        Snippet {
            label: label
                .chars()
                .filter(|c| !c.is_control())
                .take(512)
                .collect(),
            text: source.to_owned(),
            ask: None,
        },
    )
}

pub(in crate::app) fn append_question_to_draft(
    chips: &mut Draft,
    draft: &mut String,
    question: &str,
) {
    chips.append_question(draft, question);
}

/// Queue a review context card along with a non-auto-sending draft prompt in the main composer.
pub(in crate::app) fn queue_review_feedback(
    ctx: &egui::Context,
    root: &std::path::Path,
    session: &str,
    label: &str,
    source: &str,
    feedback_prompt: &str,
) {
    queue_ask(
        ctx,
        label,
        source,
        Some(Ask {
            question: feedback_prompt.to_owned(),
            send: false,
        }),
    );
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new("pui-review-capture-owner"),
            (root.to_path_buf(), session.to_owned()),
        )
    });
}

/// Local-review batching retains exact draft ownership across the deferred collection step.
/// This is still the same bounded context queue, never a send/execute/approval action.
pub(in crate::app) fn queue_review(
    ctx: &egui::Context,
    root: &std::path::Path,
    session: &str,
    label: &str,
    source: &str,
) {
    queue(ctx, label, source);
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new("pui-review-capture-owner"),
            (root.to_path_buf(), session.to_owned()),
        )
    });
}

pub(crate) fn queue_parts<'a>(
    ctx: &egui::Context,
    label: &str,
    parts: impl IntoIterator<Item = &'a str>,
) {
    ctx.data_mut(|data| {
        data.remove::<(PathBuf, String)>(egui::Id::new("pui-review-capture-owner"))
    });
    let mut text = String::new();
    for part in parts {
        if part.is_empty() {
            continue;
        }
        if !text.is_empty() {
            if text.len() + 2 >= MAX_BYTES {
                text.push_str("\n[Context excerpt limited to 24 KiB]");
                break;
            }
            text.push_str("\n\n");
        }
        let mut end = part.len().min(MAX_BYTES.saturating_sub(text.len()));
        while !part.is_char_boundary(end) {
            end -= 1;
        }
        text.push_str(&part[..end]);
        if end < part.len() || text.len() >= MAX_BYTES {
            text.push_str("\n[Context excerpt limited to 24 KiB]");
            break;
        }
    }
    if text.is_empty() {
        return;
    }
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new("pui-context-capture"),
            Snippet {
                label: label
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(512)
                    .collect(),
                text,
                ask: None,
            },
        )
    });
}
impl Pui {
    /// The message that would be sent: quote cards composed before the typed draft.
    pub(in crate::app) fn outgoing_text(&self) -> String {
        self.context_chips.compose(&self.draft)
    }
    /// Replace the draft with an earlier message, turning its reply quotes back into cards.
    pub(in crate::app) fn restore_draft_text(&mut self, text: &str) {
        self.context_chips.discard_staged_review();
        self.context_chips.clear();
        self.context_chips.clear_quotes();
        self.draft = self.context_chips.adopt_quotes(text);
    }
    pub(super) fn prepare_file_block_capture(&mut self, ctx: &egui::Context) {
        file_blocks::prepare(self, ctx);
        browser::prepare(self, ctx);
    }
    /// Runtime owner for local review: an unsaved chat is not the shared string "new".
    pub(super) fn review_comment_owner(&mut self) -> String {
        self.state
            .session_file
            .clone()
            .unwrap_or_else(|| format!("agent:{}", self.ensure_agent()))
    }
    pub(super) fn collect_context_capture(&mut self) {
        file_blocks::collect(self);
        browser::collect(self);
        source::finish(&self.ctx);
        self.collect_queued_context_capture();
        self.collect_side_chat_diff_request();
        self.finish_composer_review_comments();
    }
    /// Drain only this transcript's queued excerpt; global file/selection
    /// lifecycle collection runs once after every pane has rendered.
    pub(in crate::app) fn collect_queued_context_capture(&mut self) {
        let snippet = self
            .ctx
            .data_mut(|data| data.remove_temp::<Snippet>(egui::Id::new("pui-context-capture")));
        let owner = self.ctx.data_mut(|data| {
            data.remove_temp::<(PathBuf, String)>(egui::Id::new("pui-review-capture-owner"))
        });
        let Some(snippet) = snippet else {
            return;
        };
        if owner.is_some_and(|(root, session)| {
            root != self.prefs.cwd || session != self.review_comment_owner()
        }) {
            self.state.error = Some("Local review context was not added: repository/session changed. Original notes remain in Changes.".into());
            return;
        }
        let ask = snippet.ask.clone();
        let draft_was_empty = self.draft.trim().is_empty()
            && self.draft_images.is_empty()
            && !self.context_chips.has_quotes();
        if let Err(error) = self.context_chips.append(&self.draft, snippet) {
            self.state.error = Some(error.into());
            return;
        }
        if let Some(ask) = ask {
            self.context_chips
                .append_question(&mut self.draft, &ask.question);
            if ask.send {
                if draft_was_empty {
                    let ctx = self.ctx.clone();
                    self.submit(&ctx);
                } else {
                    self.state.notice = Some(
                        "Quote and question added to your draft. Your existing text was kept, so nothing was sent."
                            .into(),
                    );
                }
            }
        }
        self.focus_composer = true;
        self.ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_context_is_bounded_and_unicode_safe() {
        let ctx = egui::Context::default();
        queue(&ctx, "file.rs:4–8", &"שלום".repeat(20000));
        let snippet = ctx
            .data_mut(|d| d.remove_temp::<Snippet>(egui::Id::new("pui-context-capture")))
            .unwrap();
        assert!(snippet.text.len() < MAX_BYTES + 100);
        assert!(snippet.text.contains("limited"));
    }

    #[test]
    fn capture_appends_to_draft_preserves_chat_and_never_auto_sends() {
        let ctx = egui::Context::default();
        let mut app = crate::app::files::tests::app(&ctx);
        app.draft = "Keep this draft".into();
        app.state.busy = true;
        let messages = app.state.messages.len();
        queue(&ctx, "src/file.rs:4–8", "Selected text");
        app.collect_context_capture();
        assert_eq!(app.draft, "Keep this draft", "typed text is untouched");
        let out = app.outgoing_text();
        assert!(out.starts_with("Keep this draft\n\n"));
        assert!(out.contains("src/file.rs:4–8"));
        assert!(out.contains("Selected text"));
        assert_eq!(app.state.messages.len(), messages);
        assert!(app.state.busy);
        app.collect_context_capture();
        assert_eq!(app.outgoing_text(), out, "Context is consumed exactly once");
        app.context_chips.clear_quotes();
        app.draft = "x".repeat(256 * 1024);
        queue(&ctx, "other", "text");
        app.collect_context_capture();
        assert_eq!(app.draft.len(), 256 * 1024);
        assert!(!app.context_chips.has_quotes());
        assert!(app.state.error.as_deref().unwrap().contains("too large"));
    }
}
