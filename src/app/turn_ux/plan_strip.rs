//! Focus list: the current step first, then what's next, finished steps folded last.
//! Every row has a fixed height, so the target height is exact and never estimated.
use super::*;
use egui::emath::GuiRounding as _;

const HEADER: f32 = 36.0;
const ROW: f32 = 26.0;
const PAD_X: f32 = 11.0;
const PAD_TOP: f32 = 3.0;
const PAD_BOTTOM: f32 = 9.0;
const GAP: f32 = 9.0;
const ICON: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Click {
    Plan,
    Finished,
}

/// CSS `cubic-bezier(.22, .8, .3, 1)`.
fn ease(x: f32) -> f32 {
    let curve = |t: f32, a: f32, b: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..16 {
        let mid = (low + high) / 2.0;
        if curve(mid, 0.22, 0.3) < x {
            low = mid;
        } else {
            high = mid;
        }
    }
    curve((low + high) / 2.0, 0.8, 1.0)
}

/// Interruptible like a CSS transition: a new target continues from the shown value.
#[derive(Clone, Copy)]
struct Tween {
    from: f32,
    to: f32,
    elapsed: f32,
    duration: f32,
}
impl Tween {
    fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            elapsed: 1.0,
            duration: 1.0,
        }
    }
    fn value(&self) -> f32 {
        let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
        if t >= 1.0 {
            self.to
        } else {
            self.from + (self.to - self.from) * ease(t)
        }
    }
    fn moving(&self) -> bool {
        self.elapsed < self.duration
    }
    fn step(&mut self, to: f32, duration: f32, delay: f32, dt: f32) {
        if to != self.to {
            *self = Self {
                from: self.value(),
                to,
                elapsed: -delay,
                duration,
            };
        } else if self.moving() {
            self.elapsed += dt;
        }
    }
}

#[derive(Clone, Copy)]
struct Motion {
    time: f64,
    /// Visible body height, and the height it settles at while open.
    body: Tween,
    open_height: f32,
    scrolls: bool,
    finished: Tween,
    fade: Tween,
    title: Tween,
    chevron: Tween,
    fold_chevron: Tween,
}

fn motion_id(chat: &str) -> egui::Id {
    egui::Id::new(("turn-plan-motion", chat))
}

/// Advance once per frame, before the panel that contains the strip is laid out. egui sizes
/// that panel from the previous frame, which would push the composer down and back.
pub(super) fn prepare(
    ctx: &egui::Context,
    plan: Option<&TurnPlan>,
    chat: &str,
    panel: egui::Id,
    available: f32,
    queue: f32,
) {
    let height = queue + plan.map_or(0.0, |plan| advance(ctx, plan, chat, available));
    let last_id = egui::Id::new("turn-plan-last-height");
    let last = ctx.data(|d| d.get_temp::<f32>(last_id)).unwrap_or(height);
    ctx.data_mut(|d| d.insert_temp(last_id, height));
    if last != height
        && let Some(mut state) = egui::containers::panel::PanelState::load(ctx, panel)
    {
        state.rect.min.y -= height - last;
        ctx.data_mut(|d| d.insert_persisted(panel, state));
    }
}

