//! Captured context (reply quotes, source/diff/terminal/console/browser excerpts) lives
//! outside the typed draft as cards above the composer, so typing never detaches or
//! corrupts it. Captures are composed into the message as `[Context: …]` blocks only
//! when sending; nothing here ever sends by itself.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const MAX_CAPTURES: usize = 16;
pub(super) const MAX_DRAFT_BYTES: usize = 256 * 1024;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// One frozen, untrusted excerpt shown as a card above the composer.
#[derive(Clone)]
pub(in crate::app) struct Quote {
    id: u64,
    label: String,
    text: String,
}

/// Reply quotes (rendered selections or whole replies) are titled "Pi reply".
pub(super) fn is_reply_quote(label: &str) -> bool {
    label.starts_with("Assistant reply") || label.starts_with("Quoted assistant reply")
}

/// Pastes at least this long collapse into a "Pasted text" card instead of the text box.
const PASTE_COLLAPSE_LINES: usize = 8;
const PASTE_COLLAPSE_CHARS: usize = 600;

pub(super) fn is_paste(label: &str) -> bool {
    label.starts_with("Pasted text")
}

/// Whether a paste is long enough to become a card.
pub(in crate::app) fn collapses_paste(text: &str) -> bool {
    text.lines().count() >= PASTE_COLLAPSE_LINES || text.chars().count() >= PASTE_COLLAPSE_CHARS
}

fn paste_label(text: &str) -> String {
    let lines = text.lines().count().max(1);
    format!(
        "Pasted text · {lines} line{} · {} chars",
        if lines == 1 { "" } else { "s" },
        text.chars().count()
    )
}

/// Short card title and icon for a capture label.
fn card_title(label: &str) -> (String, Icon) {
    if is_reply_quote(label) {
        return ("Pi reply".into(), Icon::Quote);
    }
    if is_paste(label) {
        return (label.to_owned(), Icon::Copy);
    }
    let icon = if label.starts_with("Terminal") {
        Icon::Terminal
    } else if label.starts_with("Browser") {
        Icon::Globe
    } else if label.contains("diff") {
        Icon::Code
    } else {
        Icon::File
    };
    (label.split(" · ").next().unwrap_or(label).to_owned(), icon)
}

/// Exact untrusted composer card payload; never parsed from typed draft text.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(in crate::app) struct SavedCard {
    label: String,
    text: String,
}

#[derive(Clone)]
struct StagedReview {
    ids: Vec<u64>,
    label: String,
    text: String,
}

#[derive(Default)]
pub(in crate::app) struct Draft {
    quotes: Vec<Quote>,
    staged_review: Option<StagedReview>,
    resolved_on_send: Vec<u64>,
}
impl Draft {
    pub(in crate::app) fn saved_cards(&self) -> Vec<SavedCard> {
        self.quotes
            .iter()
            .map(|quote| SavedCard {
                label: quote.label.clone(),
                text: quote.text.clone(),
            })
            .collect()
    }
    pub(in crate::app) fn restore_cards(&mut self, cards: &[SavedCard]) {
        self.quotes = cards
            .iter()
            .map(|card| Quote {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                label: card.label.clone(),
                text: card.text.clone(),
            })
            .collect();
    }

