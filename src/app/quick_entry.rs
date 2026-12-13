//! Quick Entry floating launcher (`⌘⇧K` / `⌥Space`), built strictly on `prompt_ui` primitives.
use super::*;
use crate::media::Attachment;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Destination {
    #[default]
    Current,
    New,
    Side,
}

impl Destination {
    const ALL: [Self; 3] = [Self::New, Self::Current, Self::Side];

    fn label(self) -> &'static str {
        match self {
            Self::New => "New Chat",
            Self::Current => "Current Chat",
            Self::Side => "Side Chat (btw)",
        }
    }

    fn short_label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Current => "Current",
            Self::Side => "Side (btw)",
        }
    }
}

#[derive(Clone)]
pub(super) enum ClipboardPayload {
    Text(String),
    Image(Attachment),
    Empty(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DispatchAction {
    Stage,
    Submit,
}

#[derive(Default)]
pub(super) struct QuickEntry {
    open: bool,
    focus_input: bool,
    pub(super) text: String,
    pub(super) destination: Destination,
    pub(super) target_project: PathBuf,
    project_picker: new_chat::project_picker::Picker,
    pub(super) attach_clipboard: bool,
    pub(super) attach_open_file: bool,
    clipboard_payload: Option<ClipboardPayload>,
    test_clipboard: Option<ClipboardPayload>,
    pending_autosend: Option<String>,
}

impl QuickEntry {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        self.focus_input = false;
        ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("quick-entry-input")));
        ctx.request_repaint();
    }

    fn clipboard_has_content(&self) -> bool {
        matches!(
            self.clipboard_payload,
            Some(ClipboardPayload::Text(_) | ClipboardPayload::Image(_))
        )
    }

    fn clipboard_summary(&self) -> Option<String> {
        match &self.clipboard_payload {
            Some(ClipboardPayload::Text(text)) => {
                let lines = text.lines().count().max(1);
                let chars = text.chars().count();
                Some(format!(
                    "Clipboard text attached · {lines} line{} · {chars} chars",
                    if lines == 1 { "" } else { "s" }
                ))
            }
            Some(ClipboardPayload::Image(_)) => Some("Clipboard image attached · PNG".into()),
            Some(ClipboardPayload::Empty(reason)) => Some(reason.clone()),
            None => None,
        }
    }

    fn capture_clipboard(&mut self) {
        if let Some(injected) = self.test_clipboard.clone() {
            self.clipboard_payload = Some(injected);
            return;
        }
        #[cfg(test)]
        {
            self.clipboard_payload = Some(ClipboardPayload::Empty(
                "Clipboard is empty in headless test.".into(),
            ));
        }
        #[cfg(not(test))]
        {
            let mut board = match arboard::Clipboard::new() {
                Ok(b) => b,
                Err(_) => {
                    self.clipboard_payload =
                        Some(ClipboardPayload::Empty("Clipboard unavailable.".into()));
                    return;
                }
            };
            if let Ok(text) = board.get_text() {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let bounded: String = text.chars().take(20_000).collect();
                    self.clipboard_payload = Some(ClipboardPayload::Text(bounded));
                    return;
                }
            }
            if let Ok(img) = board.get_image()
                && (img.width as u64).saturating_mul(img.height as u64) <= 24_000_000
                && let Some(rgba) = image::RgbaImage::from_raw(
                    img.width as u32,
                    img.height as u32,
                    img.bytes.into_owned(),
                )
            {
                let mut bytes = std::io::Cursor::new(Vec::new());
                if image::DynamicImage::ImageRgba8(rgba)
                    .write_to(&mut bytes, image::ImageFormat::Png)
                    .is_ok()
                    && let Ok(att) = Attachment::from_bytes(bytes.get_ref())
                {
                    self.clipboard_payload = Some(ClipboardPayload::Image(att));
                    return;
                }
            }
            self.clipboard_payload = Some(ClipboardPayload::Empty(
                "No text or image found on clipboard.".into(),
            ));
        }
    }

    #[cfg(test)]
    pub(super) fn set_test_clipboard(&mut self, payload: ClipboardPayload) {
        self.test_clipboard = Some(payload);
    }
}