fn advance(ctx: &egui::Context, plan: &TurnPlan, chat: &str, available: f32) -> f32 {
    let (done, total) = plan.counts();
    let all_done = plan.all_completed();
    let finished = if plan.finished_open || all_done {
        done as f32 * ROW
    } else {
        0.0
    };
    let fold = if done > 0 && !all_done { ROW } else { 0.0 };
    let content = PAD_TOP + (total - done) as f32 * ROW + fold + finished + PAD_BOTTOM;
    let limit = (available * 0.45).clamp(116.0, 380.0);
    let open_height = content.min(limit);
    let open = if plan.expanded { 1.0 } else { 0.0 };
    let fold_open = if plan.finished_open { 1.0 } else { 0.0 };
    let body = open_height * open;

    let id = motion_id(chat);
    let now = ctx.input(|i| i.time);
    let mut motion = ctx.data(|d| d.get_temp::<Motion>(id)).unwrap_or(Motion {
        time: now,
        body: Tween::at(body),
        open_height,
        scrolls: false,
        finished: Tween::at(finished),
        fade: Tween::at(open),
        title: Tween::at(open),
        chevron: Tween::at(open),
        fold_chevron: Tween::at(fold_open),
    });
    // A slow frame continues the motion instead of skipping ahead.
    let dt = ((now - motion.time) as f32).clamp(0.0, 1.0 / 30.0);
    motion.time = now;
    let changed = motion.body.to != body
        || motion.finished.to != finished
        || motion.chevron.to != open
        || motion.fold_chevron.to != fold_open;
    if changed && !theme::allow_motion(ctx) {
        motion.body = Tween::at(body);
        motion.finished = Tween::at(finished);
        motion.fade = Tween::at(open);
        motion.title = Tween::at(open);
        motion.chevron = Tween::at(open);
        motion.fold_chevron = Tween::at(fold_open);
    } else {
        motion.body.step(body, 0.26, 0.0, dt);
        motion.finished.step(finished, 0.24, 0.0, dt);
        motion.fade.step(open, 0.16, 0.05 * open, dt);
        motion.title.step(open, 0.16, 0.0, dt);
        motion.chevron.step(open, 0.24, 0.0, dt);
        motion.fold_chevron.step(fold_open, 0.24, 0.0, dt);
    }
    motion.open_height = open_height;
    motion.scrolls = content > limit;
    let moving = [
        motion.body,
        motion.finished,
        motion.fade,
        motion.title,
        motion.chevron,
        motion.fold_chevron,
    ]
    .iter()
    .any(Tween::moving);
    ctx.data_mut(|d| d.insert_temp(id, motion));
    if moving {
        ctx.request_repaint();
    }
    // Whole pixels keep the composer and the text perfectly still.
    motion.body.value().round_to_pixels(ctx.pixels_per_point())
}

/// One elided line, centered on `center_y`. Returns its width and whether it was cut.
fn text(
    painter: &egui::Painter,
    value: &str,
    left: f32,
    center_y: f32,
    width: f32,
    bold: bool,
    color: Color32,
) -> (f32, bool) {
    let font = FontId::proportional(12.0);
    let mut job = egui::text::LayoutJob::simple_singleline(value.replace('\n', " "), font, color);
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = painter.layout_job(job);
    let result = (galley.size().x, galley.elided);
    let pos = egui::pos2(left, center_y - galley.size().y / 2.0);
    if bold {
        // Semibold system font: the app's named bold family is Arial, which looks foreign here.
        painter.galley(pos + egui::vec2(0.4, 0.0), galley.clone(), color);
    }
    painter.galley(pos, galley, color);
    result
}

fn indicator(
    painter: &egui::Painter,
    center: egui::Pos2,
    status: StepStatus,
    colors: &theme::Palette,
    alpha: f32,
) {
    match status {
        StepStatus::Completed => {
            painter.add(egui::Shape::line(
                [(-4.5, 0.5), (-1.5, 3.5), (4.5, -3.5)]
                    .map(|(x, y)| center + egui::vec2(x, y))
                    .to_vec(),
                Stroke::new(1.5, colors.green.gamma_multiply(alpha)),
            ));
        }
        StepStatus::InProgress => {
            painter.circle_filled(center, 4.0, colors.accent.gamma_multiply(alpha));
        }
        StepStatus::Blocked => {
            painter.circle_filled(center, 4.0, colors.red.gamma_multiply(alpha));
        }
        StepStatus::Pending => {
            painter.circle_stroke(
                center,
                3.35,
                Stroke::new(1.3, colors.dim.gamma_multiply(alpha)),
            );
        }
    }
}

/// Points right at `turn` 0 and down at 1.
fn chevron(painter: &egui::Painter, center: egui::Pos2, size: f32, turn: f32, color: Color32) {
    let rotation = egui::emath::Rot2::from_angle(turn * std::f32::consts::FRAC_PI_2);
    let scale = size / 12.0;
    painter.add(egui::Shape::line(
        [(-1.5, -3.5), (2.0, 0.0), (-1.5, 3.5)]
            .map(|(x, y)| center + rotation * (egui::vec2(x, y) * scale))
            .to_vec(),
        Stroke::new(1.4 * scale, color),
    ));
}