    #[cfg(test)]
    pub(in crate::app) fn quote_ids(&self) -> Vec<u64> {
        self.quotes.iter().map(|q| q.id).collect()
    }
    #[cfg(test)]
    pub(in crate::app) fn labels(&self) -> Vec<String> {
        self.quotes.iter().map(|q| q.label.clone()).collect()
    }
    pub(in crate::app) fn has_quotes(&self) -> bool {
        !self.quotes.is_empty() || self.staged_review.is_some()
    }
    pub(in crate::app) fn discard_staged_review(&mut self) {
        self.staged_review = None;
    }
    /// Drop all cards (after sending, or when the composer is reset for another chat).
    pub(in crate::app) fn clear_quotes(&mut self) {
        self.quotes.clear();
        if let Some(staged) = self.staged_review.take() {
            self.resolved_on_send = staged.ids;
        }
    }
    pub(in crate::app) fn push_card(
        &mut self,
        draft_len: usize,
        label: String,
        text: String,
    ) -> Result<(), &'static str> {
        self.add_with_draft(
            draft_len,
            Snippet {
                label,
                text,
                ask: None,
            },
        )
    }
    /// The typed draft was replaced or edited. Cards are independent of that text, so
    /// this intentionally keeps them; call [`Self::clear_quotes`] to discard captures.
    pub(in crate::app) fn clear(&mut self) {}
    #[cfg(test)]
    pub(super) fn add_quote(&mut self, snippet: Snippet) -> Result<(), &'static str> {
        self.add_with_draft(0, snippet)
    }
    fn add_with_draft(&mut self, draft_len: usize, snippet: Snippet) -> Result<(), &'static str> {
        if self.quotes.len() >= MAX_CAPTURES {
            return Err(
                "Up to 16 captured context cards fit in one message. Remove one or send when ready. Existing text was kept.",
            );
        }
        let total: usize = self
            .quotes
            .iter()
            .map(|q| q.text.len() + q.label.len())
            .sum();
        // The whole composed message (typed text + every block) stays within the draft bound.
        if draft_len + total + snippet.text.len() + snippet.label.len() + 32 > MAX_DRAFT_BYTES {
            return Err("Draft is too large to add more context. Existing text was kept.");
        }
        self.quotes.push(Quote {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            label: snippet.label,
            text: snippet.text,
        });
        Ok(())
    }
    /// Every capture becomes a card; the typed draft is never modified.
    pub(super) fn append(&mut self, draft: &str, snippet: Snippet) -> Result<(), &'static str> {
        self.add_with_draft(draft.len(), snippet)
    }
    /// Append the quote popover's follow-up question to the typed draft.
    pub(super) fn append_question(&mut self, draft: &mut String, question: &str) {
        if question.is_empty() || draft.len() + question.len() + 2 > MAX_DRAFT_BYTES {
            return;
        }
        if !draft.is_empty() {
            draft.push_str("\n\n");
        }
        draft.push_str(question);
    }
    /// Message text sent to Pi: the typed draft, then each capture as a `[Context: …]`
    /// block (the same format captures always used). Sent bubbles show blocks on top.
    pub(in crate::app) fn compose(&self, draft: &str) -> String {
        let has_review = self
            .staged_review
            .as_ref()
            .is_some_and(|s| !s.text.is_empty());
        if self.quotes.is_empty() && !has_review {
            return draft.to_owned();
        }
        let mut out = draft.trim().to_owned();
        for quote in &self.quotes {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!(
                "[Context: {}]\n{}\n[/Context]",
                quote.label, quote.text
            ));
        }
        if let Some(staged) = self.staged_review.as_ref().filter(|s| !s.text.is_empty()) {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!(
                "[Context: {}]\n{}\n[/Context]",
                staged.label, staged.text
            ));
        }
        out
    }
    /// Move well-formed `[Context: …]` blocks out of `text` into cards; returns the rest.
    pub(in crate::app) fn adopt_quotes(&mut self, text: &str) -> String {
        let mut rest = String::new();
        for segment in crate::transcript::context_segments(text) {
            match segment {
                crate::transcript::Segment::Context { label, body }
                    if self.quotes.len() < MAX_CAPTURES =>
                {
                    self.quotes.push(Quote {
                        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                        label: label.to_owned(),
                        text: body.to_owned(),
                    });
                }
                crate::transcript::Segment::Context { label, body } => {
                    rest.push_str(&format!("[Context: {label}]\n{body}\n[/Context]"));
                }
                crate::transcript::Segment::Text(t) => rest.push_str(t),
            }
        }
        rest.trim().to_owned()
    }
}

