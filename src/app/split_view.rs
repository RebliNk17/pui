//! Side-by-side split session view for inspecting and steering a secondary session
//! without switching the primary active chat.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub const MIN_SPLIT_WINDOW_WIDTH: f32 = 900.0;

#[derive(Default)]
pub(super) struct SplitView {
    pub(super) open: bool,
    pub(super) target_agent: Option<String>,
    pub(super) drafts: BTreeMap<String, String>,
    pub(super) picker_open: bool,
    pub(super) picker_anchor: Option<egui::Rect>,
    pub(super) focus_input: bool,
    pub(super) last_error: Option<String>,
}

enum SplitAction {
    None,
    Swap,
    Focus,
    Close,
    TogglePicker(egui::Rect),
    Send(String),
    StopSecondary,
}

impl SplitView {
    pub(super) fn is_pinned(&self, agent_id: &str) -> bool {
        self.open && self.target_agent.as_deref() == Some(agent_id)
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.picker_open = false;
        self.last_error = None;
    }

    pub(super) fn forget_agents(&mut self, ids: &BTreeSet<String>) {
        self.drafts.retain(|id, _| !ids.contains(id));
        if self
            .target_agent
            .as_ref()
            .is_some_and(|id| ids.contains(id))
        {
            self.target_agent = None;
            self.open = false;
            self.last_error = None;
        }
    }
}

pub fn split_view_supported(ctx: &egui::Context) -> bool {
    ctx.screen_rect().width() >= MIN_SPLIT_WINDOW_WIDTH
}

impl Pui {
    pub(in crate::app) fn split_view_visible(&self, ctx: &egui::Context) -> bool {
        if self.factory.open || !self.split_view.open || !split_view_supported(ctx) {
            return false;
        }
        let Some(target) = self.split_view.target_agent.as_deref() else {
            return false;
        };
        target != self.agents.active
            && self.agents.nodes.contains_key(target)
            && self.agents.parked.contains_key(target)
            && !self.deletion.deleting_agent(target)
    }

    pub(in crate::app) fn split_view_owns_keyboard(&self, ctx: &egui::Context) -> bool {
        if !self.split_view_visible(ctx) {
            return false;
        }
        let Some(target) = self.split_view.target_agent.as_deref() else {
            return false;
        };
        let input_id = egui::Id::new(("split-view-composer", target));
        ctx.memory(|m| m.has_focus(input_id) || m.had_focus_last_frame(input_id))
    }

