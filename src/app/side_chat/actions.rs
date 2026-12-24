//! Full transcript actions keep their originating conversation while embedded.
use super::*;

const MAX_DIFF_CONTEXT_BYTES: usize = 24 * 1024;

#[derive(Clone, Default)]
pub(in crate::app) struct SideChatDiffRequest {
    pub label: String,
    pub text: String,
    pub prompt: Option<String>,
    pub auto_send: bool,
}

pub(in crate::app) fn bounded_diff_excerpt(source: &str) -> String {
    if source.len() <= MAX_DIFF_CONTEXT_BYTES {
        return source.to_owned();
    }
    let mut end = MAX_DIFF_CONTEXT_BYTES;
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[Context excerpt limited to 24 KiB]", &source[..end])
}

pub(in crate::app) fn queue_diff_ask(ctx: &egui::Context, label: &str, source: &str) {
    let text = bounded_diff_excerpt(source);
    if text.trim().is_empty() {
        return;
    }
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new("pui-side-chat-diff-request"),
            SideChatDiffRequest {
                label: label
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(512)
                    .collect(),
                text,
                prompt: None,
                auto_send: false,
            },
        );
    });
}

pub(in crate::app) fn queue_diff_walkthrough(
    ctx: &egui::Context,
    label: &str,
    source: &str,
    prompt: &str,
) {
    let text = bounded_diff_excerpt(source);
    if text.trim().is_empty() {
        return;
    }
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new("pui-side-chat-diff-request"),
            SideChatDiffRequest {
                label: label
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(512)
                    .collect(),
                text,
                prompt: Some(prompt.chars().filter(|c| *c != '\r').take(4000).collect()),
                auto_send: true,
            },
        );
    });
}

impl Pui {
    pub(in crate::app) fn ensure_docked_side_chat_preserving_main(&mut self) -> Option<String> {
        self.side_chat.pairs.retain(|(a, b)| {
            self.agents.nodes.contains_key(a) && self.agents.nodes.contains_key(b)
        });
        let origin_raw = self.ensure_agent();
        let root = self
            .side_chat
            .pairs
            .iter()
            .rev()
            .find(|(_, side)| side == &origin_raw)
            .map(|(main, _)| main.clone())
            .unwrap_or_else(|| origin_raw.clone());
        if let Some(existing) = self.side_chat.pairs.iter().rev().find_map(|(main, side)| {
            ((main == &origin_raw || main == &root)
                && side != &self.agents.active
                && self.agents.parked.contains_key(side)
                && self
                    .agents
                    .nodes
                    .get(side)
                    .is_some_and(|node| !node.stopped))
            .then(|| side.clone())
        }) {
            self.side_chat.docked = true;
            self.side_chat.preview_open = true;
            self.side_chat.focus = true;
            self.focus_composer = false;
            return Some(existing);
        }
        if !self.side_chat_creation_allowed_with_options(false) {
            return None;
        }
        let permission = match self.active_permission() {
            settings::PermissionMode::Bypass => match self.prefs.settings.permission {
                settings::PermissionMode::Bypass => settings::PermissionMode::Auto,
                mode => mode,
            },
            mode => mode,
        };
        let cwd = self.prefs.cwd.clone();
        // Park the active main chat intact first so main draft, cards, and images stay untouched.
        let main = self.take_chat();
        self.agents.active.clear();
        let background = self.agents.background;
        self.agents.background = true;
        let side = self.ensure_agent();
        self.agents.background = background;
        self.agents.nodes.get_mut(&side).unwrap().permission = Some(permission);
        self.new_chat = true;
        self.loading_chat = true;
        self.seed_model_catalog();
        #[cfg(not(test))]
        {
            self.client = Some(rpc::Client::start_with(
                &cwd,
                None,
                self.ctx.clone(),
                rpc::Launch {
                    settings: self.agent_settings(&side).payload(),
                    ..Default::default()
                },
            ));
        }
        #[cfg(test)]
        {
            self.client = Some(rpc::Client::stub());
        }
        for kind in [
            "get_state",
            "get_available_models",
            "get_available_thinking_levels",
            "get_entries",
            "get_commands",
            "get_session_stats",
        ] {
            self.send(protocol::command(kind));
        }
        self.state.session_name = "Side chat".into();
        self.agents.nodes.get_mut(&side).unwrap().name = "Side chat".into();
        let chat = self.take_chat();
        self.agents.parked.insert(side.clone(), chat);
        self.agents.active = origin_raw;
        self.prefs.cwd = cwd;
        self.put_chat(main);
        self.side_chat.pairs.push((root, side.clone()));
        self.side_chat.docked = true;
        self.side_chat.preview_open = true;
        self.side_chat.focus = true;
        self.focus_composer = false;
        Some(side)
    }