impl Pui {
    fn context_chips_available(&self, ctx: &egui::Context) -> bool {
        !self.settings_open
            && !self.search_open
            && !self.model_picker_open
            && !self.effort_picker_open
            && !self.kanban.open
            && !self.automation.open
            && (!self.tasks.open
                || self
                    .tasks
                    .current()
                    .is_some_and(|task| self.task_in_chat(task)))
            && ctx
                .read_response(composer_text::widget_id(ctx, "composer"))
                .is_some()
            && self.terminals.layout() != (true, true)
            && self.question_designs.is_none()
            && !self.transcript.gallery.is_open()
            && !self.draft_images.gallery.is_open()
            && !egui::Popup::is_any_open(ctx)
            && !self.completion_active(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
    }
    /// Backspace in an empty, focused composer removes the last card, and long pastes
    /// become a "Pasted text" card. Runs before approvals/composer so these inputs are
    /// owned here and never reach anything else.
    pub(in crate::app) fn context_chip_inputs(&mut self, ctx: &egui::Context) {
        if !self.side_chat.rendering {
            self.changes.sync_session_reads(
                &self.prefs.cwd,
                &self.state.messages,
                self.state.outputs_revision,
            );
        }
        if ctx.memory(|m| m.has_focus(composer_text::widget_id(ctx, "composer"))) {
            let pastes: Vec<String> = ctx.input_mut(|i| {
                let mut long = Vec::new();
                i.events.retain(|event| match event {
                    egui::Event::Paste(text) if collapses_paste(text) => {
                        long.push(text.replace("\r\n", "\n"));
                        false
                    }
                    _ => true,
                });
                long
            });
            for text in pastes {
                let snippet = Snippet {
                    label: paste_label(&text),
                    text,
                    ask: None,
                };
                if let Err(error) = self.context_chips.append(&self.draft, snippet) {
                    self.state.error = Some(error.into());
                }
                self.focus_composer = true;
            }
        }
        if self.context_chips.quotes.is_empty()
            || !self.draft.is_empty()
            || !self.context_chips_available(ctx)
            || !ctx.memory(|m| m.has_focus(composer_text::widget_id(ctx, "composer")))
        {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
            self.context_chips.quotes.pop();
            self.focus_composer = true;
        }
    }
    /// Context cards above the composer: icon + source, preview, × to remove.
    pub(in crate::app) fn context_chips(&mut self, ui: &mut egui::Ui) {
        self.context_chips.staged_review = None;
        let show_quotes = !self.context_chips.quotes.is_empty();
        if !show_quotes && self.side_chat.rendering {
            return;
        }
        let ctx = ui.ctx().clone();
        let colors = theme::palette(&ctx);
        let mut remove = None;
        for quote in &self.context_chips.quotes {
            let id = egui::Id::new("composer-quote-card").with(quote.id);
            let expanded = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
            let reply = is_reply_quote(&quote.label);
            let (title, icon) = card_title(&quote.label);
            let frame = egui::Frame::new()
                .fill(colors.accent_bg.gamma_multiply(0.55))
                .stroke(Stroke::new(1.0_f32, colors.accent.gamma_multiply(0.25)))
                .corner_radius(10)
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 6,
                    top: 6,
                    bottom: 6,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(11.0, 11.0), Sense::hover());
                        icons::draw(ui, rect, icon, colors.accent);
                        ui.add(
                            egui::Label::new(RichText::new(&title).size(10.5).color(colors.muted))
                                .truncate(),
                        )
                        .on_hover_text(if is_paste(&quote.label) {
                            "Collapsed paste · sent with your message. Hover the preview to read it.".to_owned()
                        } else {
                            format!(
                                "{}\nFrozen untrusted excerpt · {} bytes · sent as context with your message; never sends by itself.",
                                quote.label,
                                quote.text.len()
                            )
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (rect, response) =
                                ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
                            if response.hovered() {
                                ui.painter().rect_filled(rect, 5, colors.hover);
                            }
                            icons::draw(
                                ui,
                                egui::Rect::from_center_size(rect.center(), egui::vec2(11.0, 11.0)),
                                Icon::Close,
                                if response.hovered() { colors.text } else { colors.dim },
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    true,
                                    format!("Remove context: {}", quote.label),
                                )
                            });
                            #[cfg(test)]
                            ui.ctx().data_mut(|d| d.insert_temp(id.with("remove-rect"), rect));
                            if response.on_hover_text("Remove").clicked() {
                                remove = Some(quote.id);
                            }
                        });
                    });
                    if is_paste(&quote.label) {
                        let first = quote.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                        ui.add(
                            egui::Label::new(RichText::new(first).size(11.5).color(colors.muted))
                                .truncate()
                                .sense(Sense::hover()),
                        )
                        .on_hover_ui(|ui| {
                            ui.set_max_width(520.0);
                            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                                ui.label(RichText::new(&quote.text).size(12.0).color(colors.text));
                            });
                        });
                        return;
                    }
                    let mut job = egui::text::LayoutJob::simple(
                        quote.text.clone(),
                        if reply {
                            FontId::proportional(12.0)
                        } else {
                            FontId::monospace(11.5)
                        },
                        colors.text.gamma_multiply(0.85),
                        ui.available_width(),
                    );
                    if !expanded {
                        job.wrap.max_rows = 2;
                    }
                    let long = quote.text.lines().count() > 2 || quote.text.chars().count() > 160;
                    let body = ui.add(egui::Label::new(job).sense(if long {
                        Sense::click()
                    } else {
                        Sense::hover()
                    }));
                    if long
                        && body
                            .on_hover_text(if expanded { "Collapse" } else { "Expand" })
                            .clicked()
                    {
                        ctx.data_mut(|d| d.insert_temp(id, !expanded));
                    }
                });
            let rect = frame.response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    rect.left_top() + egui::vec2(0.5, 0.5),
                    egui::vec2(3.0, rect.height() - 1.0),
                ),
                egui::CornerRadius {
                    nw: 10,
                    sw: 10,
                    ne: 0,
                    se: 0,
                },
                colors.accent,
            );
        }
        if let Some(id) = remove {
            self.context_chips.quotes.retain(|q| q.id != id);
            self.focus_composer = true;
        }
        let rendered_reviews = if !self.side_chat.rendering {
            self.render_review_comment_chips(ui)
        } else {
            false
        };
        if show_quotes || rendered_reviews {
            ui.add_space(2.0);
        }
    }

    pub(in crate::app) fn finish_composer_review_comments(&mut self) {
        self.context_chips.staged_review = None;
        let resolved = std::mem::take(&mut self.context_chips.resolved_on_send);
        if !resolved.is_empty() {
            let owner = self.review_comment_owner();
            let cwd = self.prefs.cwd.clone();
            self.changes
                .review_comments
                .resolve_many(&cwd, &owner, &resolved);
        }
    }

    fn stage_review_comments_for_submit(&mut self, cwd: &std::path::Path, owner: &str) {
        self.context_chips.staged_review = None;
        if self.side_chat.rendering || !self.changes.review_comments.enabled_for_send() {
            return;
        }
        let Ok((ids, batch_text)) = self.changes.review_comments.batch_for_owner(cwd, owner) else {
            return;
        };
        let already_in_quotes = self
            .context_chips
            .quotes
            .iter()
            .any(|q| q.label.starts_with("Local review comments"));
        if already_in_quotes {
            self.context_chips.staged_review = Some(StagedReview {
                ids,
                label: String::new(),
                text: String::new(),
            });
            return;
        }
        let quotes_total: usize = self
            .context_chips
            .quotes
            .iter()
            .map(|q| q.text.len() + q.label.len())
            .sum();
        let label = String::from("Local review comments (original snapshots)");
        if self.draft.len() + quotes_total + batch_text.len() + label.len() + 64 <= MAX_DRAFT_BYTES
        {
            self.context_chips.staged_review = Some(StagedReview {
                ids,
                label,
                text: batch_text,
            });
        }
    }

    fn open_and_edit_review_comment(&mut self, ctx: &egui::Context, id: u64) {
        let owner = self.review_comment_owner();
        let cwd = self.prefs.cwd.clone();
        let Some((path, recorded, root)) = self
            .changes
            .review_comments
            .comment_target(&cwd, &owner, id)
        else {
            return;
        };
        self.changes.review_comments.prepare_for_comment_jump(
            &cwd,
            &owner,
            self.output_revision,
            root,
            id,
        );

        let already_open = self
            .changes
            .review
            .as_ref()
            .is_some_and(|doc| doc.0 == path && doc.3 == recorded);
        if already_open {
            self.inspector_panel = true;
            self.pr_pane.close();
            self.files.close();
            self.background_tasks.open = false;
            self.settings_open = false;
            self.kanban.open = false;
            self.automation.open = false;
            self.focus_composer = false;
            if let Some(doc) = self.changes.review.as_mut()
                && self
                    .changes
                    .review_comments
                    .take_pending_focus_comment()
                    .is_some()
            {
                self.changes
                    .review_comments
                    .focus_and_edit_in_document(id, ctx, doc);
            }
            return;
        }

        if recorded {
            if self.output_revision != self.state.outputs_revision {
                self.outputs = activity::recorded_files(&self.state.messages);
                self.output_revision = self.state.outputs_revision;
            }
            let diff = self
                .outputs
                .iter()
                .find(|f| f.path == path)
                .map(|f| f.diff.clone())
                .unwrap_or_default();
            self.open_diff_review((path, diff).into(), true);
            if let Some(doc) = self.changes.review.as_mut()
                && self
                    .changes
                    .review_comments
                    .take_pending_focus_comment()
                    .is_some()
            {
                self.changes
                    .review_comments
                    .focus_and_edit_in_document(id, ctx, doc);
            }
        } else if let Some(cached) = self.changes.cached_git_diff(&path).map(str::to_owned) {
            self.open_diff_review((path, cached).into(), false);
            if let Some(doc) = self.changes.review.as_mut()
                && self
                    .changes
                    .review_comments
                    .take_pending_focus_comment()
                    .is_some()
            {
                self.changes
                    .review_comments
                    .focus_and_edit_in_document(id, ctx, doc);
            }
        } else if let Some(file) = self
            .workspace
            .files
            .iter()
            .find(|f| f.path == path)
            .cloned()
        {
            self.diff_rx = Some(changes::git_files::start(ctx, &self.workspace, file));
            self.inspector_panel = true;
            self.pr_pane.close();
            self.files.close();
            self.background_tasks.open = false;
            self.settings_open = false;
            self.kanban.open = false;
            self.automation.open = false;
            self.focus_composer = false;
        } else {
            self.open_diff_review((path, String::new()).into(), false);
            if let Some(doc) = self.changes.review.as_mut()
                && self
                    .changes
                    .review_comments
                    .take_pending_focus_comment()
                    .is_some()
            {
                self.changes
                    .review_comments
                    .focus_and_edit_in_document(id, ctx, doc);
            }
        }
    }

    fn render_review_comment_chips(&mut self, ui: &mut egui::Ui) -> bool {
        let owner = self.review_comment_owner();
        let cwd = self.prefs.cwd.clone();
        let chips = self.changes.review_comments.unresolved_chips(&cwd, &owner);
        if chips.is_empty() {
            return false;
        }
        let ctx = ui.ctx().clone();
        let colors = theme::palette(&ctx);
        let enabled_send = self.changes.review_comments.enabled_for_send();
        let batch_check = self.changes.review_comments.batch_for_owner(&cwd, &owner);

        let mut toggle_send = false;
        let mut jump_edit_id = None;
        let mut resolve_id = None;

        let stripe_color = if enabled_send {
            colors.accent
        } else {
            colors.dim
        };
        let frame = egui::Frame::new()
            .fill(colors.accent_bg.gamma_multiply(if enabled_send { 0.48 } else { 0.25 }))
            .stroke(Stroke::new(
                1.0,
                stripe_color.gamma_multiply(if enabled_send { 0.28 } else { 0.18 }),
            ))
            .corner_radius(10)
            .inner_margin(egui::Margin {
                left: 12,
                right: 8,
                top: 6,
                bottom: 6,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;

                // Header row with count & auto-send toggle
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (icon_rect, _) =
                        ui.allocate_exact_size(egui::vec2(11.0, 11.0), Sense::hover());
                    icons::draw(ui, icon_rect, Icon::Edit, stripe_color);
                    let heading = if chips.len() == 1 {
                        "Review comment".to_owned()
                    } else {
                        format!("Review comments · {}", chips.len())
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(heading).size(10.5).strong().color(colors.muted),
                        )
                        .truncate(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let toggle_label = if enabled_send {
                            "Send with message"
                        } else {
                            "Paused"
                        };
                        let toggle_resp = ui
                            .add(
                                egui::Button::new(
                                    RichText::new(toggle_label).size(10.0).color(if enabled_send {
                                        colors.accent
                                    } else {
                                        colors.dim
                                    }),
                                )
                                .selected(enabled_send)
                                .frame(false),
                            )
                            .on_hover_text(if enabled_send {
                                "Unresolved inline review comments will be included with your next message and marked resolved. Click to pause."
                            } else {
                                "Inline review comments are paused and won't be sent with your message. Click to re-enable."
                            });
                        #[cfg(test)]
                        ctx.data_mut(|d| {
                            d.insert_temp(
                                egui::Id::new("composer-review-send-toggle"),
                                toggle_resp.rect,
                            );
                        });
                        if toggle_resp.clicked() {
                            toggle_send = true;
                        }
                    });
                });

                if let Err(err) = &batch_check {
                    ui.add(
                        egui::Label::new(RichText::new(*err).size(10.5).color(colors.amber))
                            .wrap(),
                    );
                }

                // Individual compact review-comment pills
                egui::ScrollArea::vertical()
                    .id_salt("composer-review-comment-chips")
                    .max_height(84.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for chip in &chips {
                            let chip_id = egui::Id::new("composer-review-chip").with(chip.id);
                            let row_w = ui.available_width().max(48.0);
                            let (_, row_rect) =
                                ui.allocate_space(egui::vec2(row_w, 22.0));
                            let remove_rect = egui::Rect::from_center_size(
                                egui::pos2(row_rect.right() - 11.0, row_rect.center().y),
                                egui::vec2(20.0, 20.0),
                            );
                            let body_rect = egui::Rect::from_min_max(
                                row_rect.min,
                                egui::pos2(
                                    (remove_rect.left() - 2.0).max(row_rect.left() + 20.0),
                                    row_rect.max.y,
                                ),
                            );
                            let body_resp = ui
                                .interact(body_rect, chip_id, Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}{}\n{}\n\nClick to jump & edit in Changes",
                                    chip.location,
                                    if chip.stale {
                                        " · STALE snapshot"
                                    } else {
                                        ""
                                    },
                                    chip.full_text
                                ));
                            let remove_resp = ui
                                .interact(
                                    remove_rect,
                                    chip_id.with("remove"),
                                    Sense::click(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Resolve review comment");

                            if body_resp.hovered() {
                                ui.painter().rect_filled(row_rect, 5, colors.hover);
                            } else {
                                ui.painter().rect_filled(
                                    row_rect,
                                    5,
                                    colors.surface.gamma_multiply(0.65),
                                );
                            }
                            if remove_resp.hovered() {
                                ui.painter().rect_filled(remove_rect, 5, colors.hover);
                            }
                            icons::draw(
                                ui,
                                egui::Rect::from_center_size(
                                    remove_rect.center(),
                                    egui::vec2(10.0, 10.0),
                                ),
                                Icon::Close,
                                if remove_resp.hovered() {
                                    colors.text
                                } else {
                                    colors.dim
                                },
                            );

                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &chip.location,
                                0.0,
                                egui::TextFormat::simple(
                                    FontId::monospace(11.0),
                                    if enabled_send {
                                        colors.text
                                    } else {
                                        colors.muted
                                    },
                                ),
                            );
                            if chip.stale {
                                job.append(
                                    " · stale",
                                    0.0,
                                    egui::TextFormat::simple(
                                        FontId::proportional(10.5),
                                        colors.amber,
                                    ),
                                );
                            }
                            job.append(
                                &format!(" · {}", chip.preview),
                                0.0,
                                egui::TextFormat::simple(
                                    FontId::proportional(11.0),
                                    colors.muted,
                                ),
                            );
                            job.wrap.max_width = (body_rect.width() - 12.0).max(12.0);
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            let galley = ui.painter().layout_job(job);
                            ui.painter().with_clip_rect(body_rect).galley(
                                egui::pos2(
                                    body_rect.left() + 6.0,
                                    body_rect.center().y - galley.size().y / 2.0,
                                ),
                                galley,
                                colors.text,
                            );

                            #[cfg(test)]
                            ctx.data_mut(|d| {
                                d.insert_temp(chip_id, body_rect);
                                d.insert_temp(chip_id.with("remove-rect"), remove_rect);
                            });

                            if remove_resp.clicked() {
                                resolve_id = Some(chip.id);
                            } else if body_resp.clicked() {
                                jump_edit_id = Some(chip.id);
                            }
                        }
                    });
            });
        let rect = frame.response.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                rect.left_top() + egui::vec2(0.5, 0.5),
                egui::vec2(3.0, rect.height() - 1.0),
            ),
            egui::CornerRadius {
                nw: 10,
                sw: 10,
                ne: 0,
                se: 0,
            },
            stripe_color,
        );

        if toggle_send {
            self.changes
                .review_comments
                .set_enabled_for_send(!enabled_send);
        }
        if let Some(id) = resolve_id {
            self.changes
                .review_comments
                .resolve_for_owner(&cwd, &owner, id);
            self.focus_composer = true;
        }
        if let Some(id) = jump_edit_id {
            self.open_and_edit_review_comment(&ctx, id);
        }
        self.stage_review_comments_for_submit(&cwd, &owner);
        true
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod ui_tests;
