//! Floating bottom-right Sonner-style Depth Deck toasts (Option 2).
//!
//! Renders transient notices and errors without shifting page layouts.
//! When multiple toasts are active, they tuck into a layered depth deck at rest
//! and smoothly fan open into a vertical stack on hover (regrouping on exit).
use super::*;

const MAX_VISIBLE: usize = 4;
const MAX_RETAINED: usize = 16;
const CARD_WIDTH: f32 = 352.0;
const CARD_HEIGHT: f32 = 62.0;
const STACK_GAP: f32 = 8.0;
const DECK_PEEK: f32 = 11.0;
const MARGIN: f32 = 16.0;
const AUTO_DISMISS_SECS: f64 = 7.0;
const ANIM_SPEED: f32 = 4.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum ToastKind {
    Success,
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ToastSource {
    Manual,
    FactoryNotice,
    FactoryError,
    ChatNotice,
    ChatError,
    HookNotice,
    MarketplaceNotice,
    MarketplaceError,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ToastAction {
    Factory,
    Settings(&'static str),
    Diagnostics,
}

impl ToastAction {
    fn label(&self) -> &'static str {
        match self {
            Self::Factory => "Open",
            Self::Settings(_) => "Settings",
            Self::Diagnostics => "Details",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ToastItem {
    pub(super) id: u64,
    pub(super) kind: ToastKind,
    pub(super) source: ToastSource,
    pub(super) title: String,
    pub(super) detail: Option<String>,
    pub(super) action: Option<ToastAction>,
    pub(super) elapsed_unhovered: f64,
    pub(super) enter_t: f32,
    pub(super) leaving: bool,
    pub(super) leave_t: f32,
}

#[derive(Default)]
pub(super) struct ToastDeck {
    next_id: u64,
    pub(super) items: Vec<ToastItem>,
    expand_t: f32,
    expanded_hover: bool,
    last_time: Option<f64>,
    seen_factory_notice: Option<String>,
    seen_factory_error: Option<String>,
    seen_chat_notice: Option<String>,
    seen_chat_error: Option<String>,
    seen_hook_notice: Option<String>,
    seen_marketplace_notice: Option<String>,
    seen_marketplace_error: Option<String>,
}

impl ToastDeck {
    pub(super) fn push(
        &mut self,
        kind: ToastKind,
        source: ToastSource,
        title: impl Into<String>,
        detail: Option<String>,
        action: Option<ToastAction>,
        _now: f64,
    ) -> u64 {
        let title = title.into();
        // Replace any existing toast from the same live source so updates stay crisp.
        if source != ToastSource::Manual {
            self.items.retain(|t| t.source != source);
        }
        self.next_id += 1;
        let id = self.next_id;
        self.items.push(ToastItem {
            id,
            kind,
            source,
            title,
            detail,
            action,
            elapsed_unhovered: 0.0,
            enter_t: 0.0,
            leaving: false,
            leave_t: 0.0,
        });
        while self.items.len() > MAX_RETAINED {
            self.items.remove(0);
        }
        id
    }

    pub(super) fn dismiss(&mut self, id: u64) -> Option<ToastSource> {
        let item = self.items.iter_mut().find(|t| t.id == id && !t.leaving)?;
        item.leaving = true;
        Some(item.source.clone())
    }

    pub(super) fn clear_all(&mut self) -> Vec<ToastSource> {
        self.expanded_hover = false;
        let mut sources = Vec::new();
        for item in &mut self.items {
            if !item.leaving {
                item.leaving = true;
                sources.push(item.source.clone());
            }
        }
        sources
    }

    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[cfg(test)]
    pub(super) fn active_len(&self) -> usize {
        self.items.iter().filter(|t| !t.leaving).count()
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    #[cfg(test)]
    pub(super) fn expand_progress(&self) -> f32 {
        self.expand_t
    }
}

fn split_title_detail(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if let Some((first, rest)) = trimmed.split_once('\n') {
        let r = rest.trim();
        return (
            first.trim().to_owned(),
            (!r.is_empty()).then(|| r.replace('\n', " ")),
        );
    }
    if trimmed.chars().count() > 64
        && let Some((first, rest)) = trimmed.split_once(". ")
    {
        let r = rest.trim();
        if !r.is_empty() {
            return (format!("{}.", first.trim()), Some(r.to_owned()));
        }
    }
    (trimmed.to_owned(), None)
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Exact 1.5px vector status icons matching the approved Option 2 toast mockup:
/// circle-check (Success), circle-i (Info), triangle-! (Warning), circle-x (Error).
fn draw_toast_status_icon(ui: &egui::Ui, center: egui::Pos2, kind: ToastKind, color: Color32) {
    let p = ui.painter();
    let s = Stroke::new(1.5, color);
    match kind {
        ToastKind::Success => {
            p.circle_stroke(center, 6.0, s);
            p.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-2.6, 0.2),
                    center + egui::vec2(-0.8, 2.0),
                    center + egui::vec2(2.8, -1.9),
                ],
                s,
            ));
        }
        ToastKind::Info => {
            p.circle_stroke(center, 6.0, s);
            p.line_segment(
                [
                    center + egui::vec2(0.0, -0.8),
                    center + egui::vec2(0.0, 3.0),
                ],
                s,
            );
            p.circle_filled(center + egui::vec2(0.0, -2.9), 0.9, color);
        }
        ToastKind::Warning => {
            p.add(egui::Shape::closed_line(
                vec![
                    center + egui::vec2(0.0, -5.8),
                    center + egui::vec2(6.0, 5.2),
                    center + egui::vec2(-6.0, 5.2),
                ],
                s,
            ));
            p.line_segment(
                [
                    center + egui::vec2(0.0, -1.8),
                    center + egui::vec2(0.0, 1.6),
                ],
                s,
            );
            p.circle_filled(center + egui::vec2(0.0, 3.3), 0.9, color);
        }
        ToastKind::Error => {
            p.circle_stroke(center, 6.0, s);
            p.line_segment(
                [
                    center + egui::vec2(-2.2, -2.2),
                    center + egui::vec2(2.2, 2.2),
                ],
                s,
            );
            p.line_segment(
                [
                    center + egui::vec2(2.2, -2.2),
                    center + egui::vec2(-2.2, 2.2),
                ],
                s,
            );
        }
    }
}

impl Pui {
    fn sync_source_toasts(&mut self, now: f64) {
        // Mirror Factory notice / error
        let fn_cur = self.factory.notice.clone();
        if fn_cur != self.toasts.seen_factory_notice {
            self.toasts.seen_factory_notice = fn_cur.clone();
            if let Some(msg) = fn_cur {
                let (title, detail) = split_title_detail(&msg);
                let act = (!self.factory.open).then_some(ToastAction::Factory);
                self.toasts.push(
                    ToastKind::Success,
                    ToastSource::FactoryNotice,
                    title,
                    detail,
                    act,
                    now,
                );
            } else {
                self.toasts
                    .items
                    .retain(|t| t.source != ToastSource::FactoryNotice);
            }
        }
        let fe_cur = self.factory.error.clone();
        if fe_cur != self.toasts.seen_factory_error {
            self.toasts.seen_factory_error = fe_cur.clone();
            if let Some(msg) = fe_cur {
                let (title, detail) = split_title_detail(&msg);
                let act = (!self.factory.open).then_some(ToastAction::Factory);
                self.toasts.push(
                    ToastKind::Error,
                    ToastSource::FactoryError,
                    title,
                    detail,
                    act,
                    now,
                );
            } else {
                self.toasts
                    .items
                    .retain(|t| t.source != ToastSource::FactoryError);
            }
        }

        // Mirror Chat notice / error (skip during demo preview)
        if !self.demo {
            let cn_cur = self.state.notice.clone();
            if cn_cur != self.toasts.seen_chat_notice {
                self.toasts.seen_chat_notice = cn_cur.clone();
                if let Some(msg) = cn_cur {
                    let (title, detail) = split_title_detail(&msg);
                    let act =
                        (!self.state.diagnostics.is_empty()).then_some(ToastAction::Diagnostics);
                    self.toasts.push(
                        ToastKind::Info,
                        ToastSource::ChatNotice,
                        title,
                        detail,
                        act,
                        now,
                    );
                } else {
                    self.toasts
                        .items
                        .retain(|t| t.source != ToastSource::ChatNotice);
                }
            }
            let ce_cur = self.state.error.clone();
            if ce_cur != self.toasts.seen_chat_error {
                self.toasts.seen_chat_error = ce_cur.clone();
                if let Some(msg) = ce_cur {
                    let (title, detail) = split_title_detail(&msg);
                    self.toasts.push(
                        ToastKind::Error,
                        ToastSource::ChatError,
                        title,
                        detail,
                        None,
                        now,
                    );
                } else {
                    self.toasts
                        .items
                        .retain(|t| t.source != ToastSource::ChatError);
                }
            }
        }

        // Mirror Power-tools notices (Hooks & Marketplace)
        let hn_cur = self.power_tools.hook_notice.clone();
        if hn_cur != self.toasts.seen_hook_notice {
            self.toasts.seen_hook_notice = hn_cur.clone();
            // The Hooks page already shows its own notice.
            let shown = self.settings_open && self.settings_view.location() == "Hooks";
            if let Some(msg) = hn_cur.filter(|_| !shown) {
                let (title, detail) = split_title_detail(&msg);
                self.toasts.push(
                    ToastKind::Info,
                    ToastSource::HookNotice,
                    title,
                    detail,
                    Some(ToastAction::Settings("Hooks")),
                    now,
                );
            } else {
                self.toasts
                    .items
                    .retain(|t| t.source != ToastSource::HookNotice);
            }
        }
        // Likewise for Marketplace.
        let shown = self.settings_open && self.settings_view.location() == "Marketplace";
        let mn_cur = self.power_tools.marketplace_notice.clone();
        if mn_cur != self.toasts.seen_marketplace_notice {
            self.toasts.seen_marketplace_notice = mn_cur.clone();
            if let Some(msg) = mn_cur.filter(|_| !shown) {
                let (title, detail) = split_title_detail(&msg);
                self.toasts.push(
                    ToastKind::Success,
                    ToastSource::MarketplaceNotice,
                    title,
                    detail,
                    None,
                    now,
                );
            } else {
                self.toasts
                    .items
                    .retain(|t| t.source != ToastSource::MarketplaceNotice);
            }
        }
        let me_cur = self.power_tools.marketplace_error.clone();
        if me_cur != self.toasts.seen_marketplace_error {
            self.toasts.seen_marketplace_error = me_cur.clone();
            if let Some(msg) = me_cur.filter(|_| !shown) {
                let (title, detail) = split_title_detail(&msg);
                self.toasts.push(
                    ToastKind::Error,
                    ToastSource::MarketplaceError,
                    title,
                    detail,
                    None,
                    now,
                );
            } else {
                self.toasts
                    .items
                    .retain(|t| t.source != ToastSource::MarketplaceError);
            }
        }
    }

    fn clear_toast_source(&mut self, source: ToastSource) {
        match source {
            ToastSource::Manual => {}
            ToastSource::FactoryNotice => {
                self.factory.notice = None;
                self.toasts.seen_factory_notice = None;
            }
            ToastSource::FactoryError => {
                self.factory.error = None;
                self.toasts.seen_factory_error = None;
            }
            ToastSource::ChatNotice => {
                self.state.notice = None;
                self.toasts.seen_chat_notice = None;
            }
            ToastSource::ChatError => {
                self.state.error = None;
                self.toasts.seen_chat_error = None;
            }
            ToastSource::HookNotice => {
                self.power_tools.hook_notice = None;
                self.toasts.seen_hook_notice = None;
            }
            ToastSource::MarketplaceNotice => {
                self.power_tools.marketplace_notice = None;
                self.toasts.seen_marketplace_notice = None;
            }
            ToastSource::MarketplaceError => {
                self.power_tools.marketplace_error = None;
                self.toasts.seen_marketplace_error = None;
            }
        }
    }

    fn run_toast_action(&mut self, action: ToastAction) {
        match action {
            ToastAction::Factory => {
                self.factory.open = true;
                self.kanban.open = false;
                self.automation.open = false;
                self.settings_open = false;
            }
            ToastAction::Settings(page) => {
                self.settings_view.select(page);
                self.settings_open = true;
            }
            ToastAction::Diagnostics => {
                self.settings_view.select("Resources");
                self.settings_open = true;
            }
        }
    }

    /// Renders the floating bottom-right Option 2 Sonner Depth Deck.
    pub(super) fn show_toasts(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let dt = self
            .toasts
            .last_time
            .map(|prev| (now - prev).clamp(0.0, 0.1))
            .unwrap_or(0.016);
        self.toasts.last_time = Some(now);

        self.sync_source_toasts(now);

        if self.toasts.is_empty() {
            self.toasts.expand_t = 0.0;
            self.toasts.expanded_hover = false;
            return;
        }

        // Advance per-toast entry/exit transitions & auto-dismiss timers (paused while hovered;
        // errors stay sticky until explicitly dismissed).
        let mut needs_anim = false;
        let hovered = self.toasts.expanded_hover;
        let mut auto_expired = Vec::new();
        for item in &mut self.toasts.items {
            if item.leaving {
                item.leave_t = (item.leave_t + (dt as f32) * 5.0).min(1.0);
                needs_anim = true;
                continue;
            }
            if item.enter_t < 1.0 {
                item.enter_t = (item.enter_t + (dt as f32) * 5.5).min(1.0);
                needs_anim = true;
            }
            if !hovered && matches!(item.kind, ToastKind::Success | ToastKind::Info) {
                item.elapsed_unhovered += dt;
                if item.elapsed_unhovered >= AUTO_DISMISS_SECS {
                    auto_expired.push((item.id, item.source.clone()));
                }
            }
        }
        self.toasts
            .items
            .retain(|t| !(t.leaving && t.leave_t >= 1.0));
        for (id, src) in auto_expired {
            let _ = self.toasts.dismiss(id);
            if matches!(
                src,
                ToastSource::FactoryNotice
                    | ToastSource::HookNotice
                    | ToastSource::MarketplaceNotice
            ) {
                self.clear_toast_source(src);
            }
        }
        if self.toasts.is_empty() {
            self.toasts.expand_t = 0.0;
            self.toasts.expanded_hover = false;
            return;
        }

        // Smoothly interpolate deck expansion (0.0 = tucked depth deck, 1.0 = fanned vertical stack).
        let active_count = self.toasts.items.iter().filter(|t| !t.leaving).count();
        let target_expand = if self.toasts.expanded_hover && active_count > 1 {
            1.0_f32
        } else {
            0.0_f32
        };
        if (self.toasts.expand_t - target_expand).abs() > 0.002 {
            let step = (dt as f32) * ANIM_SPEED;
            if self.toasts.expand_t < target_expand {
                self.toasts.expand_t = (self.toasts.expand_t + step).min(target_expand);
            } else {
                self.toasts.expand_t = (self.toasts.expand_t - step).max(target_expand);
            }
            needs_anim = true;
        } else {
            self.toasts.expand_t = target_expand;
        }

        let colors = theme::palette(ctx);
        let screen = ctx.screen_rect();
        let width = CARD_WIDTH.min((screen.width() - MARGIN * 2.0).max(200.0));
        let total_count = self.toasts.items.len();
        let visible_start = total_count.saturating_sub(MAX_VISIBLE);
        let visible: Vec<ToastItem> = self.toasts.items[visible_start..].to_vec();
        let n = visible.len();
        let ease = ease_out_cubic(self.toasts.expand_t);

        let collapsed_h = CARD_HEIGHT + (n.saturating_sub(1) as f32) * DECK_PEEK;
        let expanded_h = (n as f32) * CARD_HEIGHT + (n.saturating_sub(1) as f32) * STACK_GAP;
        let deck_h = collapsed_h + (expanded_h - collapsed_h) * ease;
        let clear_row_h = if total_count >= 2 && ease > 0.05 {
            28.0 * ease
        } else {
            0.0
        };
        let top_badge_pad = 14.0;
        let area_h = deck_h + clear_row_h + top_badge_pad;
        let area_rect = egui::Rect::from_min_max(
            egui::pos2(
                (screen.right() - MARGIN - width).max(screen.left() + MARGIN),
                (screen.bottom() - MARGIN - area_h).max(screen.top() + MARGIN),
            ),
            egui::pos2(screen.right() - MARGIN, screen.bottom() - MARGIN),
        );

        let mut dismiss_id: Option<u64> = None;
        let mut do_clear_all = false;
        let mut clicked_action: Option<(u64, ToastAction)> = None;

        // Track hover over the whole deck rect (including a tiny bridge so moving to Clear all never collapses it).
        let pointer_over_deck = ctx
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|pos| area_rect.expand(6.0).contains(pos));
        if pointer_over_deck != self.toasts.expanded_hover {
            self.toasts.expanded_hover = pointer_over_deck;
            needs_anim = true;
        }

        egui::Area::new(egui::Id::new("pui-floating-toast-deck"))
            .order(egui::Order::Foreground)
            .fixed_pos(area_rect.min)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_clip_rect(screen);
                ui.allocate_exact_size(area_rect.size(), Sense::hover());

                // 1. Optional "Clear all (N)" pill above the expanded stack when >= 2 toasts.
                if total_count >= 2 && ease > 0.15 {
                    let pill_label = format!("Clear all ({total_count})");
                    let pill_galley = ui.painter().layout_no_wrap(
                        pill_label.clone(),
                        FontId::proportional(11.0),
                        colors.muted.gamma_multiply(ease),
                    );
                    let pill_w = pill_galley.size().x + 18.0;
                    let pill_h = 22.0;
                    let top_card_y = area_rect.bottom() - deck_h;
                    let pill_rect = egui::Rect::from_min_size(
                        egui::pos2(area_rect.right() - pill_w, top_card_y - pill_h - 6.0),
                        Vec2::new(pill_w, pill_h),
                    );
                    let resp = ui
                        .interact(pill_rect, egui::Id::new("toast-clear-all"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    ui.painter().rect_filled(
                        pill_rect,
                        99,
                        if resp.hovered() {
                            colors.hover
                        } else {
                            colors.sidebar
                        }
                        .gamma_multiply(ease),
                    );
                    ui.painter().rect_stroke(
                        pill_rect,
                        99,
                        Stroke::new(1.0, colors.border.gamma_multiply(ease)),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().galley(
                        pill_rect.center() - pill_galley.size() * 0.5,
                        pill_galley,
                        if resp.hovered() {
                            colors.text
                        } else {
                            colors.muted
                        }
                        .gamma_multiply(ease),
                    );
                    if resp.clicked() {
                        do_clear_all = true;
                    }
                }

                // 2. Render visible toasts back-to-front (oldest first, newest on top).
                for (idx, item) in visible.iter().enumerate() {
                    let from_front = (n - 1) - idx; // 0 = newest (front/bottom)
                    let enter = ease_out_cubic(item.enter_t);
                    let leave = ease_out_cubic(item.leave_t);

                    let ty_collapsed = (from_front as f32) * DECK_PEEK;
                    let ty_expanded = (from_front as f32) * (CARD_HEIGHT + STACK_GAP);
                    let ty = ty_collapsed + (ty_expanded - ty_collapsed) * ease;
                    let entry_slide = (1.0 - enter) * 18.0;
                    let exit_slide_x = leave * 36.0;

                    let scale_collapsed = (1.0 - (from_front as f32) * 0.05).max(0.86);
                    let scale =
                        (scale_collapsed + (1.0 - scale_collapsed) * ease) * (1.0 - 0.05 * leave);

                    let alpha_collapsed = (1.0 - (from_front as f32) * 0.24).max(0.38);
                    let alpha =
                        (alpha_collapsed + (1.0 - alpha_collapsed) * ease) * enter * (1.0 - leave);

                    let card_w = width * scale;
                    let card_x = area_rect.center().x - card_w * 0.5 + exit_slide_x;
                    let card_bottom = area_rect.bottom() - ty + entry_slide;
                    let card_rect = egui::Rect::from_min_size(
                        egui::pos2(card_x, card_bottom - CARD_HEIGHT),
                        Vec2::new(card_w, CARD_HEIGHT),
                    );

                    let accent = match item.kind {
                        ToastKind::Success => colors.green,
                        ToastKind::Info => colors.accent,
                        ToastKind::Warning => colors.amber,
                        ToastKind::Error => colors.red,
                    };

                    // Soft elevated shadow
                    ui.painter().rect_filled(
                        card_rect.translate(egui::vec2(0.0, 4.0)).expand(1.0),
                        11,
                        Color32::from_black_alpha((82.0 * alpha) as u8),
                    );
                    let bg = colors.sidebar.gamma_multiply(alpha);
                    let border = if item.kind == ToastKind::Error {
                        colors.red.gamma_multiply(0.42 * alpha)
                    } else {
                        colors.border.gamma_multiply(alpha)
                    };
                    ui.painter().rect_filled(card_rect, 10, bg);
                    ui.painter().rect_stroke(
                        card_rect,
                        10,
                        Stroke::new(1.0, border),
                        egui::StrokeKind::Inside,
                    );

                    // Interactive controls are clickable when not leaving AND (front card OR expanded).
                    let interactive = !item.leaving && (from_front == 0 || ease > 0.55);
                    let content_top = card_rect.top() + 11.0;

                    // Leading exact 1.5px vector status icon (circle-check / circle-i / triangle-! / circle-x)
                    let icon_center = egui::pos2(card_rect.left() + 20.0, content_top + 8.0);
                    draw_toast_status_icon(
                        ui,
                        icon_center,
                        item.kind,
                        accent.gamma_multiply(alpha),
                    );

                    // Right-side close `×` icon button
                    let close_rect = egui::Rect::from_center_size(
                        egui::pos2(card_rect.right() - 18.0, content_top + 8.0),
                        Vec2::splat(22.0),
                    );
                    let close_resp = ui.interact(
                        close_rect,
                        egui::Id::new(("toast-close", item.id)),
                        if interactive {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    if interactive && close_resp.hovered() {
                        ui.painter().rect_filled(close_rect, 5, colors.hover);
                    }
                    icons::draw(
                        ui,
                        close_rect,
                        Icon::Close,
                        if interactive && close_resp.hovered() {
                            colors.text
                        } else {
                            colors.muted
                        }
                        .gamma_multiply(alpha),
                    );
                    if interactive
                        && close_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Dismiss")
                            .clicked()
                    {
                        dismiss_id = Some(item.id);
                    }

                    // Optional compact inline action pill right beside `×`
                    let mut text_right = close_rect.left() - 8.0;
                    if let Some(act) = &item.action {
                        let act_galley = ui.painter().layout_no_wrap(
                            act.label().to_owned(),
                            FontId::proportional(11.0),
                            colors.accent.gamma_multiply(alpha),
                        );
                        let act_w = act_galley.size().x + 14.0;
                        let act_h = 22.0;
                        let act_rect = egui::Rect::from_min_size(
                            egui::pos2(close_rect.left() - 6.0 - act_w, content_top - 3.0),
                            Vec2::new(act_w, act_h),
                        );
                        text_right = act_rect.left() - 8.0;
                        let act_resp = ui.interact(
                            act_rect,
                            egui::Id::new(("toast-action", item.id)),
                            if interactive {
                                Sense::click()
                            } else {
                                Sense::hover()
                            },
                        );
                        ui.painter().rect_filled(
                            act_rect,
                            5,
                            if interactive && act_resp.hovered() {
                                colors.accent_bg
                            } else {
                                colors.surface
                            }
                            .gamma_multiply(alpha),
                        );
                        ui.painter().rect_stroke(
                            act_rect,
                            5,
                            Stroke::new(1.0, colors.border.gamma_multiply(alpha)),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().galley(
                            act_rect.center() - act_galley.size() * 0.5,
                            act_galley,
                            colors.accent.gamma_multiply(alpha),
                        );
                        if interactive
                            && act_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                        {
                            clicked_action = Some((item.id, act.clone()));
                        }
                    }

                    let full = match &item.detail {
                        Some(detail) => format!("{}\n{detail}", item.title),
                        None => item.title.clone(),
                    };
                    // Title + optional muted detail, clipped cleanly inside the card.
                    let text_left = icon_center.x + 15.0;
                    let text_clip = egui::Rect::from_min_max(
                        egui::pos2(text_left, card_rect.top() + 6.0),
                        egui::pos2(text_right, card_rect.bottom() - 6.0),
                    );
                    ui.interact(
                        text_clip,
                        egui::Id::new(("toast-text", item.id)),
                        Sense::hover(),
                    )
                    .on_hover_text(full);
                    let mut title_job = egui::text::LayoutJob::simple(
                        item.title.clone(),
                        FontId::new(12.5, egui::FontFamily::Name("body-bold".into())),
                        colors.text.gamma_multiply(alpha),
                        text_clip.width().max(1.0),
                    );
                    title_job.wrap.max_rows = if item.detail.is_some() { 1 } else { 2 };
                    let title_galley = ui.fonts(|f| f.layout_job(title_job));
                    ui.painter().with_clip_rect(text_clip).galley(
                        egui::pos2(text_left, content_top),
                        title_galley.clone(),
                        colors.text.gamma_multiply(alpha),
                    );
                    if let Some(detail) = &item.detail {
                        let mut detail_job = egui::text::LayoutJob::simple(
                            detail.clone(),
                            FontId::proportional(11.5),
                            colors.muted.gamma_multiply(alpha),
                            text_clip.width().max(1.0),
                        );
                        detail_job.wrap.max_rows = 1;
                        let detail_galley = ui.fonts(|f| f.layout_job(detail_job));
                        ui.painter().with_clip_rect(text_clip).galley(
                            egui::pos2(text_left, content_top + title_galley.size().y + 3.0),
                            detail_galley,
                            colors.muted.gamma_multiply(alpha),
                        );
                    }
                }

                // 3. Compact "N notifications" count badge on collapsed deck (fades out as deck opens).
                if total_count >= 2 && ease < 0.85 {
                    let badge_alpha = (1.0 - ease / 0.85).clamp(0.0, 1.0);
                    let label = format!("{total_count} notifications");
                    let galley = ui.painter().layout_no_wrap(
                        label,
                        FontId::new(10.5, egui::FontFamily::Name("body-bold".into())),
                        colors.accent.gamma_multiply(badge_alpha),
                    );
                    let bw = galley.size().x + 14.0;
                    let bh = 18.0;
                    let top_y = area_rect.bottom() - collapsed_h;
                    let brect = egui::Rect::from_min_size(
                        egui::pos2(area_rect.right() - bw - 10.0, top_y - bh * 0.5),
                        Vec2::new(bw, bh),
                    );
                    ui.painter()
                        .rect_filled(brect, 99, colors.surface.gamma_multiply(badge_alpha));
                    ui.painter().rect_stroke(
                        brect,
                        99,
                        Stroke::new(1.0, colors.border.gamma_multiply(badge_alpha)),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().galley(
                        brect.center() - galley.size() * 0.5,
                        galley,
                        colors.accent.gamma_multiply(badge_alpha),
                    );
                }
            });

        if do_clear_all {
            let sources = self.toasts.clear_all();
            for src in sources {
                self.clear_toast_source(src);
            }
        } else if let Some((id, act)) = clicked_action {
            if let Some(src) = self.toasts.dismiss(id) {
                self.clear_toast_source(src);
            }
            self.run_toast_action(act);
        } else if let Some(id) = dismiss_id
            && let Some(src) = self.toasts.dismiss(id)
        {
            self.clear_toast_source(src);
        }

        // Request smooth repaint ONLY while animating or counting down an active non-error toast.
        if needs_anim {
            ctx.request_repaint();
        } else if !self.toasts.expanded_hover
            && self
                .toasts
                .items
                .iter()
                .any(|t| matches!(t.kind, ToastKind::Success | ToastKind::Info))
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonner_depth_deck_stacks_expands_on_hover_and_clears_backing_sources() {
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.factory.notice = Some("Intent launched in Software Factory.".into());
        app.state.error = Some("Remote push rejected.".into());

        let run = |app: &mut Pui, time: f64, hover: Option<egui::Pos2>| {
            let mut events = Vec::new();
            if let Some(pos) = hover {
                events.push(egui::Event::PointerMoved(pos));
            }
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1280.0, 800.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| app.show_toasts(ctx),
            );
        };

        run(&mut app, 1.0, None);
        assert_eq!(app.toasts.len(), 2);
        assert_eq!(app.toasts.expand_progress(), 0.0);

        // Hover bottom-right toast deck and step animation frames -> fans open cleanly.
        let deck_spot = egui::pos2(1280.0 - 100.0, 800.0 - 40.0);
        for step in 1..=8 {
            run(&mut app, 1.0 + step as f64 * 0.05, Some(deck_spot));
        }
        assert!(
            app.toasts.expand_progress() > 0.9,
            "hovering deck must smoothly expand stack: {}",
            app.toasts.expand_progress()
        );

        // Move pointer away -> smoothly regroups back to collapsed depth deck.
        let away = egui::pos2(200.0, 200.0);
        for step in 1..=10 {
            run(&mut app, 1.5 + step as f64 * 0.05, Some(away));
        }
        assert!(
            app.toasts.expand_progress() < 0.05,
            "moving away must regroup deck: {}",
            app.toasts.expand_progress()
        );

        // Clear all marks all toasts leaving, clears backing sources immediately, and animates out.
        let sources = app.toasts.clear_all();
        for src in sources {
            app.clear_toast_source(src);
        }
        assert_eq!(app.toasts.active_len(), 0);
        assert!(app.factory.notice.is_none());
        assert!(app.state.error.is_none());
        for step in 1..=6 {
            run(&mut app, 2.2 + step as f64 * 0.05, Some(away));
        }
        assert!(app.toasts.is_empty());
    }
}