    pub(in crate::app) fn open_agent_in_split(&mut self, agent_id: &str) -> bool {
        if agent_id.is_empty() || !self.agents.nodes.contains_key(agent_id) {
            return false;
        }
        if agent_id == self.agents.active {
            self.state.notice = Some("This session is already open in the primary pane.".into());
            return false;
        }
        if !self.agents.parked.contains_key(agent_id) {
            return false;
        }
        // Kick off an off-thread history preview load if this parked chat has a saved
        // session file on disk and no loaded messages yet.
        if let Some(path) = self.agents.nodes.get(agent_id).and_then(|n| n.path.clone())
            && let Some(chat) = self.agents.parked.get_mut(agent_id)
            && chat.state.messages.is_empty()
            && chat.preview.is_none()
            && chat.client.is_none()
            && path.is_file()
        {
            let (tx, rx) = mpsc::channel();
            chat.preview = Some(rx);
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::history::load(&path));
                ctx.request_repaint();
            });
        }
        self.kanban.open = false;
        self.factory.open = false;
        self.automation.open = false;
        self.split_view.target_agent = Some(agent_id.to_owned());
        self.split_view.open = true;
        self.split_view.picker_open = false;
        self.split_view.last_error = None;
        true
    }

    pub(in crate::app) fn open_session_in_split(&mut self, session: Session) -> bool {
        if self
            .state
            .session_file
            .as_deref()
            .is_some_and(|p| sidebar_tree::same_path(std::path::Path::new(p), &session.path))
        {
            self.state.notice = Some("This session is already open in the primary pane.".into());
            return false;
        }
        let agent_id = if let Some(existing) = self.agent_for_path(&session.path) {
            existing
        } else {
            self.ensure_agent();
            self.agents.next += 1;
            let id = format!("agent-{}", self.agents.next);
            let mut chat = agents::Chat::default();
            chat.state.session_name = session.title.clone();
            chat.state.session_file = Some(session.path.display().to_string());
            if !self.demo && session.path.is_file() {
                let (tx, rx) = mpsc::channel();
                chat.preview = Some(rx);
                let path = session.path.clone();
                let ctx = self.ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(crate::history::load(&path));
                    ctx.request_repaint();
                });
            }
            self.agents.nodes.insert(
                id.clone(),
                agents::Node {
                    factory_owner: None,
                    id: id.clone(),
                    parent: None,
                    name: session.title,
                    cwd: session.cwd,
                    path: Some(session.path),
                    access: "workspace".into(),
                    permission: None,
                    status: "Saved".into(),
                    last_activity: Some(session.modified),
                    created: session.created,
                    children: Vec::new(),
                    stopped: false,
                    reported: true,
                    needs_report: false,
                    settled: true,
                    launch: None,
                    failure: None,
                    result: None,
                    report_summary: None,
                    task: String::new(),
                    depends: Vec::new(),
                    setup: None,
                    worktree: None,
                    cloud_host: None,
                    cloud_repo: None,
                    background: false,
                    workflow_id: None,
                    model: None,
                    finished_at: None,
                },
            );
            self.agents.parked.insert(id.clone(), chat);
            id
        };
        self.open_agent_in_split(&agent_id)
    }

    pub(in crate::app) fn poll_split_view(&mut self) {
        let Some(target) = self.split_view.target_agent.clone() else {
            return;
        };
        if target == self.agents.active || !self.agents.nodes.contains_key(&target) {
            if target == self.agents.active {
                self.split_view.open = false;
            }
            return;
        }
        if let Some(chat) = self.agents.parked.get_mut(&target)
            && let Some(preview_res) = chat.preview.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            chat.preview = None;
            if let Ok(preview) = preview_res {
                chat.partial = preview.partial;
                chat.state.messages = preview.messages;
                chat.state.outputs_revision = chat.state.outputs_revision.wrapping_add(1);
            }
        }
    }

    pub(in crate::app) fn swap_split_view(&mut self) -> bool {
        let Some(target) = self.split_view.target_agent.clone() else {
            return false;
        };
        if target == self.agents.active
            || !self.agents.nodes.contains_key(&target)
            || !self.agents.parked.contains_key(&target)
        {
            return false;
        }
        let previous_primary = self.ensure_agent();
        self.view_agent(&target);
        if self.agents.active == target && self.agents.parked.contains_key(&previous_primary) {
            self.split_view.target_agent = Some(previous_primary);
            self.split_view.open = true;
            self.split_view.last_error = None;
            true
        } else {
            false
        }
    }

    pub(in crate::app) fn focus_split_view(&mut self) -> bool {
        let Some(target) = self.split_view.target_agent.clone() else {
            return false;
        };
        self.split_view.close();
        self.view_agent(&target);
        self.agents.active == target
    }

    pub(in crate::app) fn send_to_split_agent(
        &mut self,
        target_id: &str,
        raw_text: &str,
    ) -> Result<(), String> {
        let text = raw_text.trim();
        if text.is_empty() {
            return Ok(());
        }
        if self.demo {
            return Err("Split view preview cannot send model prompts.".into());
        }
        if target_id == self.agents.active {
            return Err("Target session is already active in the primary pane.".into());
        }
        if self.deletion.deleting_agent(target_id)
            || self.agents.exiting
            || self.agents.permission_changes.contains_key(target_id)
        {
            return Err(
                "Wait for the secondary session's current state transition to finish.".into(),
            );
        }
        let Some(node_snapshot) = self.agents.nodes.get(target_id).map(|n| {
            (
                n.cwd.clone(),
                n.path.clone(),
                n.launch.clone(),
                n.setup.is_some(),
                n.parent.is_some(),
            )
        }) else {
            return Err("Secondary session is no longer available.".into());
        };
        let (cwd, session_path, saved_launch, setup_pending, is_worker) = node_snapshot;
        if setup_pending {
            return Err("Secondary worktree is still being prepared; send once ready.".into());
        }
        if let Some(ref path) = session_path {
            match self.sync.claim(path) {
                Ok(true) => {}
                Ok(false) => {
                    return Err(
                        "Another Pui window currently owns this session; switch to that window to send messages."
                            .into(),
                    );
                }
                Err(err) => return Err(err),
            }
        }

        if self.agents.idle.dormant.contains(target_id) {
            self.wake_idle_agent(target_id)?;
        }

        let needs_client = self
            .agents
            .parked
            .get(target_id)
            .is_some_and(|c| c.client.is_none());
        if needs_client {
            let mut launch = saved_launch.unwrap_or_default();
            launch.settings = self.agent_settings(target_id).payload();
            launch.family_notes_dir = self.family_notes_dir(target_id);
            launch.worker = is_worker;
            #[cfg(not(test))]
            let mut client =
                rpc::Client::start_with(&cwd, session_path.as_deref(), self.ctx.clone(), launch);
            #[cfg(test)]
            let mut client = {
                let _ = (cwd, launch);
                rpc::Client::stub()
            };
            for kind in [
                "get_state",
                "get_available_models",
                "get_available_thinking_levels",
                "get_commands",
            ] {
                let _ = client.send(protocol::command(kind));
            }
            if session_path.is_some() {
                let _ = client.send(protocol::command("get_entries"));
            }
            if let Some(chat) = self.agents.parked.get_mut(target_id) {
                chat.client = Some(client);
                chat.connected = true;
            }
        }

        let delivery_mode = self.prefs.settings.delivery;
        let chat = self
            .agents
            .parked
            .get_mut(target_id)
            .ok_or("Secondary session is unavailable.")?;
        let is_ready = chat.state.ready();
        let kind = if is_ready { "prompt" } else { "steer" };
        let waiting_msg = run_status::WaitingMessage {
            text: text.to_owned(),
            images: Vec::new(),
            mode: if is_ready {
                delivery_mode
            } else {
                settings::DeliveryMode::Steer
            },
        };
        let record = waiting_msg.rpc_record(kind);
        let client = chat
            .client
            .as_mut()
            .ok_or("Secondary session is not connected.")?;
        let req_id = client.enqueue(record)?;

        let observed = chat
            .state
            .messages
            .iter()
            .filter(|m| m.role == "user" && m.text == text)
            .count();
        chat.state.pending_messages.push(protocol::PendingMessage {
            id: req_id.clone(),
            text: text.to_owned(),
            images: Vec::new(),
            status: protocol::DeliveryStatus::Sending,
            observed,
        });
        chat.deliveries.push(run_status::Delivery {
            id: req_id,
            path: chat.state.session_file.as_ref().map(PathBuf::from),
            message: waiting_msg,
            window: None,
        });
        if is_ready {
            chat.state.pending = true;
            chat.new_chat = false;
        }
        chat.state.error = None;

        if let Some(node) = self.agents.nodes.get_mut(target_id) {
            node.stopped = false;
            node.settled = false;
            node.failure = None;
            node.last_activity = Some(std::time::SystemTime::now());
            if is_ready {
                node.status = "Working…".into();
            }
        }
        self.ctx.request_repaint();
        Ok(())
    }

    pub(in crate::app) fn split_view_picker_popup(&mut self, ctx: &egui::Context) {
        if !self.split_view.picker_open || !split_view_supported(ctx) {
            return;
        }
        let Some(anchor) = self.split_view.picker_anchor else {
            self.split_view.picker_open = false;
            return;
        };
        let colors = theme::palette(ctx);
        let active = self.agents.active.clone();

        // Collect live parked agents (excluding background tasks & primary active).
        let mut live_candidates: Vec<(String, String, String)> = self
            .agents
            .nodes
            .values()
            .filter(|n| n.id != active && !n.background && self.agents.parked.contains_key(&n.id))
            .map(|n| {
                let title = self
                    .agents
                    .parked
                    .get(&n.id)
                    .and_then(|c| c.state.chat_title())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| n.name.clone());
                (n.id.clone(), title, n.status.clone())
            })
            .collect();
        live_candidates.sort_by(|a, b| a.0.cmp(&b.0));

        // Collect recent saved sessions not already in `live_candidates` or active.
        let active_path = self.state.session_file.as_deref().map(PathBuf::from);
        let recent_sessions: Vec<Session> = self
            .sessions
            .iter()
            .filter(|s| {
                active_path
                    .as_deref()
                    .is_none_or(|ap| !sidebar_tree::same_path(ap, &s.path))
                    && self.agent_for_path(&s.path).is_none()
            })
            .take(8)
            .cloned()
            .collect();

        let mut pick_agent: Option<String> = None;
        let mut pick_session: Option<Session> = None;
        let mut close_popup = false;

        let popup_width = 280.0_f32;
        let screen = ctx.screen_rect();
        let x = anchor
            .left()
            .min(screen.right() - popup_width - 12.0)
            .max(12.0);
        let pos = egui::pos2(x, anchor.bottom() + 6.0);
        let area = egui::Area::new(egui::Id::new("split-view-picker-popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                prompt_ui::popup(ctx).show(ui, |ui| {
                    ui.set_width(popup_width);
                    ui.horizontal(|ui| {
                        prompt_ui::compact_heading(ui, "Open in split view");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if prompt_ui::icon_action(ui, Icon::Close, "Close", true).clicked() {
                                close_popup = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("split-picker-scroll")
                        .max_height(280.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if live_candidates.is_empty() && recent_sessions.is_empty() {
                                ui.label(theme::small(
                                    ui,
                                    "No other sessions yet. Right-click any session in the sidebar or launch parallel attempts to compare side by side.",
                                ));
                            }
                            if !live_candidates.is_empty() {
                                ui.label(
                                    RichText::new("LIVE SESSIONS")
                                        .size(10.0)
                                        .strong()
                                        .color(colors.dim),
                                );
                                for (id, title, status) in &live_candidates {
                                    if prompt_ui::option(
                                        ui,
                                        title,
                                        status,
                                        self.split_view.target_agent.as_deref() == Some(id.as_str()),
                                    )
                                    .clicked()
                                    {
                                        pick_agent = Some(id.clone());
                                    }
                                }
                                if !recent_sessions.is_empty() {
                                    ui.add_space(4.0);
                                }
                            }
                            if !recent_sessions.is_empty() {
                                ui.label(
                                    RichText::new("RECENT SESSIONS")
                                        .size(10.0)
                                        .strong()
                                        .color(colors.dim),
                                );
                                for sess in &recent_sessions {
                                    let sub = sessions::project_name(&sess.project);
                                    if prompt_ui::option(ui, &sess.title, &sub, false).clicked() {
                                        pick_session = Some(sess.clone());
                                    }
                                }
                            }
                        });
                });
            });

        let escape_pressed =
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let outside_clicked = ctx.input(|i| i.pointer.any_pressed())
            && ctx.input(|i| {
                i.pointer
                    .interact_pos()
                    .is_some_and(|p| !area.response.rect.contains(p) && !anchor.contains(p))
            });
        if escape_pressed || outside_clicked {
            close_popup = true;
        }

        if let Some(id) = pick_agent {
            self.open_agent_in_split(&id);
        } else if let Some(sess) = pick_session {
            self.open_session_in_split(sess);
        } else if close_popup {
            self.split_view.picker_open = false;
        }
    }

    pub(in crate::app) fn split_view_panel(&mut self, ctx: &egui::Context) -> bool {
        if !self.split_view_visible(ctx) {
            return false;
        }
        let Some(target_id) = self.split_view.target_agent.clone() else {
            return false;
        };
        let colors = theme::palette(ctx);
        let available = ctx.available_rect().width();
        let default_w = (available * 0.45).clamp(340.0, 680.0);
        let max_w = (available - 340.0).max(320.0);
        let mut action = SplitAction::None;

        egui::SidePanel::right("split-session-pane")
            .default_width(default_w)
            .width_range(320.0..=max_w)
            .resizable(true)
            .show_separator_line(true)
            .frame(egui::Frame::new().fill(colors.bg))
            .show(ctx, |ui| {
                #[cfg(test)]
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new("split-view-pane-rect"), ui.max_rect());
                });
                action = self.render_split_view_contents(ui, &target_id);
            });

        match action {
            SplitAction::None => {}
            SplitAction::Swap => {
                self.swap_split_view();
            }
            SplitAction::Focus => {
                self.focus_split_view();
            }
            SplitAction::Close => {
                self.split_view.close();
            }
            SplitAction::TogglePicker(anchor) => {
                self.split_view.picker_anchor = Some(anchor);
                self.split_view.picker_open = !self.split_view.picker_open;
            }
            SplitAction::Send(text) => match self.send_to_split_agent(&target_id, &text) {
                Ok(()) => {
                    self.split_view.drafts.remove(&target_id);
                    self.split_view.last_error = None;
                    self.split_view.focus_input = true;
                }
                Err(err) => {
                    self.split_view.last_error = Some(err);
                }
            },
            SplitAction::StopSecondary => {
                self.stop_agent_tree(&target_id);
            }
        }
        true
    }

    fn render_split_view_contents(&mut self, ui: &mut egui::Ui, target_id: &str) -> SplitAction {
        let colors = theme::palette(ui.ctx());
        let mut action = SplitAction::None;

        let (title, status_label, dot_color, is_busy, has_dialogs, branch_hint) = {
            let Some(node) = self.agents.nodes.get(target_id) else {
                return SplitAction::Close;
            };
            let Some(chat) = self.agents.parked.get(target_id) else {
                return SplitAction::Close;
            };
            let title = chat
                .state
                .chat_title()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| {
                    if node.name.trim().is_empty() {
                        target_id.to_owned()
                    } else {
                        node.name.clone()
                    }
                });
            let dialogs = !chat.state.dialogs.is_empty();
            let busy = !chat.state.ready();
            let (status_label, dot_color) = if node.failure.is_some() {
                ("Failed".to_owned(), colors.red)
            } else if dialogs {
                ("Waiting for input".to_owned(), colors.amber)
            } else if node.setup_pending() {
                ("Preparing worktree".to_owned(), colors.accent)
            } else if busy {
                ("Working…".to_owned(), colors.accent)
            } else if node.stopped {
                ("Stopped".to_owned(), colors.dim)
            } else {
                ("Idle".to_owned(), colors.green)
            };
            let branch = node
                .worktree
                .as_ref()
                .and_then(|wt| wt.file_name().and_then(|n| n.to_str()).map(str::to_owned));
            (title, status_label, dot_color, busy, dialogs, branch)
        };

        // 1. Live Header (42px Quiet Mac bar: clickable session title + hover-only vector actions)
        let header_rect_id = egui::Id::new("split-view-header-rect");
        let header_focus_id = egui::Id::new("split-view-header-focus");
        let pointer_in_header = ui
            .ctx()
            .data(|d| d.get_temp::<egui::Rect>(header_rect_id))
            .is_some_and(|r| {
                ui.ctx()
                    .input(|i| i.pointer.hover_pos().is_some_and(|p| r.contains(p)))
            });
        let header_focused = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(header_focus_id))
            .unwrap_or(false);
        let header_hot = pointer_in_header || header_focused || self.split_view.picker_open;
        let mut any_header_focus = false;

        let header_panel = egui::TopBottomPanel::top("split-view-header")
            .exact_height(42.0)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 0)))
            .show_inside(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let close_resp = split_header_icon_button(
                        ui,
                        Icon::Close,
                        "Close split view",
                        if header_hot { colors.muted } else { colors.dim },
                    );
                    any_header_focus |= close_resp.has_focus();
                    if close_resp.clicked() {
                        action = SplitAction::Close;
                    }
                    if header_hot {
                        let focus_resp = split_header_icon_button(
                            ui,
                            Icon::Expand,
                            "Make primary chat",
                            colors.muted,
                        );
                        any_header_focus |= focus_resp.has_focus();
                        if focus_resp.clicked() {
                            action = SplitAction::Focus;
                        }
                        let swap_resp = split_header_icon_button(
                            ui,
                            Icon::Sort,
                            "Swap sides",
                            colors.muted,
                        );
                        any_header_focus |= swap_resp.has_focus();
                        if swap_resp.clicked() {
                            action = SplitAction::Swap;
                        }
                    }

                    ui.add_space(4.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                        let avail_w = ui.available_width().max(40.0);
                        let (title_rect, title_resp) =
                            ui.allocate_exact_size(Vec2::new(avail_w, 28.0), Sense::click());
                        any_header_focus |= title_resp.has_focus();
                        let title_hot = title_resp.hovered()
                            || title_resp.has_focus()
                            || self.split_view.picker_open;
                        if title_hot {
                            ui.painter().rect_filled(
                                title_rect,
                                6,
                                colors.hover.gamma_multiply(0.65),
                            );
                        }
                        let p = ui.painter();
                        p.circle_filled(
                            egui::pos2(title_rect.left() + 8.0, title_rect.center().y),
                            3.5,
                            dot_color,
                        );
                        let status_galley = p.layout_no_wrap(
                            status_label.clone(),
                            FontId::proportional(10.5),
                            colors.muted,
                        );
                        let show_status = status_galley.size().x + 88.0 <= title_rect.width();
                        let right_reserve = if show_status {
                            status_galley.size().x + 12.0
                        } else {
                            6.0
                        };
                        let title_left = title_rect.left() + 18.0;
                        let title_max_w =
                            (title_rect.right() - right_reserve - 16.0 - title_left).max(16.0);
                        let mut title_job = egui::text::LayoutJob::simple_singleline(
                            title.clone(),
                            FontId::proportional(12.5),
                            colors.text,
                        );
                        title_job.wrap.max_width = title_max_w;
                        title_job.wrap.max_rows = 1;
                        title_job.wrap.break_anywhere = true;
                        title_job.wrap.overflow_character = Some('…');
                        let title_galley = p.layout_job(title_job);
                        let chev_x = title_left + title_galley.size().x + 8.0;
                        p.galley(
                            egui::pos2(
                                title_left,
                                title_rect.center().y - title_galley.size().y / 2.0,
                            ),
                            title_galley,
                            colors.text,
                        );
                        icons::chevron(
                            ui,
                            egui::Rect::from_center_size(
                                egui::pos2(chev_x, title_rect.center().y),
                                Vec2::splat(10.0),
                            ),
                            true,
                            if title_hot { colors.muted } else { colors.dim },
                        );
                        if show_status {
                            p.galley(
                                egui::pos2(
                                    title_rect.right() - status_galley.size().x - 6.0,
                                    title_rect.center().y - status_galley.size().y / 2.0,
                                ),
                                status_galley,
                                colors.muted,
                            );
                        }
                        let hover_meta = match &branch_hint {
                            Some(wt) => format!(
                                "{title} · {status_label} · worktree {wt}\nClick to switch secondary session"
                            ),
                            None => format!(
                                "{title} · {status_label}\nClick to switch secondary session"
                            ),
                        };
                        title_resp.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                format!("Switch secondary session: {title}"),
                            )
                        });
                        if title_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(hover_meta)
                            .clicked()
                        {
                            action = SplitAction::TogglePicker(title_rect);
                        }
                    });
                });
            });
        ui.ctx().data_mut(|d| {
            d.insert_temp(header_rect_id, header_panel.response.rect);
            d.insert_temp(header_focus_id, any_header_focus);
        });

        // 2. Compact Composer at the bottom of the split pane
        egui::TopBottomPanel::bottom("split-view-composer-panel")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(colors.bg)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show_inside(ui, |ui| {
                if let Some(err) = self.split_view.last_error.clone() {
                    egui::Frame::new()
                        .fill(colors.error_bg)
                        .corner_radius(6)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&err).size(11.0).color(colors.red));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icons::button(ui, Icon::Close, "Dismiss").clicked() {
                                        self.split_view.last_error = None;
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }

                let draft = self
                    .split_view
                    .drafts
                    .entry(target_id.to_owned())
                    .or_default();
                let input_id = egui::Id::new(("split-view-composer", target_id));
                let hint = if is_busy {
                    "Steer secondary session…"
                } else {
                    "Message secondary session…"
                };

                egui::Frame::new()
                    .fill(colors.sidebar)
                    .stroke(Stroke::new(1.0, colors.border))
                    .corner_radius(12)
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 8,
                        top: 8,
                        bottom: 6,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let right_buttons_w = if is_busy { 62.0 } else { 32.0 };
                            let text_w = (ui.available_width() - right_buttons_w - 6.0).max(60.0);
                            let edit_out = ui.add_sized(
                                [text_w, 28.0],
                                egui::TextEdit::multiline(draft)
                                    .id(input_id)
                                    .hint_text(hint)
                                    .font(FontId::proportional(13.0))
                                    .desired_rows(1)
                                    .frame(false)
                                    .return_key(egui::KeyboardShortcut::new(
                                        egui::Modifiers::SHIFT,
                                        egui::Key::Enter,
                                    )),
                            );
                            if self.split_view.focus_input {
                                edit_out.request_focus();
                                self.split_view.focus_input = false;
                            }
                            let enter_submit = edit_out.has_focus()
                                && ui.ctx().input(|i| {
                                    i.key_pressed(egui::Key::Enter) && !i.modifiers.shift
                                });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let can_send = !draft.trim().is_empty() && !self.demo;
                                let (send_rect, send_resp) =
                                    ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                                #[cfg(test)]
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(egui::Id::new("split-view-send-rect"), send_rect);
                                });
                                ui.painter().rect_filled(
                                    send_rect,
                                    8,
                                    if can_send {
                                        colors.accent
                                    } else {
                                        colors.surface
                                    },
                                );
                                icons::draw(
                                    ui,
                                    send_rect,
                                    Icon::ArrowUp,
                                    if can_send { colors.bg } else { colors.dim },
                                );
                                let send_label = if is_busy {
                                    "Steer secondary session"
                                } else {
                                    "Send to secondary session"
                                };
                                send_resp.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        can_send,
                                        send_label,
                                    )
                                });
                                let send_clicked = send_resp
                                    .on_hover_cursor(if can_send {
                                        egui::CursorIcon::PointingHand
                                    } else {
                                        egui::CursorIcon::Default
                                    })
                                    .on_hover_text(send_label)
                                    .clicked();
                                if (enter_submit || send_clicked) && can_send {
                                    action = SplitAction::Send(draft.clone());
                                }

                                if is_busy
                                    && icons::button(ui, Icon::Stop, "Stop secondary session")
                                        .clicked()
                                {
                                    action = SplitAction::StopSecondary;
                                }
                            });
                        });
                    });
            });

        // 3. Scrollable Read / Live Transcript Summary
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(colors.bg))
            .show_inside(ui, |ui| {
                if has_dialogs {
                    egui::Frame::new()
                        .fill(colors.amber.gamma_multiply(0.14))
                        .stroke(Stroke::new(1.0, colors.amber.gamma_multiply(0.45)))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .outer_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("Waiting for approval or input.")
                                        .size(11.5)
                                        .strong()
                                        .color(colors.amber),
                                );
                                if ui.small_button("Focus to review").clicked() {
                                    action = SplitAction::Focus;
                                }
                            });
                        });
                }

                let Some(chat) = self.agents.parked.get(target_id) else {
                    return;
                };

                egui::ScrollArea::vertical()
                    .id_salt(("split-view-transcript", target_id))
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width((ui.available_width() - 4.0).max(80.0));
                                ui.spacing_mut().item_spacing.y = 10.0;

                                if chat.state.messages.is_empty()
                                    && chat.state.pending_messages.is_empty()
                                {
                                    ui.label(theme::small(
                                        ui,
                                        if is_busy {
                                            "Starting turn in secondary session…"
                                        } else {
                                            "No messages in this session yet."
                                        },
                                    ));
                                    return;
                                }

                                for (msg_index, msg) in chat.state.messages.iter().enumerate() {
                                    render_split_message(ui, target_id, msg_index, msg);
                                }

                                for pending in &chat.state.pending_messages {
                                    if matches!(
                                        pending.status,
                                        protocol::DeliveryStatus::Handled
                                            | protocol::DeliveryStatus::Cancelled
                                    ) {
                                        continue;
                                    }
                                    egui::Frame::new()
                                        .fill(colors.surface)
                                        .stroke(Stroke::new(1.0, colors.border))
                                        .corner_radius(10)
                                        .inner_margin(egui::Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("You (sending…)")
                                                        .size(10.5)
                                                        .strong()
                                                        .color(colors.muted),
                                                );
                                            });
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&pending.text)
                                                        .size(12.5)
                                                        .color(colors.text),
                                                )
                                                .wrap(),
                                            );
                                        });
                                }

                                if is_busy {
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::Spinner::new().size(12.0).color(colors.accent),
                                        );
                                        ui.label(
                                            RichText::new("Working…")
                                                .size(11.5)
                                                .color(colors.muted),
                                        );
                                    });
                                }
                            });
                    });
            });

        action
    }
}