fn segments(
    painter: &egui::Painter,
    right: f32,
    center_y: f32,
    limit: f32,
    plan: &TurnPlan,
    colors: &theme::Palette,
) -> f32 {
    let count = plan.steps.len().max(1) as f32;
    let width = ((limit - 2.0 * (count - 1.0)) / count).clamp(2.0, 8.0);
    let left = right - width * count - 2.0 * (count - 1.0);
    for (index, step) in plan.steps.iter().enumerate() {
        let color = match step.status {
            StepStatus::Completed => colors.green,
            StepStatus::InProgress => colors.accent,
            StepStatus::Blocked => colors.red,
            StepStatus::Pending => blend_color(colors.border, colors.text, 0.045),
        };
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(left + index as f32 * (width + 2.0), center_y - 1.5),
                Vec2::new(width, 3.0),
            ),
            1.5,
            color,
        );
    }
    left
}

fn step_row(
    ui: &mut egui::Ui,
    step: &PlanStep,
    current: bool,
    colors: &theme::Palette,
    alpha: f32,
) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), Sense::hover());
    let center = rect.center().y;
    indicator(
        ui.painter(),
        egui::pos2(rect.left() + ICON / 2.0, center),
        step.status,
        colors,
        alpha,
    );
    let color = if step.status == StepStatus::Blocked {
        colors.red
    } else if current {
        colors.text
    } else {
        colors.muted
    };
    let left = rect.left() + ICON + GAP;
    let (_, cut) = text(
        ui.painter(),
        &step.label,
        left,
        center,
        rect.right() - left,
        current,
        color.gamma_multiply(alpha),
    );
    if cut {
        response.on_hover_text(&step.label);
    }
}