    pub(in crate::app) fn ask_in_side_chat(
        &mut self,
        label: &str,
        context_text: &str,
        prompt: Option<&str>,
        auto_send: bool,
    ) -> bool {
        let Some(side) = self.ensure_docked_side_chat_preserving_main() else {
            return false;
        };
        let Some(mut chat) = self.agents.parked.remove(&side) else {
            return false;
        };
        let bounded = bounded_diff_excerpt(context_text);
        if let Err(error) = context_capture::append_card_to_draft(
            &mut chat.context_chips,
            &chat.draft,
            label,
            &bounded,
        ) {
            chat.state.error = Some(error.into());
            self.agents.parked.insert(side, chat);
            return false;
        }
        if let Some(prompt) = prompt.filter(|p| !p.trim().is_empty()) {
            context_capture::append_question_to_draft(
                &mut chat.context_chips,
                &mut chat.draft,
                prompt,
            );
        }
        self.agents.parked.insert(side.clone(), chat);

        // Reveal the docked side chat without disturbing the main chat's draft or run.
        self.inspector_panel = false;
        self.changes.set_expanded(false);
        self.pr_pane.close();
        self.background_tasks.open = false;
        self.prefs.hide_inspector = false;
        self.side_chat.docked = true;
        self.side_chat.preview_open = true;
        self.side_chat.focus = true;
        self.focus_composer = false;

        if auto_send {
            if let Some(side_chat) = self.agents.parked.remove(&side) {
                let active = self.agents.active.clone();
                let main = self.take_chat();
                let main_focus = self.focus_composer;
                self.agents.active = side.clone();
                self.put_chat(side_chat);
                let ready_now = !self.loading_chat
                    && self.connected
                    && self.ultracode_ready
                    && self.state.ready();
                if ready_now {
                    self.side_chat.rendering = true;
                    let ctx = self.ctx.clone();
                    self.submit(&ctx);
                    self.side_chat.rendering = false;
                } else {
                    self.side_chat.pending_auto_send = Some(side.clone());
                }
                let side_chat = self.take_chat();
                self.agents.parked.insert(side, side_chat);
                self.agents.active = active;
                self.put_chat(main);
                self.focus_composer = main_focus;
            }
        }
        self.ctx.request_repaint();
        true
    }

    pub(in crate::app) fn collect_side_chat_diff_request(&mut self) {
        let Some(req) = self.ctx.data_mut(|data| {
            data.remove_temp::<SideChatDiffRequest>(egui::Id::new("pui-side-chat-diff-request"))
        }) else {
            return;
        };
        self.ask_in_side_chat(&req.label, &req.text, req.prompt.as_deref(), req.auto_send);
    }

    pub(in crate::app) fn side_chat_visible(&self) -> bool {
        !self.factory.open
            && !self.pr_pane.open
            && !self.background_tasks.open
            && !self.settings_open
            && !self.tasks.open
            && !self.kanban.open
            && !self.automation.open
            && !self.terminals.is_open()
            && !self.inspector_panel
    }
    pub(in crate::app) fn side_chat_gallery_viewer(&mut self, ctx: &egui::Context) -> bool {
        let Some(target) = self.docked_side_chat_target() else {
            return false;
        };
        self.agents
            .parked
            .get_mut(&target)
            .is_some_and(|chat| chat.show_galleries(ctx))
    }

