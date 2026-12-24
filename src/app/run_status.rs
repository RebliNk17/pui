use super::*;
#[cfg(test)]
mod continue_tests;
#[cfg(test)]
#[path = "send_now_tests.rs"]
mod send_now_tests;

/// Height of the queued drawer header and of each queued message.
const QUEUE_ROW: f32 = 30.0;
#[derive(Default, Clone, Serialize, Deserialize)]
pub(super) struct WaitingMessage {
    pub text: String,
    pub images: Vec<crate::media::Attachment>,
    pub mode: settings::DeliveryMode,
}
pub(super) struct Delivery {
    pub id: String,
    pub path: Option<PathBuf>,
    pub message: WaitingMessage,
    pub window: Option<String>,
}
impl WaitingMessage {
    pub(super) fn rpc_record(&self, kind: &str) -> Value {
        let images: Vec<_> = self
            .images
            .iter()
            .filter(|a| a.file.is_none())
            .map(crate::media::Attachment::to_json)
            .collect();
        let files: Vec<_> = self.images.iter().filter_map(|a| a.file.as_ref()).collect();
        let mut text = self.text.clone();
        if !files.is_empty() {
            text.push_str(crate::media::FILE_MARKER);
            text.push_str(&serde_json::to_string(&files).expect("file manifest"));
        }
        // steer() rejects extension commands. prompt() dispatches them before
        // queuing, while still steering expanded templates/skills during a run.
        if kind == "steer" && self.text.starts_with('/') {
            json!({"type":"prompt","streamingBehavior":"steer","message":text,"images":images})
        } else {
            json!({"type":kind,"message":text,"images":images})
        }
    }
}
pub(super) struct Interrupt {
    abort_id: String,
    receipt_id: String,
    message: WaitingMessage,
    queue_index: usize,
}
impl Pui {
    pub(super) fn can_continue_after_error(&self) -> bool {
        self.history_ready()
            && !self.deletion.confirming()
            && self
                .state
                .messages
                .last()
                .is_some_and(|message| message.role == "assistant" && message.error.is_some())
    }

    pub(super) fn continue_after_error(&mut self, index: usize) {
        // Recheck at dispatch: an old error must never restart a newer turn.
        if !self.can_continue_after_error()
            || index.checked_add(1) != Some(self.state.messages.len())
        {
            return;
        }
        // Send the failed request again, without adding a message the user did not write.
        if self.state.commands.iter().any(|c| c.name == "pui-retry") {
            let sent = self
                .client
                .as_mut()
                .map(|client| client.enqueue(json!({"type":"prompt","message":"/pui-retry"})));
            match sent {
                Some(Ok(_)) => {
                    self.undo_rewind = None;
                    self.agent_user_turn();
                    self.state.pending = true;
                    self.state.error = None;
                }
                Some(Err(error)) => self.state.error = Some(error),
                None => {}
            }
            return;
        }
        // A cloud host may still run an older adapter, which would treat the command as text.
        self.deliver_message(
            WaitingMessage {
                text: "Continue from where you stopped before the error. Use the existing conversation and completed work; do not restart the task or repeat completed actions.".into(),
                ..Default::default()
            },
            "prompt",
        );
    }

    fn pending_receipt(
        &mut self,
        id: String,
        message: &WaitingMessage,
        status: protocol::DeliveryStatus,
    ) {
        let mut receipt = protocol::PendingMessage {
            id,
            text: message.text.clone(),
            images: message.images.clone(),
            status,
            observed: 0,
        };
        receipt.observed = self
            .state
            .messages
            .iter()
            .filter(|m| receipt.matches(m))
            .count()
            + self
                .state
                .pending_messages
                .iter()
                .filter(|p| {
                    !matches!(
                        p.status,
                        protocol::DeliveryStatus::Cancelled | protocol::DeliveryStatus::Handled
                    ) && receipt.matches_content(&p.text, &p.images)
                })
                .count();
        self.state.pending_messages.push(receipt);
        self.ctx.request_repaint();
    }

