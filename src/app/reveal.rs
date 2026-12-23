//! Takes the user to one row: scrolls it into view, then marks it for a few seconds.
use super::*;

const VISIBLE: f64 = 3.0;
const FADE: f64 = 0.6;
/// Rows can depend on a list that is still loading.
const GIVE_UP: f64 = 6.0;

#[derive(Clone)]
struct Request {
    key: String,
    /// Used when `key` is not on the page, e.g. a row behind a disabled feature.
    fallback: Option<String>,
    asked_at: f64,
    shown_at: Option<f64>,
    passes: u8,
}

fn id() -> egui::Id {
    egui::Id::new("reveal-request")
}
fn load(ctx: &egui::Context) -> Option<Request> {
    ctx.data(|d| d.get_temp(id()))
}
fn store(ctx: &egui::Context, request: Request) {
    ctx.data_mut(|d| d.insert_temp(id(), request));
}

pub(super) fn request(ctx: &egui::Context, key: &str, fallback: Option<&str>) {
    store(
        ctx,
        Request {
            key: key.into(),
            fallback: fallback.map(str::to_owned),
            asked_at: ctx.input(|i| i.time),
            shown_at: None,
            passes: 0,
        },
    );
    ctx.request_repaint();
}
pub(super) fn clear(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<Request>(id()));
}
/// True until the row has been shown, so callers can expand what contains it.
pub(super) fn wants(ctx: &egui::Context, key: &str) -> bool {
    load(ctx).is_some_and(|r| r.shown_at.is_none() && r.key == key)
}

/// Draws `add` and marks the space it used.
pub(super) fn around<R>(ui: &mut egui::Ui, key: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let start = ui.cursor().min;
    let width = ui.available_width();
    let result = add(ui);
    let bottom = ui.min_rect().bottom().max(start.y);
    mark(
        ui,
        key,
        egui::Rect::from_min_max(start, egui::pos2(start.x + width, bottom)),
        true,
    );
    result
}

/// `scroll` must be false outside a scroll area: the next one would take the request.
pub(super) fn mark(ui: &egui::Ui, key: &str, rect: egui::Rect, scroll: bool) {
    let ctx = ui.ctx();
    #[cfg(test)]
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("reveal-seen", key)), rect));
    let Some(mut request) = load(ctx).filter(|r| r.key == key) else {
        return;
    };
    let now = ctx.input(|i| i.time);
    let shown_at = *request.shown_at.get_or_insert_with(|| {
        request.passes = 0;
        now
    });
    // Twice: the first pass of a newly opened page can still change its layout.
    if scroll && request.passes < 2 {
        ui.scroll_to_rect_animation(
            rect,
            Some(Align::Center),
            egui::style::ScrollAnimation::none(),
        );
        ctx.request_repaint();
    }
    request.passes = request.passes.saturating_add(1);
    store(ctx, request);
    let left = VISIBLE + FADE - (now - shown_at);
    if left <= 0.0 {
        clear(ctx);
        return;
    }
    let strength = (left / FADE).clamp(0.0, 1.0) as f32;
    let accent = theme::palette(ctx).accent;
    let rect = rect.shrink(3.0);
    // Not the row's own painter, which fades inside disabled settings.
    let painter = ctx
        .layer_painter(ui.layer_id())
        .with_clip_rect(ui.clip_rect());
    painter.rect_filled(rect, 8, accent.gamma_multiply(0.14 * strength));
    painter.rect_stroke(
        rect,
        8,
        Stroke::new(1.5, accent.gamma_multiply(strength)),
        egui::StrokeKind::Inside,
    );
    if left > FADE {
        ctx.request_repaint_after(Duration::from_secs_f64(left - FADE));
    } else {
        ctx.request_repaint();
    }
}

/// Call after the page was drawn.
pub(super) fn settle(ctx: &egui::Context) {
    let Some(mut request) = load(ctx).filter(|r| r.shown_at.is_none()) else {
        return;
    };
    if ctx.input(|i| i.time) - request.asked_at > GIVE_UP {
        clear(ctx);
        return;
    }
    request.passes = request.passes.saturating_add(1);
    if request.passes >= 3
        && let Some(fallback) = request.fallback.take()
    {
        request.key = fallback;
        request.passes = 0;
    }
    store(ctx, request);
    ctx.request_repaint_after(Duration::from_millis(100));
}