    pub(in crate::app) fn side_composer_formatting_available(&self, ctx: &egui::Context) -> bool {
        !self.settings_open
            && !self.search_open
            && !self.quick_entry.is_open()
            && !self.kanban.open
            && !self.automation.open
            && !self.deletion.confirming()
            && !self.agents.close_prompt
            && !self.history_view.is_open()
            && self.docked_side_chat_target().is_some_and(|target| {
                ctx.memory(|memory| {
                    memory.has_focus(egui::Id::new(("btw-editor", target.as_str())))
                }) && self
                    .agents
                    .parked
                    .get(&target)
                    .is_some_and(|chat| chat.state.dialogs.is_empty())
            })
    }
    pub(in crate::app) fn format_side_composer(
        &mut self,
        ctx: &egui::Context,
        format: composer_text::Format,
    ) -> bool {
        let Some(target) = self
            .docked_side_chat_target()
            .filter(|_| self.side_composer_formatting_available(ctx))
        else {
            return false;
        };
        let Some(chat) = self.agents.parked.remove(&target) else {
            return false;
        };
        let main = self.take_chat();
        self.put_chat(chat);
        let owner = composer_text::set_owner(Some(target.clone()));
        self.context_chips.clear();
        composer_text::format(ctx, &mut self.draft, format);
        composer_text::set_owner(owner);
        let chat = self.take_chat();
        self.agents.parked.insert(target, chat);
        self.put_chat(main);
        true
    }

    pub(super) fn side_chat_owns_editor(&self, ctx: &egui::Context, target: &str) -> bool {
        let id = egui::Id::new(("btw-editor", target));
        ctx.memory(|memory| memory.has_focus(id) || memory.had_focus_last_frame(id))
    }

    pub(super) fn side_transcript_action(&mut self, ctx: &egui::Context) {
        let Some(action) = self.transcript.action.take() else {
            return;
        };
        match action {
            crate::transcript::TranscriptAction::Continue(_) => {}
            crate::transcript::TranscriptAction::Open(target) => {
                if let Err(error) = self.files.open_target(ctx, &self.prefs.cwd, &target) {
                    self.state.notice = Some(error);
                } else {
                    self.inspector_panel = false;
                }
            }
            crate::transcript::TranscriptAction::ViewSource(target) => {
                let path = PathBuf::from(&target);
                let path = if path.is_absolute() {
                    path
                } else {
                    self.prefs.cwd.join(path)
                };
                if let Err(error) =
                    self.files
                        .open_workspace_source(ctx, &self.prefs.cwd, &path, None)
                {
                    self.state.notice = Some(error);
                } else {
                    self.inspector_panel = false;
                }
            }
            crate::transcript::TranscriptAction::OpenVisual { id, title, html } => {
                self.files
                    .open_visual_html(ctx, &self.prefs.cwd, &id, &title, &html);
                self.inspector_panel = false;
                self.background_tasks.open = false;
            }
            crate::transcript::TranscriptAction::OpenWorkflow(id) => {
                if self.background_tasks.workflows.iter().any(|w| w.id == id)
                    || id.starts_with("wf-")
                {
                    self.open_background_tasks_panel(None, None);
                } else {
                    self.open_task_from_board(id, None);
                }
            }
            crate::transcript::TranscriptAction::OpenAgent(id) => {
                self.view_agent(&id);
            }
            crate::transcript::TranscriptAction::RunInTerminal(command) => {
                self.run_in_terminal(ctx, &command);
            }
        }
        ctx.request_repaint();
    }

    /// Global attachment routing runs before either composer is rendered.
    pub(in crate::app) fn side_chat_image_inputs(&mut self, ctx: &egui::Context) -> bool {
        self.poll_image_inputs(ctx);
        let Some(target) = self.docked_side_chat_target() else {
            return false;
        };
        let side_rect =
            ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::new("side-chat-input-rect")));
        let dropping = ctx.input(|input| !input.raw.dropped_files.is_empty());
        let drop_in_side = ctx.input(|input| {
            input
                .pointer
                .latest_pos()
                .is_some_and(|pos| side_rect.is_some_and(|rect| rect.contains(pos)))
        });
        let owns = self.side_chat_visible()
            && if dropping {
                drop_in_side
            } else {
                self.side_chat_owns_keyboard(ctx)
            };
        let Some(chat) = self.agents.parked.remove(&target) else {
            return false;
        };
        let main = self.take_chat();
        let focus = self.focus_composer;
        self.focus_composer = false;
        self.put_chat(chat);
        let previous_owner = composer_text::set_owner(Some(target.clone()));
        if owns {
            self.image_inputs(ctx);
        } else {
            self.poll_image_inputs(ctx);
        }
        composer_text::set_owner(previous_owner);
        self.side_chat.focus |= self.focus_composer;
        let chat = self.take_chat();
        self.agents.parked.insert(target, chat);
        self.put_chat(main);
        self.focus_composer = focus;
        owns
    }
}