fn truncate_middle(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars || max_chars < 6 {
        return text.to_owned();
    }
    let keep = (max_chars - 1) / 2;
    let start: String = text.chars().take(keep).collect();
    let end: String = text.chars().skip(count - keep).collect();
    format!("{start}…{end}")
}

impl Pui {
    pub(super) fn quick_entry_blocked(&self) -> bool {
        self.deletion.confirming()
            || self.agents.close_prompt
            || self.terminals.confirming_stop()
            || self.history_view.is_open()
            || self.resource_reload.confirming()
            || self.menu.about
            || self.updates.open
            || self.bypass_pending.is_some()
            || !self.state.dialogs.is_empty()
            || self.tasks.search_dialogs_pending()
            || self.transcript.gallery.is_open()
            || self.draft_images.gallery.is_open()
            || (self.settings_open && self.settings_view.navigation_blocked())
    }

    pub(super) fn open_quick_entry(&mut self, ctx: &egui::Context) {
        if self.quick_entry_blocked() {
            return;
        }
        if self.search_open {
            self.search_open = false;
            self.focus_search = false;
        }
        self.settings_open = false;
        self.close_model_popovers();
        self.files.hide_web();
        egui::Popup::close_all(ctx);
        if self.quick_entry.target_project.as_os_str().is_empty() || !self.quick_entry.open {
            self.quick_entry.target_project = self.prefs.cwd.clone();
        }
        if self.files.active_file_context(&self.prefs.cwd).is_none() {
            self.quick_entry.attach_open_file = false;
        }
        self.quick_entry.open = true;
        self.quick_entry.focus_input = true;
        self.focus_composer = false;
        ctx.memory_mut(|m| m.request_focus(egui::Id::new("quick-entry-input")));
        ctx.request_repaint();
    }