    pub(super) fn send_now(&mut self, index: usize) -> bool {
        if self.interrupt.is_some()
            || !self.connected
            || self.loading_chat
            || !self.ultracode_ready
            || self.history_pending.is_some()
            || self.restoring_code()
            || self.state.compacting
            || !self.state.dialogs.is_empty()
            || !self.deliveries.is_empty()
            || self.state.pending_messages.iter().any(|p| {
                matches!(
                    p.status,
                    protocol::DeliveryStatus::AwaitingAgent | protocol::DeliveryStatus::Uncertain
                )
            })
        {
            self.state.error = Some("Wait for the current handoff, connection or approval before sending now. Message kept.".into());
            return false;
        }
        let Some(path) = self.state.session_file.as_ref().map(PathBuf::from) else {
            return false;
        };
        let Some(message) = self.waiting.get(&path).and_then(|q| q.get(index)).cloned() else {
            return false;
        };
        if self.state.ready() {
            if !self.deliver_message(message, "prompt") {
                return false;
            }
            self.waiting.get_mut(&path).unwrap().remove(index);
            return true;
        }
        let Some(client) = self.client.as_mut() else {
            return false;
        };
        // Abort cancels the agent's signal and waits for idle; abort_bash also covers user shell work.
        if let Err(error) = client.send(protocol::command("abort_bash")) {
            self.state.error = Some(error);
            return false;
        }
        let abort_id = match client.enqueue(protocol::command("abort")) {
            Ok(id) => id,
            Err(error) => {
                self.state.error = Some(error);
                return false;
            }
        };
        let receipt_id = format!("interrupt-{abort_id}");
        self.waiting.get_mut(&path).unwrap().remove(index);
        self.pending_receipt(
            receipt_id.clone(),
            &message,
            protocol::DeliveryStatus::Interrupting,
        );
        self.interrupt = Some(Interrupt {
            abort_id,
            receipt_id,
            message,
            queue_index: index,
        });
        self.state.error = None;
        true
    }

    pub(super) fn interrupt_response(&mut self, record: &Value) {
        if record["type"] != "response"
            || self
                .interrupt
                .as_ref()
                .is_none_or(|i| record["id"].as_str() != Some(i.abort_id.as_str()))
        {
            return;
        }
        let interrupt = self.interrupt.take().unwrap();
        if record["success"] != true {
            if let Some(receipt) = self
                .state
                .pending_messages
                .iter_mut()
                .find(|p| p.id == interrupt.receipt_id)
            {
                receipt.status = protocol::DeliveryStatus::Uncertain;
            }
            self.state.error = Some("Could not confirm interruption. Message retained, not automatically sent. Copy it to retry after checking the chat.".into());
            return;
        }
        // The correlated abort acknowledgement means Pi has finished cancelling and is idle.
        self.state.busy = false;
        self.state.pending = false;
        self.state.run_observed = false;
        self.state
            .pending_messages
            .retain(|p| p.id != interrupt.receipt_id);
        if !self.deliver_message(interrupt.message.clone(), "prompt") {
            if let Some(path) = self.state.session_file.as_ref().map(PathBuf::from) {
                let queue = self.waiting.entry(path).or_default();
                queue.insert(interrupt.queue_index.min(queue.len()), interrupt.message);
            }
        }
    }

    pub(super) fn cancel_send_now(&mut self) {
        if let Some(interrupt) = self.interrupt.take() {
            if let Some(receipt) = self
                .state
                .pending_messages
                .iter_mut()
                .find(|p| p.id == interrupt.receipt_id)
            {
                receipt.status = protocol::DeliveryStatus::Cancelled;
            }
        }
    }

    pub(super) fn deliver_message(&mut self, message: WaitingMessage, kind: &str) -> bool {
        if self.interrupt.is_some() {
            self.state.error =
                Some("Wait for the interruption to finish. Your message was kept.".into());
            return false;
        }
        if self.resource_reload.pending() || self.resource_reload.confirming() {
            self.state.error =
                Some("Finish reloading resources before sending. Your message was kept.".into());
            return false;
        }
        if self.history_pending.is_some() || self.restoring_code() {
            self.state.error =
                Some("Wait for history navigation before sending. Your message was kept.".into());
            return false;
        }
        if !self.ultracode_ready {
            self.state.error = Some("Pui permission adapter is not ready. Message kept; reconnect or check diagnostics.".into());
            return false;
        }
        let record = message.rpc_record(kind);
        let Some(client) = self.client.as_mut() else {
            self.state.error = Some("Pi is not connected. Your draft was kept.".into());
            return false;
        };
        match client.enqueue(record) {
            Ok(id) => {
                self.new_chat = false;
                self.undo_rewind = None;
                self.agent_user_turn();
                self.pending_receipt(id.clone(), &message, protocol::DeliveryStatus::Sending);
                self.deliveries.push(Delivery {
                    id,
                    path: self.state.session_file.as_ref().map(PathBuf::from),
                    message,
                    window: None,
                });
                if kind == "prompt" {
                    self.state.pending = true;
                }
                self.state.error = None;
                true
            }
            Err(error) => {
                self.state.error = Some(error);
                false
            }
        }
    }
    pub(super) fn delivery_response(&mut self, record: &Value) {
        let Some(index) = self
            .deliveries
            .iter()
            .position(|d| record["id"].as_str() == Some(d.id.as_str()))
        else {
            return;
        };
        let delivery = self.deliveries.remove(index);
        if let Some(window) = delivery.window {
            self.send(json!({"type":"extension_ui_response","id":window,"value":"continue"}));
        }
        if record["success"] == false {
            self.state.pending_messages.retain(|p| p.id != delivery.id);
            if let Some(path) = delivery.path {
                self.waiting
                    .entry(path)
                    .or_default()
                    .insert(0, delivery.message);
            } else if self.draft.is_empty() && !self.context_chips.has_quotes() {
                self.restore_draft_text(&delivery.message.text);
                self.draft_images.set_images(delivery.message.images);
            }
        } else if let Some(receipt) = self
            .state
            .pending_messages
            .iter_mut()
            .find(|p| p.id == delivery.id)
        {
            receipt.status = if record["data"]["disposition"] == "handled" {
                protocol::DeliveryStatus::Handled
            } else {
                protocol::DeliveryStatus::AwaitingAgent
            };
        }
    }