pub(super) fn show(ui: &mut egui::Ui, plan: &TurnPlan, chat: &str) -> Option<Click> {
    let colors = theme::palette(ui.ctx());
    let motion = ui.data(|d| d.get_temp::<Motion>(motion_id(chat)))?;
    let body = motion
        .body
        .value()
        .round_to_pixels(ui.ctx().pixels_per_point());
    let (done, total) = plan.counts();
    let all_done = plan.all_completed();
    let active = plan.active_step().filter(|_| !all_done);
    let mut click = None;

    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), HEADER + body + 2.0),
        Sense::hover(),
    );
    ui.painter().rect_filled(rect, 9, colors.sidebar);
    let header = egui::Rect::from_min_size(
        rect.min + Vec2::splat(1.0),
        Vec2::new(rect.width() - 2.0, HEADER),
    );
    let response = ui
        .interact(header, ui.id().with("turn-plan-header"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            if plan.expanded {
                "Collapse plan"
            } else {
                "Expand plan"
            },
        )
    });
    if response.clicked() {
        click = Some(Click::Plan);
    }
    if response.hovered() {
        let bottom = if body > 0.0 { 0 } else { 8 };
        ui.painter().rect_filled(
            header,
            egui::CornerRadius {
                nw: 8,
                ne: 8,
                sw: bottom,
                se: bottom,
            },
            blend_color(colors.sidebar, colors.hover, 0.55),
        );
    }
    let (left, right, center) = (
        header.left() + PAD_X,
        header.right() - PAD_X,
        header.center().y,
    );
    indicator(
        ui.painter(),
        egui::pos2(left + ICON / 2.0, center),
        active.map_or(StepStatus::Completed, |step| step.status),
        colors,
        1.0,
    );
    chevron(
        ui.painter(),
        egui::pos2(right - 6.0, center),
        12.0,
        motion.chevron.value(),
        colors.muted,
    );
    let bar_left = segments(
        ui.painter(),
        right - 12.0 - GAP,
        center,
        (header.width() * 0.3).min(158.0),
        plan,
        colors,
    );
    let count = ui.painter().layout_no_wrap(
        format!("{done}/{total}"),
        FontId::proportional(12.0),
        colors.muted,
    );
    let count_left = bar_left - GAP - count.size().x;
    ui.painter().galley(
        egui::pos2(count_left, center - count.size().y / 2.0),
        count,
        colors.muted,
    );
    // Closed: the current step. Open: the plan title, since the step is the first row.
    let label_left = left + ICON + GAP;
    let label_width = count_left - GAP - label_left;
    let title = plan.title.as_deref().unwrap_or("Plan");
    let title_alpha = if active.is_some() {
        motion.title.value()
    } else {
        1.0
    };
    let mut cut = false;
    if let Some(step) = active
        && title_alpha < 1.0
    {
        cut |= text(
            ui.painter(),
            &step.label,
            label_left,
            center,
            label_width,
            false,
            colors.text.gamma_multiply(1.0 - title_alpha),
        )
        .1;
    }
    if title_alpha > 0.0 {
        cut |= text(
            ui.painter(),
            title,
            label_left,
            center,
            label_width,
            false,
            colors.muted.gamma_multiply(title_alpha),
        )
        .1;
    }
    let focused = response.has_focus();
    if cut {
        response.on_hover_text(match active {
            Some(step) if !plan.expanded => step.label.as_str(),
            _ => title,
        });
    }

    if body > 0.0 {
        let alpha = motion.fade.value();
        let top = header.bottom();
        let visible = egui::Rect::from_min_max(
            egui::pos2(header.left(), top),
            egui::pos2(header.right(), top + body),
        );
        // The list is laid out at its final size and revealed, never squeezed.
        let viewport = egui::Rect::from_min_size(
            visible.min,
            Vec2::new(visible.width(), motion.open_height.max(body)),
        );
        let mut list = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("turn-plan-list")
                .max_rect(viewport)
                .layout(Layout::top_down(Align::Min)),
        );
        list.set_clip_rect(visible.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt(("turn-plan-steps", chat))
            .max_height(viewport.height())
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .scroll_bar_visibility(if motion.scrolls && !motion.body.moving() {
                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
            } else {
                egui::scroll_area::ScrollBarVisibility::AlwaysHidden
            })
            .show(&mut list, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(PAD_TOP);
                let width = visible.width() - PAD_X * 2.0;
                ui.horizontal_top(|ui| {
                    ui.add_space(PAD_X);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        if let Some(step) = active {
                            step_row(ui, step, true, colors, alpha);
                        }
                        for step in &plan.steps {
                            if step.status != StepStatus::Completed
                                && active.is_none_or(|active| active.id != step.id)
                            {
                                step_row(ui, step, false, colors, alpha);
                            }
                        }
                        if done > 0 && !all_done && fold_row(ui, plan, done, &motion, colors) {
                            click = Some(Click::Finished);
                        }
                        let shown = motion.finished.value();
                        if shown > 0.0 {
                            let (area, _) =
                                ui.allocate_exact_size(Vec2::new(width, shown), Sense::hover());
                            let mut rows = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(egui::Rect::from_min_size(
                                        area.min,
                                        Vec2::new(width, done as f32 * ROW),
                                    ))
                                    .layout(Layout::top_down(Align::Min)),
                            );
                            rows.set_clip_rect(area.intersect(ui.clip_rect()));
                            for step in &plan.steps {
                                if step.status == StepStatus::Completed {
                                    step_row(&mut rows, step, false, colors, alpha);
                                }
                            }
                        }
                    });
                });
                ui.add_space(PAD_BOTTOM);
            });
    }
    ui.painter().rect_stroke(
        rect,
        9,
        Stroke::new(
            1.0,
            if focused {
                colors.accent
            } else {
                colors.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    click
}

fn fold_row(
    ui: &mut egui::Ui,
    plan: &TurnPlan,
    done: usize,
    motion: &Motion,
    colors: &theme::Palette,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            if plan.finished_open {
                "Hide finished steps"
            } else {
                "Show finished steps"
            },
        )
    });
    let alpha = motion.fade.value();
    let center = rect.center().y;
    indicator(
        ui.painter(),
        egui::pos2(rect.left() + ICON / 2.0, center),
        StepStatus::Completed,
        colors,
        alpha,
    );
    let left = rect.left() + ICON + GAP;
    let hot = response.hovered() || response.has_focus();
    let (width, _) = text(
        ui.painter(),
        &format!("{done} finished"),
        left,
        center,
        rect.right() - left,
        false,
        if hot { colors.muted } else { colors.dim }.gamma_multiply(alpha),
    );
    chevron(
        ui.painter(),
        egui::pos2(left + width + GAP + 5.0, center),
        10.0,
        motion.fold_chevron.value(),
        colors.muted.gamma_multiply(alpha),
    );
    response.clicked()
}