fn split_header_icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    rest_color: Color32,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let hot = response.hovered() || response.has_focus();
    if hot {
        ui.painter().rect_filled(rect, 6, colors.hover);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(1.0, colors.muted),
            egui::StrokeKind::Inside,
        );
    }
    icons::draw(ui, rect, icon, if hot { colors.text } else { rest_color });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip));
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn draw_tool_status_vector(ui: &mut egui::Ui, finished: bool, failed: bool) {
    let colors = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
    if !finished {
        ui.painter()
            .circle_filled(rect.center(), 3.0, colors.accent);
    } else if failed {
        ui.painter().circle_filled(rect.center(), 3.0, colors.red);
    } else {
        icons::draw(ui, rect, Icon::Check, colors.green);
    }
}

fn render_split_message(ui: &mut egui::Ui, target_id: &str, msg_index: usize, msg: &Message) {
    let colors = theme::palette(ui.ctx());
    let is_user = msg.role == "user";

    if is_user {
        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0, colors.border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("You").size(10.5).strong().color(colors.muted));
                if !msg.text.trim().is_empty() {
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(msg.text.trim()).size(12.5).color(colors.text),
                        )
                        .wrap()
                        .selectable(true),
                    );
                }
            });
        return;
    }

    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 5.0;

        if !msg.tools.is_empty() {
            let running_count = msg.tools.iter().filter(|t| !t.finished).count();
            let failed_count = msg.tools.iter().filter(|t| t.finished && t.failed).count();
            let tools_id = egui::Id::new(("split-msg-tools", target_id, msg_index));
            let mut open = ui
                .ctx()
                .data(|d| d.get_temp::<bool>(tools_id))
                .unwrap_or(running_count > 0);

            let count_label = if msg.tools.len() == 1 {
                "1 tool call".to_owned()
            } else {
                format!("{} tool calls", msg.tools.len())
            };
            let summary_text = if running_count > 0 {
                format!("{count_label} · {running_count} running")
            } else if failed_count > 0 {
                format!("{count_label} · {failed_count} failed")
            } else {
                count_label
            };
            let preview_tool = (!open).then(|| {
                msg.tools.last().map(|t| {
                    let detail = if !t.path.is_empty() {
                        t.path.as_str()
                    } else if !t.command.is_empty() {
                        t.command.as_str()
                    } else {
                        ""
                    };
                    if detail.is_empty() {
                        t.name.clone()
                    } else {
                        let short: String = detail.chars().take(36).collect();
                        format!("{} {}", t.name, short)
                    }
                })
            });

            let header = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(("split-tools-hdr", msg_index))
                        .layout(Layout::left_to_right(Align::Center))
                        .sense(Sense::click()),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (chev_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                        icons::chevron(ui, chev_rect, open, colors.dim);
                        draw_tool_status_vector(ui, running_count == 0, failed_count > 0);
                        ui.label(RichText::new(&summary_text).size(11.0).color(
                            if failed_count > 0 {
                                colors.red
                            } else {
                                colors.muted
                            },
                        ));
                        if let Some(Some(prev)) = preview_tool {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(prev).size(10.5).monospace().color(colors.dim),
                                )
                                .truncate(),
                            );
                        }
                    },
                )
                .response
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if header.clicked() {
                open = !open;
                ui.ctx().data_mut(|d| d.insert_temp(tools_id, open));
            }

            if open {
                egui::Frame::new()
                    .fill(colors.sidebar)
                    .stroke(Stroke::new(1.0, colors.border.gamma_multiply(0.7)))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for tool in &msg.tools {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                draw_tool_status_vector(ui, tool.finished, tool.failed);
                                ui.label(
                                    RichText::new(&tool.name)
                                        .size(11.0)
                                        .monospace()
                                        .strong()
                                        .color(colors.text),
                                );
                                let detail = if !tool.path.is_empty() {
                                    tool.path.as_str()
                                } else if !tool.command.is_empty() {
                                    tool.command.as_str()
                                } else {
                                    ""
                                };
                                if !detail.is_empty() {
                                    let short: String = detail.chars().take(60).collect();
                                    ui.label(
                                        RichText::new(short)
                                            .size(10.5)
                                            .monospace()
                                            .color(colors.muted),
                                    );
                                }
                            });
                        }
                    });
            }
        }

        if !msg.text.trim().is_empty() {
            crate::markdown::show(ui, msg.text.trim());
        }
        if let Some(err) = &msg.error {
            ui.add(egui::Label::new(RichText::new(err).size(11.5).color(colors.red)).wrap());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_two_sessions(ctx: &egui::Context) -> (Pui, String, String, Receiver<Value>) {
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.connected = true;
        app.client = Some(rpc::Client::stub());
        app.ultracode_ready = true;
        app.state.session_name = "Primary session".into();
        app.draft = "Primary unsent draft".into();
        let primary = app.ensure_agent();
        app.agents.nodes.get_mut(&primary).unwrap().name = "Primary session".into();

        app.agents.next += 1;
        let secondary = format!("agent-{}", app.agents.next);
        let (sec_client, _events_tx, sec_cmds) = rpc::Client::stub_with_commands();
        let mut sec_chat = agents::Chat::default();
        sec_chat.connected = true;
        sec_chat.client = Some(sec_client);
        sec_chat.state.session_name = "Secondary worker".into();
        sec_chat.state.messages = vec![
            Message {
                role: "user".into(),
                text: "Implement cache layer".into(),
                ..Default::default()
            },
            Message {
                role: "assistant".into(),
                text: "Added bounded LRU cache.".into(),
                tools: vec![protocol::Tool {
                    id: "t-1".into(),
                    name: "edit".into(),
                    path: "src/cache.rs".into(),
                    finished: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
        ];
        app.agents.nodes.insert(
            secondary.clone(),
            agents::Node {
                factory_owner: None,
                id: secondary.clone(),
                parent: Some(primary.clone()),
                name: "Secondary worker".into(),
                cwd: app.prefs.cwd.clone(),
                path: Some(PathBuf::from("/fixture/secondary.jsonl")),
                access: "worktree".into(),
                permission: Some(settings::PermissionMode::Auto),
                status: "Idle".into(),
                last_activity: None,
                created: None,
                children: Vec::new(),
                stopped: false,
                reported: true,
                needs_report: false,
                settled: true,
                launch: None,
                failure: None,
                result: None,
                report_summary: None,
                task: String::new(),
                depends: Vec::new(),
                setup: None,
                worktree: None,
                cloud_host: None,
                cloud_repo: None,
                background: false,
                workflow_id: None,
                model: None,
                finished_at: None,
            },
        );
        app.agents.parked.insert(secondary.clone(), sec_chat);

        (app, primary, secondary, sec_cmds)
    }

    #[test]
    fn split_view_sends_and_steers_secondary_agent_without_switching_primary_chat() {
        let ctx = egui::Context::default();
        let (mut app, primary, secondary, sec_cmds) = setup_two_sessions(&ctx);

        assert!(app.open_agent_in_split(&secondary));
        assert_eq!(app.agents.active, primary);
        assert!(app.split_view.is_pinned(&secondary));

        // 1. Idle secondary session receives `"prompt"` while primary stays active & keeps draft.
        app.send_to_split_agent(&secondary, "Add unit tests for eviction")
            .unwrap();
        assert_eq!(app.agents.active, primary);
        assert_eq!(app.draft, "Primary unsent draft");
        let cmd = sec_cmds.try_recv().expect("secondary prompt command");
        assert_eq!(cmd["type"], "prompt");
        assert_eq!(cmd["message"], "Add unit tests for eviction");

        // 2. Busy secondary session receives `"steer"` without switching primary chat.
        app.agents.parked.get_mut(&secondary).unwrap().state.busy = true;
        app.send_to_split_agent(&secondary, "Use BTreeMap instead of HashMap")
            .unwrap();
        assert_eq!(app.agents.active, primary);
        let steer_cmd = sec_cmds.try_recv().expect("secondary steer command");
        assert_eq!(steer_cmd["type"], "steer");
        assert_eq!(steer_cmd["message"], "Use BTreeMap instead of HashMap");
    }

    #[test]
    fn swap_focus_close_and_width_gate_behave_cleanly_in_light_and_dark_themes() {
        for mode in [theme::Theme::Dark, theme::Theme::Light] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            mode.apply(&ctx);
            let (mut app, primary, secondary, _) = setup_two_sessions(&ctx);
            app.open_agent_in_split(&secondary);

            // Narrow window (< 900px) hides split view cleanly.
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(780.0, 720.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    assert!(!app.split_view_panel(ctx));
                },
            );

            // Wide window (>= 900px) renders split view and keeps composer inside viewport.
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1200.0, 760.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    assert!(app.split_view_panel(ctx));
                },
            );
            let send_rect = ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("split-view-send-rect")))
                .expect("split composer send button");
            assert!(ctx.screen_rect().contains_rect(send_rect));

            // Swap exchanges primary and secondary sessions!
            assert!(app.swap_split_view());
            assert_eq!(app.agents.active, secondary);
            assert_eq!(
                app.split_view.target_agent.as_deref(),
                Some(primary.as_str())
            );

            // Focus promotes split session to primary and closes split view!
            assert!(app.focus_split_view());
            assert_eq!(app.agents.active, primary);
            assert!(!app.split_view.open);
        }
    }

    #[test]
    fn toolbar_button_and_saved_session_split_work_only_at_or_above_900px() {
        let ctx = egui::Context::default();
        let (mut app, primary, _, _) = setup_two_sessions(&ctx);
        let saved = Session {
            path: PathBuf::from("/fixture/saved-history.jsonl"),
            cwd: PathBuf::from("/fixture/project"),
            project: PathBuf::from("/fixture/project"),
            title: "Saved session".into(),
            created: None,
            modified: std::time::SystemTime::UNIX_EPOCH,
        };
        assert!(app.open_session_in_split(saved));
        assert_eq!(app.agents.active, primary);
        assert!(app.split_view.open);

        // Split view is sidebar-only (omitted from the top bar at all widths).
        for width in [840.0, 1040.0] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(width, 700.0),
                    )),
                    ..Default::default()
                },
                |ctx| app.top_bar(ctx),
            );
            assert!(
                ctx.data(|d| {
                    d.get_temp::<egui::Rect>(egui::Id::new("split-view-toolbar-button"))
                })
                .is_none(),
                "Split view toolbar icon should remain omitted at {width}px"
            );
        }
    }
}