    pub(super) fn uncertain_deliveries(&mut self) {
        // A lost transport is not proof of rejection. Retain visibility; never resend automatically.
        for receipt in &mut self.state.pending_messages {
            if !matches!(
                receipt.status,
                protocol::DeliveryStatus::Handled | protocol::DeliveryStatus::Cancelled
            ) {
                receipt.status = protocol::DeliveryStatus::Uncertain;
            }
        }
        self.interrupt = None;
        self.deliveries.clear();
    }

    pub(super) fn run_label(&self) -> (&'static str, Color32) {
        let colors = theme::palette(&self.ctx);
        if self
            .state
            .pending_messages
            .iter()
            .any(|p| p.status == protocol::DeliveryStatus::Interrupting)
        {
            ("Interrupting…", colors.amber)
        } else if self.history_pending.is_some() {
            ("Changing history…", crate::theme::palette(&self.ctx).accent)
        } else if self.loading_chat {
            ("Connecting", colors.accent)
        } else if !self.connected && self.agents.idle.dormant.contains(&self.agents.active) {
            ("Idle · process released", colors.dim)
        } else if !self.connected && !self.demo {
            (
                if self.is_mirror() {
                    "Owner unavailable"
                } else {
                    "Saved · not connected"
                },
                colors.dim,
            )
        } else if !self.state.dialogs.is_empty() {
            ("Waiting for input", colors.amber)
        } else if self.state.compacting {
            ("Compacting context…", colors.accent)
        } else if self.state.retrying && !self.state.ready() {
            ("Retrying provider…", colors.amber)
        } else if !self.state.ready() {
            ("Working…", colors.accent)
        } else {
            ("Idle", colors.green)
        }
    }
    pub(super) fn transcript_progress(&self) -> Option<crate::transcript::Progress> {
        use crate::transcript::Progress;
        if self
            .state
            .pending_messages
            .iter()
            .any(|p| p.status == protocol::DeliveryStatus::Interrupting)
        {
            Some(Progress::Interrupting)
        } else if self.loading_chat {
            Some(Progress::Connecting)
        } else if !self.connected && !self.demo {
            None
        } else if !self.state.dialogs.is_empty() {
            Some(Progress::Waiting)
        } else if self.state.compacting {
            Some(Progress::Compacting)
        } else if self.state.retrying && !self.state.ready() {
            Some(Progress::Retrying)
        } else if !self.state.ready() {
            Some(Progress::Working)
        } else {
            None
        }
    }
    pub(super) fn queue_draft_mode(&mut self, mode: settings::DeliveryMode) {
        if self.loading_chat
            || self.demo
            || (!self.draft_images.is_empty() && !self.draft_images.ready())
            || (self.outgoing_text().trim().is_empty() && self.draft_images.is_empty())
        {
            return;
        }
        let Some(path) = self.state.session_file.as_ref().map(PathBuf::from) else {
            return;
        };
        let message = WaitingMessage {
            text: self.outgoing_text().trim().to_owned(),
            images: self.draft_images.images(),
            mode,
        };
        if !self.remote_action(sync::Action::Queue(message.clone())) {
            self.grant_tagged(&self.draft.clone());
            self.waiting.entry(path).or_default().push(message);
        }
        self.undo_rewind = None;
        self.turn_ux.on_user_submit();
        self.draft.clear();
        self.context_chips.clear();
        self.context_chips.clear_quotes();
        self.recall = Default::default();
        self.draft_images.clear();
        self.focus_composer = true;
    }
    pub(super) fn deliver_waiting(&mut self) {
        self.deliver_waiting_at_window(false);
    }
    pub(super) fn deliver_waiting_at_window(&mut self, window: bool) {
        if self.is_mirror()
            || self.agents.idle.dormant.contains(&self.agents.active)
            || self.resource_reload.pending()
            || self.resource_reload.confirming()
            || !self.connected
            || self.loading_chat
            || self.state.compacting
            || self.history_pending.is_some()
            || self.restoring_code()
            || !self.state.dialogs.is_empty()
            || !self.deliveries.is_empty()
            || self.interrupt.is_some()
            || self.state.pending_messages.iter().any(|p| {
                matches!(
                    p.status,
                    protocol::DeliveryStatus::AwaitingAgent | protocol::DeliveryStatus::Uncertain
                )
            })
            || self.state.error.is_some()
        {
            return;
        }
        let Some(path) = self.state.session_file.as_ref().map(PathBuf::from) else {
            return;
        };
        let Some(queue) = self.waiting.get_mut(&path) else {
            return;
        };
        let index = if self.state.ready() {
            (!queue.is_empty()).then_some(0)
        } else if window && self.state.busy {
            queue
                .iter()
                .position(|m| m.mode == settings::DeliveryMode::Steer)
        } else {
            None
        };
        let Some(index) = index else {
            return;
        };
        let message = queue.remove(index);
        let kind = if self.state.ready() {
            "prompt"
        } else {
            "steer"
        };
        if !self.deliver_message(message.clone(), kind) {
            self.waiting.entry(path).or_default().insert(index, message);
        }
    }
    /// Open state, animation progress and visible rows height of the queued drawer.
    fn queue_motion(
        ctx: &egui::Context,
        path: &std::path::Path,
        count: usize,
    ) -> (egui::Id, bool, f32, f32) {
        let id = egui::Id::new(("queued-messages-open", path));
        let open = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(true);
        let progress = ctx.animate_bool_with_time_and_easing(
            id.with("anim"),
            open,
            if theme::allow_motion(ctx) { 0.22 } else { 0.0 },
            egui::emath::easing::cubic_out,
        );
        let height = (count as f32 * QUEUE_ROW).min(132.0) * progress;
        // Whole pixels keep the message box still.
        let scale = ctx.pixels_per_point();
        (id, open, progress, (height * scale).round() / scale)
    }
    /// Height the queued drawer takes this frame, including its header.
    pub(super) fn queue_height(&self, ctx: &egui::Context) -> f32 {
        let Some(path) = self.state.session_file.as_ref().map(PathBuf::from) else {
            return 0.0;
        };
        match self.waiting.get(&path) {
            Some(queue) if !queue.is_empty() => {
                QUEUE_ROW + Self::queue_motion(ctx, &path, queue.len()).3
            }
            _ => 0.0,
        }
    }
    pub(super) fn waiting_messages(&mut self, ui: &mut egui::Ui) {
        let colors = crate::theme::palette(ui.ctx());
        let Some(path) = self.state.session_file.as_ref().map(PathBuf::from) else {
            return;
        };
        let Some(queue) = self.waiting.get(&path) else {
            return;
        };
        if queue.is_empty() {
            return;
        }
        let mut remove = None;
        let mut edit = None;
        let mut steer = None;
        let (collapse_id, open, open_t, animated_h) =
            Self::queue_motion(ui.ctx(), &path, queue.len());
        let first_preview = queue
            .first()
            .map(|m| {
                if m.text.is_empty() {
                    "File message".to_owned()
                } else {
                    mentions::plain(&m.text)
                }
            })
            .unwrap_or_default();
        let can_send_now = self.connected
            && self.interrupt.is_none()
            && self.deliveries.is_empty()
            && !self.loading_chat
            && !self.state.compacting
            && self.state.dialogs.is_empty()
            && (self.state.ready() || self.state.busy);

        // Full-bleed edge-to-edge docked drawer inside the top of the composer card
        // (zero inner border, zero box-inside-a-box) matching the approved HTML mockup.
        let header_w = ui.available_width();
        let (hdr_rect, hdr_resp) =
            ui.allocate_exact_size(Vec2::new(header_w, QUEUE_ROW), Sense::click());
        let hdr_resp = hdr_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if open {
                "Collapse queued messages"
            } else {
                "Expand queued messages"
            });
        // Subtle recessed header tint with rounded top corners matching the composer card.
        let top_radius = egui::CornerRadius {
            nw: 11,
            ne: 11,
            sw: 0,
            se: 0,
        };
        let hdr_fill = if hdr_resp.hovered() {
            colors.hover
        } else {
            colors.bg.linear_multiply(0.7)
        };
        ui.painter().rect_filled(hdr_rect, top_radius, hdr_fill);
        let chev_rect = egui::Rect::from_center_size(
            egui::pos2(hdr_rect.left() + 18.0, hdr_rect.center().y),
            Vec2::splat(13.0),
        );
        icons::chevron(ui, chev_rect, open, colors.accent);
        let title_galley = ui.painter().layout_no_wrap(
            format!("{} queued", queue.len()),
            FontId::new(11.5, egui::FontFamily::Name("body-bold".into())),
            colors.accent,
        );
        let title_x = chev_rect.right() + 5.0;
        ui.painter().galley(
            egui::pos2(title_x, hdr_rect.center().y - title_galley.size().y * 0.5),
            title_galley.clone(),
            colors.accent,
        );
        if open_t < 0.99 && !first_preview.is_empty() {
            let preview_alpha = (1.0 - open_t).clamp(0.0, 1.0);
            let preview_x = title_x + title_galley.size().x + 8.0;
            let preview_w = (hdr_rect.right() - preview_x - 12.0).max(0.0);
            if preview_w > 24.0 {
                let preview_col = colors.muted.gamma_multiply(preview_alpha);
                let preview = ui.painter().layout_no_wrap(
                    format!("— {}", first_preview.replace('\n', " ")),
                    FontId::proportional(11.5),
                    preview_col,
                );
                let clip = egui::Rect::from_min_max(
                    egui::pos2(preview_x, hdr_rect.top()),
                    egui::pos2(hdr_rect.right() - 12.0, hdr_rect.bottom()),
                );
                ui.painter().with_clip_rect(clip).galley(
                    egui::pos2(preview_x, hdr_rect.center().y - preview.size().y * 0.5),
                    preview,
                    preview_col,
                );
            }
        }
        if hdr_resp.clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(collapse_id, !open));
        }

        // Edge-to-edge hairline below header.
        ui.painter().line_segment(
            [hdr_rect.left_bottom(), hdr_rect.right_bottom()],
            Stroke::new(1.0, colors.border),
        );

        if animated_h > 0.5 {
            // Bounded animated vertical scroll keeps large queues smooth and bounded.
            egui::ScrollArea::vertical()
                .id_salt(("queued-messages-scroll", &path))
                .max_height(animated_h)
                // The panel only offers last frame's height, so ask for the exact
                // height: 0 never opens, and the default 64 jumps.
                .min_scrolled_height(animated_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let total = queue.len();
                    for (index, message) in queue.iter().enumerate() {
                        ui.push_id(index, |ui| {
                            let row_w = ui.available_width();
                            let (row_rect, _) =
                                ui.allocate_exact_size(Vec2::new(row_w, QUEUE_ROW), Sense::hover());
                            let row_hovered = ui.rect_contains_pointer(row_rect);
                            let row_bg = if row_hovered {
                                colors.hover
                            } else {
                                colors.bg.linear_multiply(0.55)
                            };
                            ui.painter().rect_filled(row_rect, 0, row_bg);
                            let cy = row_rect.center().y;

                            // 1. Centered 18px Steer / Follow-up badge on exact centerline.
                            let badge_label = message.mode.label();
                            let badge_galley = ui.painter().layout_no_wrap(
                                badge_label.to_owned(),
                                FontId::proportional(10.0),
                                colors.accent,
                            );
                            let badge_w = badge_galley.size().x + 12.0;
                            let badge_h = 18.0;
                            let badge_rect = egui::Rect::from_min_size(
                                egui::pos2(row_rect.left() + 13.0, cy - badge_h * 0.5),
                                Vec2::new(badge_w, badge_h),
                            );
                            ui.painter().rect_filled(badge_rect, 4, colors.accent_bg);
                            ui.painter().galley(
                                egui::pos2(
                                    badge_rect.center().x - badge_galley.size().x * 0.5,
                                    cy - badge_galley.size().y * 0.5,
                                ),
                                badge_galley,
                                colors.accent,
                            );

                            // 2. Three compact 22x22 right-aligned icons centered on exact cy.
                            let btn_sz = 22.0;
                            let btn_gap = 2.0;
                            let right_pad = 10.0;
                            let close_rect = egui::Rect::from_center_size(
                                egui::pos2(row_rect.right() - right_pad - btn_sz * 0.5, cy),
                                Vec2::splat(btn_sz),
                            );
                            let edit_rect = egui::Rect::from_center_size(
                                egui::pos2(close_rect.left() - btn_gap - btn_sz * 0.5, cy),
                                Vec2::splat(btn_sz),
                            );
                            let send_rect = egui::Rect::from_center_size(
                                egui::pos2(edit_rect.left() - btn_gap - btn_sz * 0.5, cy),
                                Vec2::splat(btn_sz),
                            );
                            #[cfg(test)]
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(
                                    egui::Id::new(("queued-row-visible", index)),
                                    row_rect.intersect(ui.clip_rect()),
                                );
                                d.insert_temp(egui::Id::new(("queued-send-now", index)), send_rect);
                            });

                            let icon_idle = if row_hovered {
                                colors.muted
                            } else {
                                colors.dim.linear_multiply(0.55)
                            };
                            let draw_q_btn = |ui: &mut egui::Ui,
                                              rect: egui::Rect,
                                              id_salt: &str,
                                              icon: Icon,
                                              tip: &str,
                                              enabled: bool|
                             -> egui::Response {
                                let resp = ui.interact(
                                    rect,
                                    ui.id().with((id_salt, index)),
                                    if enabled {
                                        Sense::click()
                                    } else {
                                        Sense::hover()
                                    },
                                );
                                let hot = enabled && (resp.hovered() || resp.has_focus());
                                if hot {
                                    ui.painter().rect_filled(rect, 5, colors.surface);
                                }
                                let fg = if !enabled {
                                    colors.dim.linear_multiply(0.45)
                                } else if hot {
                                    colors.text
                                } else {
                                    icon_idle
                                };
                                icons::draw(ui, rect, icon, fg);
                                let resp = if enabled {
                                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                } else {
                                    resp
                                };
                                resp.on_hover_text(tip)
                            };

                            if draw_q_btn(
                                ui,
                                send_rect,
                                "q-send",
                                Icon::ArrowUp,
                                "Send now · interrupts current run (completed actions are kept)",
                                can_send_now,
                            )
                            .clicked()
                            {
                                steer = Some(index);
                            }
                            if draw_q_btn(
                                ui,
                                edit_rect,
                                "q-edit",
                                Icon::Edit,
                                "Edit queued message",
                                true,
                            )
                            .clicked()
                            {
                                edit = Some(index);
                            }
                            if draw_q_btn(
                                ui,
                                close_rect,
                                "q-remove",
                                Icon::Close,
                                "Remove from queue",
                                true,
                            )
                            .clicked()
                            {
                                remove = Some(index);
                            }

                            // 3. Single-line message text centered on exact cy, cleanly clipped.
                            let text = if message.text.is_empty() {
                                "File message"
                            } else {
                                &message.text
                            };
                            let text_left = badge_rect.right() + 8.0;
                            let text_right = (send_rect.left() - 8.0).max(text_left);
                            if text_right > text_left + 8.0 {
                                let clean = mentions::plain(text).replace('\n', " ");
                                let galley = ui.painter().layout_no_wrap(
                                    clean,
                                    FontId::proportional(12.0),
                                    colors.text,
                                );
                                let clip = egui::Rect::from_min_max(
                                    egui::pos2(text_left, row_rect.top()),
                                    egui::pos2(text_right, row_rect.bottom()),
                                );
                                ui.painter().with_clip_rect(clip).galley(
                                    egui::pos2(text_left, cy - galley.size().y * 0.5),
                                    galley,
                                    colors.text,
                                );
                            }

                            // Edge-to-edge hairline below every row (including last row dividing from editor).
                            let sep_color = if index + 1 < total {
                                colors.border.linear_multiply(0.6)
                            } else {
                                colors.border
                            };
                            ui.painter().line_segment(
                                [row_rect.left_bottom(), row_rect.right_bottom()],
                                Stroke::new(1.0, sep_color),
                            );
                        });
                    }
                });
        }

        if let Some(index) = remove {
            if !self.remote_action(sync::Action::Remove(index)) {
                self.waiting.get_mut(&path).unwrap().remove(index);
            }
        }
        if let Some(index) = edit {
            if self.draft.is_empty() && self.draft_images.is_empty() {
                if !self.remote_action(sync::Action::Edit(index)) {
                    let message = self.waiting.get_mut(&path).unwrap().remove(index);
                    self.restore_draft_text(&message.text);
                    self.draft_images.set_images(message.images);
                    self.focus_composer = true;
                }
            } else {
                self.state.notice = Some(
                    "Send or clear your current draft before editing a queued message.".into(),
                );
            }
        }
        if let Some(index) = steer {
            if self.remote_action(sync::Action::SendNow(index)) {
                return;
            }
            self.send_now(index);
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
        app.state = State::default();
        app.state.session_file = Some("/fixture/chat.jsonl".into());
        app.client = Some(rpc::Client::stub());
        app
    }
    fn csv() -> crate::media::Attachment {
        crate::media::Attachment::from_file(crate::media::FileAttachment {
            path: PathBuf::from("/fixture/retained/report file.csv"),
            name: "report file.csv".into(),
            size: 18,
        })
    }
    #[test]
    fn mixed_files_use_native_images_and_roundtrip_manifest_in_history() {
        let image =
            crate::media::Attachment::from_bytes(include_bytes!("../../assets/icon.png")).unwrap();
        let message = WaitingMessage {
            text: "Analyze this".into(),
            images: vec![csv(), image.clone()],
            ..Default::default()
        };
        let record = message.rpc_record("prompt");
        assert_eq!(record["images"].as_array().unwrap().len(), 1);
        assert_eq!(record["images"][0], image.to_json());
        assert!(
            record["message"]
                .as_str()
                .unwrap()
                .contains("report file.csv")
        );
        let mut blocks = vec![
            json!({"type":"text","text":record["message"]}),
            image.to_json(),
        ];
        blocks.push(json!({"type":"text","text":"[Image: original 1000x500, displayed at 500x250. Multiply coordinates by 2.00 to map to original image.]"}));
        let history = Message::from_json(&json!({"role":"user","content":blocks}));
        assert_eq!(history.images.len(), 2);
        assert_eq!(
            crate::transcript::user_display_text(&history),
            "Analyze this"
        );
        let recalled = WaitingMessage {
            text: crate::transcript::user_display_text(&history).into(),
            images: history.images,
            ..Default::default()
        };
        assert_eq!(recalled.rpc_record("prompt"), record);
        let file_only = WaitingMessage {
            images: vec![csv()],
            ..Default::default()
        }
        .rpc_record("prompt");
        assert!(file_only["images"].as_array().unwrap().is_empty());
        assert!(crate::media::file_manifest(file_only["message"].as_str().unwrap()).is_some());
    }
    #[test]
    fn files_survive_queue_edit_chat_parking_and_rejected_send() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.state.busy = true;
        app.draft_images.set_images(vec![csv()]);
        app.queue_draft_mode(settings::DeliveryMode::Steer);
        let path = PathBuf::from("/fixture/chat.jsonl");
        assert!(app.waiting[&path][0].images[0].file.is_some());
        let queued = app.waiting.get_mut(&path).unwrap().remove(0);
        app.draft_images.set_images(queued.images);
        let original = app.ensure_agent();
        app.start_chat_in(app.prefs.cwd.clone());
        assert!(app.draft_images.is_empty());
        app.view_agent(&original);
        app.state.busy = false;
        app.submit(&ctx);
        assert_eq!(app.deliveries.len(), 1);
        let id = app.deliveries[0].id.clone();
        app.delivery_response(&json!({"id":id,"success":false}));
        assert_eq!(app.waiting[&path].len(), 1);
        assert!(app.waiting[&path][0].images[0].file.is_some());
    }
    #[test]
    fn slash_commands_use_prompt_dispatch_at_a_steering_boundary() {
        let record = WaitingMessage {
            text: "/review this".into(),
            ..Default::default()
        }
        .rpc_record("steer");
        assert_eq!(record["type"], "prompt");
        assert_eq!(record["streamingBehavior"], "steer");
    }
    #[test]
    fn running_compacting_and_input_status_are_explicit() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        assert_eq!(app.run_label().0, "Idle");
        app.state.busy = true;
        assert_eq!(app.run_label().0, "Working…");
        app.state.compacting = true;
        assert_eq!(app.run_label().0, "Compacting context…");
        app.state.dialogs.push_back(json!({"method":"confirm"}));
        assert_eq!(app.run_label().0, "Waiting for input");
    }
    #[test]
    fn provider_retry_status_is_truthful_parked_and_lower_priority_than_approvals() {
        use crate::transcript::Progress;
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.state.apply(json!({"type":"agent_start"}));
        app.state
            .apply(json!({"type":"auto_retry_start","attempt":1}));
        assert_eq!(app.run_label().0, "Retrying provider…");
        assert_eq!(app.transcript_progress(), Some(Progress::Retrying));
        assert!(app.state.error.is_none());
        assert!(app.state.notice.is_none());
        let parked = app.take_chat();
        assert!(parked.state.retrying);
        assert!(!app.state.retrying);
        app.put_chat(parked);
        assert_eq!(app.transcript_progress(), Some(Progress::Retrying));
        app.state.dialogs.push_back(json!({"method":"confirm"}));
        assert_eq!(app.run_label().0, "Waiting for input");
        assert_eq!(app.transcript_progress(), Some(Progress::Waiting));
        app.state.dialogs.clear();
        app.state.compacting = true;
        assert_eq!(app.transcript_progress(), Some(Progress::Compacting));
        app.state.compacting = false;
        app.state
            .apply(json!({"type":"agent_settled","aborted":true}));
        assert_eq!(app.run_label().0, "Idle");
        assert_eq!(app.transcript_progress(), None);
    }
    #[test]
    fn queued_images_wait_through_compaction_then_send_once() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.state.compacting = true;
        app.draft = "next message".into();
        let image =
            crate::media::Attachment::from_bytes(include_bytes!("../../assets/icon.png")).unwrap();
        app.draft_images.set_images(vec![image]);
        app.submit(&ctx);
        let path = PathBuf::from("/fixture/chat.jsonl");
        assert_eq!(app.waiting[&path].len(), 1);
        assert_eq!(app.waiting[&path][0].images.len(), 1);
        assert!(app.draft.is_empty());
        app.deliver_waiting();
        assert!(app.deliveries.is_empty());
        app.state.compacting = false;
        app.deliver_waiting();
        assert_eq!(app.deliveries.len(), 1);
        assert!(app.state.pending);
        app.deliver_waiting();
        assert_eq!(app.deliveries.len(), 1);
        assert!(app.waiting[&path].is_empty());
        let id = app.deliveries[0].id.clone();
        app.delivery_response(&json!({"id":id,"success":false}));
        assert_eq!(app.waiting[&path].len(), 1);
        assert_eq!(app.waiting[&path][0].images.len(), 1);
    }
    #[test]
    fn composer_enter_and_command_enter_use_opposite_busy_behaviors() {
        for alternate in [false, true] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            app.state.busy = true;
            app.draft = "typed message".into();
            let screen = Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(900.0, 600.0),
            ));
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: screen,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx));
                },
            );
            let modifiers = egui::Modifiers {
                command: alternate,
                mac_cmd: alternate,
                ..Default::default()
            };
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: screen,
                    modifiers,
                    events: vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx));
                },
            );
            let queue = &app.waiting[&PathBuf::from("/fixture/chat.jsonl")];
            assert_eq!(queue.len(), 1);
            assert_eq!(
                queue[0].mode.label(),
                if alternate { "Queue" } else { "Steer" }
            );
        }
    }
    #[test]
    fn missing_permission_adapter_cannot_send_an_unguarded_prompt() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.ultracode_ready = false;
        app.draft = "keep until guarded".into();
        app.submit(&ctx);
        assert!(app.deliveries.is_empty());
        assert_eq!(app.draft, "keep until guarded");
    }
    #[test]
    fn steer_waits_for_window_but_queue_waits_until_settled() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.state.busy = true;
        app.draft = "after the run".into();
        app.submit_mode(&ctx, settings::DeliveryMode::Queue);
        app.draft = "at the next opening".into();
        app.submit(&ctx);
        app.deliver_waiting();
        assert!(app.deliveries.is_empty());
        app.deliver_waiting_at_window(true);
        assert_eq!(app.deliveries[0].message.text, "at the next opening");
        let id = app.deliveries[0].id.clone();
        app.delivery_response(&json!({"id":id,"success":true}));
        app.deliver_waiting_at_window(true);
        assert!(app.deliveries.is_empty());
        app.state.messages.push(Message {
            role: "user".into(),
            text: "at the next opening".into(),
            ..Default::default()
        });
        app.state.reconcile_pending_messages();
        app.state.busy = false;
        app.deliver_waiting();
        assert_eq!(app.deliveries[0].message.text, "after the run");
    }
    #[test]
    fn steering_window_is_internal_and_acceptance_releases_it() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let (client, inject) = rpc::Client::stub_with_events();
        app.client = Some(client);
        app.state.busy = true;
        app.draft = "steer".into();
        app.submit(&ctx);
        inject.send(rpc::Event::Record(json!({"type":"extension_ui_request","method":"input","title":"Pui steering window","id":"window"}))).unwrap();
        app.poll_rpc();
        assert!(app.state.dialogs.is_empty());
        assert_eq!(app.deliveries[0].window.as_deref(), Some("window"));
        let id = app.deliveries[0].id.clone();
        app.delivery_response(&json!({"id":id,"success":true}));
        assert!(app.deliveries.is_empty());
    }
    #[test]
    fn disconnected_send_preserves_text_and_images() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.client = None;
        app.draft = "keep me".into();
        app.draft_images.set_images(vec![
            crate::media::Attachment::from_bytes(include_bytes!("../../assets/icon.png")).unwrap(),
        ]);
        app.submit(&ctx);
        assert_eq!(app.draft, "keep me");
        assert_eq!(app.draft_images.images().len(), 1);
    }
    #[test]
    fn image_only_prompt_is_supported() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.draft_images.set_images(vec![
            crate::media::Attachment::from_bytes(include_bytes!("../../assets/icon.png")).unwrap(),
        ]);
        app.submit(&ctx);
        assert_eq!(app.deliveries.len(), 1);
        assert_eq!(app.deliveries[0].message.images.len(), 1);
        assert!(app.draft_images.is_empty());
    }
}