    pub(super) fn quick_entry_inputs(&mut self, ctx: &egui::Context) {
        let cmd_shift_k = ctx.input_mut(|i| {
            i.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::K,
            )
        });
        let opt_space = ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::Space));
        if opt_space {
            // Strip macOS Option+Space non-breaking space text event from the same frame.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Text(t) if t == "\u{a0}" || t == " "));
            });
        }
        if cmd_shift_k || opt_space {
            if self.quick_entry.open {
                self.quick_entry.close(ctx);
            } else {
                self.open_quick_entry(ctx);
            }
            return;
        }
        if self.quick_entry.open
            && !self.quick_entry_blocked()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.quick_entry.close(ctx);
        }
    }

    pub(super) fn poll_quick_entry(&mut self) {
        let Some(ref target_id) = self.quick_entry.pending_autosend.clone() else {
            return;
        };
        if self.demo {
            self.quick_entry.pending_autosend = None;
            return;
        }
        if &self.agents.active == target_id {
            if self.state.error.is_some() {
                self.quick_entry.pending_autosend = None;
                return;
            }
            if self.connected && self.ultracode_ready && !self.loading_chat && self.state.ready() {
                self.quick_entry.pending_autosend = None;
                let ctx = self.ctx.clone();
                self.submit(&ctx);
            }
        } else if let Some(chat) = self.agents.parked.get(target_id) {
            if chat.state.error.is_some() {
                self.quick_entry.pending_autosend = None;
                return;
            }
            if chat.autosend_ready() {
                self.quick_entry.pending_autosend = None;
                if let Some(parked) = self.agents.parked.remove(target_id) {
                    let active_id = self.agents.active.clone();
                    let main = self.take_chat();
                    self.agents.active = target_id.clone();
                    self.put_chat(parked);
                    let ctx = self.ctx.clone();
                    self.submit(&ctx);
                    let updated = self.take_chat();
                    self.agents.parked.insert(target_id.clone(), updated);
                    self.agents.active = active_id;
                    self.put_chat(main);
                }
            }
        } else {
            self.quick_entry.pending_autosend = None;
        }
    }

    pub(super) fn show_quick_entry(&mut self, ctx: &egui::Context) {
        if !self.quick_entry.open {
            return;
        }
        if self.quick_entry_blocked() {
            self.quick_entry.close(ctx);
            return;
        }
        let active_file = self.files.active_file_context(&self.prefs.cwd);
        if active_file.is_none() {
            self.quick_entry.attach_open_file = false;
        }
        let candidate_projects = self.chat_projects();
        let can_browse_project = self.chat_folder_rx.is_none();

        let has_payload = !self.quick_entry.text.trim().is_empty()
            || (self.quick_entry.attach_clipboard && self.quick_entry.clipboard_has_content())
            || (self.quick_entry.attach_open_file && active_file.is_some());
        let can_stage = has_payload;
        let can_submit = has_payload && !self.demo;

        let mut close_clicked = false;
        let mut dispatch: Option<DispatchAction> = None;
        let mut browse_project = false;

        let response = prompt_ui::modal(ctx, egui::Id::new("quick-entry"), 540.0, |ui| {
            let colors = theme::palette(ctx);
            let narrow = ui.available_width() < 360.0;

            close_clicked |= prompt_ui::close(ui);
            prompt_ui::heading(
                ui,
                "Quick Entry",
                "Draft a prompt, attach context, and send or stage it anywhere.",
            );
            ui.add_space(4.0);

            if prompt_ui::keyboard_available(ui)
                && can_submit
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter))
            {
                dispatch = Some(DispatchAction::Submit);
            }

            // Destination tabs
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for dest in Destination::ALL {
                    let label = if narrow {
                        dest.short_label()
                    } else {
                        dest.label()
                    };
                    if theme::choice(ui, self.quick_entry.destination == dest, label).clicked() {
                        self.quick_entry.destination = dest;
                    }
                }
            });

            if self.quick_entry.destination == Destination::New {
                let picker_w = ui.available_width().clamp(100.0, 280.0);
                let current_proj = if self.quick_entry.target_project.as_os_str().is_empty() {
                    self.prefs.cwd.clone()
                } else {
                    self.quick_entry.target_project.clone()
                };
                let (picked, browse) = self.quick_entry.project_picker.show(
                    ui,
                    "quick-entry-project",
                    &current_proj,
                    picker_w,
                    candidate_projects.clone(),
                    can_browse_project,
                );
                if let Some(folder) = picked {
                    self.quick_entry.target_project = folder;
                }
                if browse {
                    browse_project = true;
                }
            }

            // Multi-line prompt editor
            egui::Frame::new()
                .fill(prompt_ui::subtle(ctx))
                .stroke(Stroke::new(1.0, prompt_ui::border(ctx)))
                .corner_radius(9)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let max_h = (ctx.screen_rect().height() * 0.28).clamp(68.0, 150.0);
                    egui::ScrollArea::vertical()
                        .id_salt("quick-entry-scroll")
                        .max_height(max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let editor = ui.add(
                                egui::TextEdit::multiline(&mut self.quick_entry.text)
                                    .id(egui::Id::new("quick-entry-input"))
                                    .font(FontId::proportional(13.5))
                                    .hint_text("Ask anything, or stage notes for a chat…")
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(3)
                                    .frame(false),
                            );
                            if self.quick_entry.focus_input {
                                editor.request_focus();
                                self.quick_entry.focus_input = false;
                            }
                        });
                });

            // 1-click context toggles
            let was_clip = self.quick_entry.attach_clipboard;
            let clip_resp = prompt_ui::compact_toggle_row(
                ui,
                &mut self.quick_entry.attach_clipboard,
                if narrow {
                    "Attach clipboard"
                } else {
                    "Attach clipboard text or image"
                },
            );
            if clip_resp.changed() {
                if self.quick_entry.attach_clipboard && !was_clip {
                    self.quick_entry.capture_clipboard();
                } else if !self.quick_entry.attach_clipboard {
                    self.quick_entry.clipboard_payload = None;
                }
            }
            if self.quick_entry.attach_clipboard
                && let Some(summary) = self.quick_entry.clipboard_summary()
            {
                ui.add(
                    egui::Label::new(RichText::new(summary).size(11.0).color(colors.muted))
                        .truncate(),
                );
            }

            let file_label = if let Some((ref display, _, _)) = active_file {
                let budget_chars = if narrow { 16 } else { 34 };
                format!(
                    "Attach open file · {}",
                    truncate_middle(display, budget_chars)
                )
            } else if narrow {
                "Attach open file (none)".into()
            } else {
                "Attach open file tab (none open)".into()
            };
            ui.add_enabled_ui(active_file.is_some(), |ui| {
                prompt_ui::compact_toggle_row(
                    ui,
                    &mut self.quick_entry.attach_open_file,
                    &file_label,
                );
            });

            ui.separator();
            prompt_ui::footer(ui, |ui| {
                let send_label = if narrow { "Send" } else { "Send · ⌘↵" };
                let stage_label = if narrow { "Stage" } else { "Stage in composer" };
                if prompt_ui::button(ui, send_label, prompt_ui::Button::Primary, can_submit)
                    .clicked()
                {
                    dispatch = Some(DispatchAction::Submit);
                }
                if prompt_ui::button(ui, stage_label, prompt_ui::Button::Secondary, can_stage)
                    .clicked()
                {
                    dispatch = Some(DispatchAction::Stage);
                }
                if prompt_ui::button(ui, "Cancel", prompt_ui::Button::Secondary, true).clicked() {
                    close_clicked = true;
                }
            });
        });

        if browse_project {
            let start = if self.quick_entry.target_project.is_dir() {
                self.quick_entry.target_project.clone()
            } else {
                self.prefs.cwd.clone()
            };
            self.choose_chat_folder(start);
        }

        if response.should_close() || close_clicked {
            self.quick_entry.close(ctx);
            return;
        }

        if let Some(action) = dispatch {
            self.dispatch_quick_entry(ctx, action, active_file);
        }
    }

    fn build_quick_entry_cards(
        &self,
        active_file: Option<(String, PathBuf, Option<String>)>,
    ) -> (Vec<(String, String)>, Option<Attachment>) {
        let mut cards = Vec::new();
        let mut attachment = None;
        if self.quick_entry.attach_clipboard {
            match &self.quick_entry.clipboard_payload {
                Some(ClipboardPayload::Text(text)) if !text.trim().is_empty() => {
                    let lines = text.lines().count().max(1);
                    let label = format!(
                        "Clipboard · {lines} line{} · {} chars",
                        if lines == 1 { "" } else { "s" },
                        text.chars().count()
                    );
                    cards.push((label, text.clone()));
                }
                Some(ClipboardPayload::Image(img)) => {
                    attachment = Some(img.clone());
                }
                _ => {}
            }
        }
        if self.quick_entry.attach_open_file
            && let Some((display, path, excerpt)) = active_file
        {
            let content = excerpt.unwrap_or_else(|| {
                std::fs::read_to_string(&path)
                    .ok()
                    .map(|s| s.chars().take(20_000).collect())
                    .unwrap_or_else(|| format!("Referenced open file: {}", path.display()))
            });
            cards.push((format!("{display} · open file"), content));
        }
        (cards, attachment)
    }

    fn apply_quick_entry_to_active_composer(
        &mut self,
        prompt_text: &str,
        cards: Vec<(String, String)>,
        attachment: Option<Attachment>,
    ) {
        let trimmed = prompt_text.trim();
        if !trimmed.is_empty() {
            if self.draft.trim().is_empty() {
                self.draft = trimmed.to_owned();
            } else {
                self.draft.push_str("\n\n");
                self.draft.push_str(trimmed);
            }
        }
        for (label, body) in cards {
            let _ = self.context_chips.push_card(self.draft.len(), label, body);
        }
        if let Some(img) = attachment {
            let mut imgs = self.draft_images.images();
            if imgs.len() < 8 {
                imgs.push(img);
                self.draft_images.set_images(imgs);
            }
        }
    }

    fn dispatch_quick_entry(
        &mut self,
        ctx: &egui::Context,
        action: DispatchAction,
        active_file: Option<(String, PathBuf, Option<String>)>,
    ) {
        let prompt_text = std::mem::take(&mut self.quick_entry.text);
        let destination = self.quick_entry.destination;
        let target_project = if self.quick_entry.target_project.is_dir() {
            self.quick_entry.target_project.clone()
        } else {
            self.prefs.cwd.clone()
        };
        let (cards, attachment) = self.build_quick_entry_cards(active_file);
        self.quick_entry.attach_clipboard = false;
        self.quick_entry.attach_open_file = false;
        self.quick_entry.clipboard_payload = None;
        self.quick_entry.close(ctx);

        match destination {
            Destination::Current => {
                self.apply_quick_entry_to_active_composer(&prompt_text, cards, attachment);
                self.focus_composer = true;
                if action == DispatchAction::Submit && !self.demo {
                    if self.connected && self.ultracode_ready && !self.loading_chat {
                        self.submit(ctx);
                    } else {
                        let id = self.ensure_agent();
                        if self.client.is_none() && !self.resume_agent() {
                            self.connect(ctx, self.state.session_file.as_ref().map(PathBuf::from));
                        }
                        self.quick_entry.pending_autosend = Some(id);
                    }
                }
            }
            Destination::New => {
                self.start_chat_in(target_project);
                self.apply_quick_entry_to_active_composer(&prompt_text, cards, attachment);
                self.focus_composer = true;
                if action == DispatchAction::Submit && !self.demo {
                    if self.connected && self.ultracode_ready && !self.loading_chat {
                        self.submit(ctx);
                    } else {
                        self.quick_entry.pending_autosend = Some(self.agents.active.clone());
                    }
                }
            }
            Destination::Side => {
                let existing_side = self.docked_side_chat_target();
                let side_id = if let Some(side) = existing_side {
                    self.focus_docked_side_chat();
                    Some(side)
                } else {
                    let saved_main_draft = std::mem::take(&mut self.draft);
                    let saved_main_cards = self.context_chips.saved_cards();
                    let started = self.start_docked_side_chat("");
                    self.draft = saved_main_draft;
                    self.context_chips.restore_cards(&saved_main_cards);
                    if started {
                        self.docked_side_chat_target()
                    } else {
                        None
                    }
                };
                if let Some(side) = side_id
                    && let Some(parked) = self.agents.parked.remove(&side)
                {
                    let main_id = self.agents.active.clone();
                    let main_chat = self.take_chat();
                    self.agents.active = side.clone();
                    self.put_chat(parked);
                    self.apply_quick_entry_to_active_composer(&prompt_text, cards, attachment);
                    if action == DispatchAction::Submit && !self.demo {
                        if self.connected && self.ultracode_ready && !self.loading_chat {
                            self.submit(ctx);
                        } else {
                            self.quick_entry.pending_autosend = Some(side.clone());
                        }
                    }
                    let updated_side = self.take_chat();
                    self.agents.parked.insert(side, updated_side);
                    self.agents.active = main_id;
                    self.put_chat(main_chat);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(ctx: &egui::Context) -> Pui {
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.connected = true;
        app.ultracode_ready = true;
        app.client = Some(rpc::Client::stub());
        app.state = State {
            session_file: Some("/fixture/current.jsonl".into()),
            ..Default::default()
        };
        app
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.job.text.clone(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_text(s, out);
                }
            }
            _ => {}
        }
    }

    fn render_frame(
        ctx: &egui::Context,
        app: &mut Pui,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                app.quick_entry_inputs(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.label("Underlying workspace");
                });
                app.show_quick_entry(ctx);
            },
        )
    }

    #[test]
    fn quick_entry_source_uses_only_shared_quiet_mac_prompt_controls() {
        let source = include_str!("quick_entry.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap();
        let compact: String = prod.chars().filter(|ch| !ch.is_whitespace()).collect();
        for forbidden in ["ui.heading(", "ui.button(", "egui::Button::new("] {
            assert!(
                !compact.contains(forbidden),
                "quick_entry.rs must use shared prompt_ui primitives, found {forbidden}"
            );
        }
    }

    #[test]
    fn shortcuts_open_and_escape_cancels_in_light_dark_and_narrow_viewports() {
        for mode in [theme::Theme::Dark, theme::Theme::Light] {
            for (size, zoom) in [
                (egui::vec2(960.0, 680.0), 1.0),
                (egui::vec2(360.0, 560.0), 1.0),
                (egui::vec2(760.0, 620.0), 1.4),
            ] {
                let ctx = egui::Context::default();
                let mut app = app(&ctx);
                mode.apply(&ctx);
                ctx.set_zoom_factor(zoom);
                app.draft = "Keep existing draft".into();

                // Open via ⌘⇧K
                render_frame(
                    &ctx,
                    &mut app,
                    size,
                    vec![egui::Event::Key {
                        key: egui::Key::K,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    }],
                );
                assert!(app.quick_entry.is_open());

                let mut last = None;
                for _ in 0..3 {
                    last = Some(render_frame(&ctx, &mut app, size, vec![]));
                }
                let output = last.unwrap();
                let screen = ctx.screen_rect().expand(2.0);
                let mut texts = Vec::new();
                for s in &output.shapes {
                    collect_text(&s.shape, &mut texts);
                }
                assert!(texts.iter().any(|(t, _)| t == "Quick Entry"));
                for (label, rect) in &texts {
                    assert!(
                        rect.right() <= screen.right() && rect.left() >= screen.left() - 1.0,
                        "Quick Entry text overflowed at {size:?} zoom={zoom}: {label:?} {rect:?} vs {screen:?}"
                    );
                }

                // Escape cancels without mutating current chat draft.
                render_frame(
                    &ctx,
                    &mut app,
                    size,
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                assert!(!app.quick_entry.is_open());
                assert_eq!(app.draft, "Keep existing draft");
                assert!(app.deliveries.is_empty());

                // Also verify ⌥Space opens without leaking a space character.
                render_frame(
                    &ctx,
                    &mut app,
                    size,
                    vec![
                        egui::Event::Key {
                            key: egui::Key::Space,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::ALT,
                        },
                        egui::Event::Text("\u{a0}".into()),
                    ],
                );
                assert!(app.quick_entry.is_open());
                assert!(app.quick_entry.text.is_empty());
            }
        }
    }

    #[test]
    fn quick_entry_routes_context_to_current_chat_new_chat_and_side_chat() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let main_id = app.ensure_agent();

        // Seed an open file tab in `self.files`.
        app.files.demo_source_context(&ctx);
        assert!(app.files.active_file_context(&app.prefs.cwd).is_some());

        // 1. Submit to Current Chat with clipboard text + open file tab attached!
        app.open_quick_entry(&ctx);
        app.quick_entry.destination = Destination::Current;
        app.quick_entry.text = "Explain how this source works".into();
        app.quick_entry
            .set_test_clipboard(ClipboardPayload::Text("error: unexpected token".into()));
        app.quick_entry.attach_clipboard = true;
        app.quick_entry.capture_clipboard();
        app.quick_entry.attach_open_file = true;

        let active_file = app.files.active_file_context(&app.prefs.cwd);
        app.dispatch_quick_entry(&ctx, DispatchAction::Submit, active_file);

        assert!(!app.quick_entry.is_open());
        assert_eq!(app.deliveries.len(), 1);
        let sent = &app.deliveries[0].message.text;
        assert!(sent.contains("Explain how this source works"));
        assert!(sent.contains("error: unexpected token"));
        assert!(sent.contains("source-context-fixture.rs"));

        // 2. Stage into Side Chat (`btw`) without disturbing main chat draft!
        app.draft = "Main chat unsent work".into();
        app.open_quick_entry(&ctx);
        app.quick_entry.destination = Destination::Side;
        app.quick_entry.text = "Quick side question".into();
        app.dispatch_quick_entry(&ctx, DispatchAction::Stage, None);

        assert_eq!(app.agents.active, main_id);
        assert_eq!(app.draft, "Main chat unsent work");
        let side_id = app.docked_side_chat_target().expect("docked side chat");
        assert_eq!(app.agents.parked[&side_id].draft, "Quick side question");

        // 3. Stage into New Chat in a selected project folder with clipboard image!
        let proj_dir =
            std::env::temp_dir().join(format!("pui-quick-entry-proj-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&proj_dir).unwrap();
        let canonical_proj = sync::identity(&proj_dir);
        let icon_img =
            Attachment::from_bytes(include_bytes!("../../assets/icon.png")).expect("icon");

        app.open_quick_entry(&ctx);
        app.quick_entry.destination = Destination::New;
        app.quick_entry.target_project = proj_dir.clone();
        app.quick_entry.text = "Bootstrap new feature".into();
        app.quick_entry
            .set_test_clipboard(ClipboardPayload::Image(icon_img));
        app.quick_entry.attach_clipboard = true;
        app.quick_entry.capture_clipboard();
        app.dispatch_quick_entry(&ctx, DispatchAction::Stage, None);

        assert_ne!(app.agents.active, main_id);
        assert!(app.new_chat);
        assert_eq!(app.prefs.cwd, canonical_proj);
        assert_eq!(app.draft, "Bootstrap new feature");
        assert_eq!(app.draft_images.images().len(), 1);

        let _ = std::fs::remove_dir_all(&proj_dir);
    }
}
