//! Gateway budget section of the usage popover: forecast, daily spend and model breakdown.
use super::{AccountUsage, level};
use crate::theme::Palette;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Utc};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Layout, Rect, RichText, Sense, Stroke,
    Vec2,
};

/// Calendar days (today included) averaged for the forecast.
const PACE_DAYS: u32 = 7;
/// Fewer days than this say too little about the pace.
const MIN_PACE_DAYS: u32 = 3;
/// Models listed before the rest are grouped.
const TOP_MODELS: usize = 4;
const CHART_HEIGHT: f32 = 64.0;

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Outlook {
    /// No limit is configured.
    Unlimited,
    /// A limit, but no reset date or too little history to forecast.
    Unknown,
    OnTrack {
        reset: NaiveDate,
    },
    RunsOut {
        date: NaiveDate,
        reset: NaiveDate,
    },
    UsedUp,
}
#[derive(Debug, PartialEq)]
pub(super) struct Budget {
    pub outlook: Outlook,
    pub left: Option<f64>,
    pub reset: Option<NaiveDate>,
    /// Even daily spend that makes the remaining budget last until the reset.
    pub suggested: Option<f64>,
}

fn parse_day(date: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(date.get(..10)?, "%Y-%m-%d").ok()
}
/// Budget resets are UTC; a value without a zone or time is read as UTC.
fn parse_reset(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|t| t.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|t| t.and_utc())
        })
        .or_else(|| Some(parse_day(value)?.and_hms_opt(0, 0, 0)?.and_utc()))
}
fn same_month(a: NaiveDate, b: NaiveDate) -> bool {
    (a.year(), a.month()) == (b.year(), b.month())
}

impl Budget {
    pub(super) fn new(data: &AccountUsage, now_ms: f64) -> Self {
        let now = DateTime::from_timestamp_millis(now_ms as i64).unwrap_or_default();
        let reset_at = data.reset.as_deref().and_then(parse_reset);
        let reset = reset_at.map(|t| t.date_naive());
        let Some(max) = data.max.filter(|n| *n > 0.0) else {
            return Self {
                outlook: Outlook::Unlimited,
                left: None,
                reset,
                suggested: None,
            };
        };
        let left = (max - data.spend).max(0.0);
        if left <= 0.0 {
            return Self {
                outlook: Outlook::UsedUp,
                left: Some(0.0),
                reset,
                suggested: None,
            };
        }
        // An elapsed reset means the report is stale: show plain numbers, no forecast.
        let upcoming = reset_at.filter(|t| *t > now);
        let suggested = upcoming.map(|t| {
            let days = (t - now).num_seconds() as f64 / 86_400.0;
            left / days.round().max(1.0)
        });
        let outlook = match (upcoming, pace(data, now.date_naive())) {
            (Some(reset_at), Some(pace)) => {
                let reset = reset_at.date_naive();
                let seconds = left / pace * 86_400.0;
                if pace > 0.0 && seconds < (reset_at - now).num_seconds() as f64 {
                    Outlook::RunsOut {
                        date: (now + chrono::Duration::seconds(seconds as i64)).date_naive(),
                        reset,
                    }
                } else {
                    Outlook::OnTrack { reset }
                }
            }
            _ => Outlook::Unknown,
        };
        Self {
            outlook,
            left: Some(left),
            reset,
            suggested,
        }
    }
}
/// Average spend per calendar day over the last week, or since the month started when that is
/// shorter (the report only covers this month). Days without activity count as zero.
fn pace(data: &AccountUsage, today: NaiveDate) -> Option<f64> {
    if data.days.is_empty() || !same_month(parse_day(&data.month)?, today) {
        return None;
    }
    let days = today.day().min(PACE_DAYS);
    if days < MIN_PACE_DAYS {
        return None;
    }
    let from = today - chrono::Duration::days(i64::from(days) - 1);
    let spend: f64 = data
        .days
        .iter()
        .filter(|d| parse_day(&d.date).is_some_and(|date| date >= from))
        .map(|d| d.spend)
        .sum();
    Some(spend / f64::from(days))
}
/// Every calendar day from the first active one through today, gaps filled with zero.
pub(super) fn timeline(data: &AccountUsage, now_ms: f64) -> Vec<(NaiveDate, f64, u64)> {
    let days: std::collections::BTreeMap<_, _> = data
        .days
        .iter()
        .filter_map(|d| Some((parse_day(&d.date)?, (d.spend, d.requests))))
        .collect();
    let (Some((&first, _)), Some((&last, _))) = (days.first_key_value(), days.last_key_value())
    else {
        return Vec::new();
    };
    let today = DateTime::from_timestamp_millis(now_ms as i64)
        .unwrap_or_default()
        .date_naive();
    // A report left over from an earlier month ends at its own last day.
    let end = if same_month(last, today) {
        last.max(today)
    } else {
        last
    };
    first
        .iter_days()
        .take_while(|d| *d <= end)
        .take(62)
        .map(|d| {
            let (spend, requests) = days.get(&d).copied().unwrap_or_default();
            (d, spend, requests)
        })
        .collect()
}

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
/// Whole dollars; amounts under $10 keep cents so small spend is not shown as $0.
pub(super) fn money(n: f64) -> String {
    let n = n.max(0.0);
    if n > 0.0 && n < 9.995 {
        format!("${n:.2}")
    } else {
        format!("${}", grouped(n.round() as u64))
    }
}
fn requests(n: u64) -> String {
    format!("{} request{}", grouped(n), if n == 1 { "" } else { "s" })
}
fn short(date: NaiveDate) -> String {
    date.format("%b %-d").to_string()
}

fn bold(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text)
        .font(FontId::new(size, FontFamily::Name("body-bold".into())))
        .color(color)
}
fn label(ui: &mut egui::Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).truncate())
}
/// One line with `left` truncated before it can reach `right`.
fn line(
    ui: &mut egui::Ui,
    height: f32,
    left: impl FnOnce(&mut egui::Ui),
    right: Option<RichText>,
) -> egui::Response {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), height),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.set_min_size(Vec2::new(ui.available_width(), height));
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some(right) = right {
                ui.label(right);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                left(ui);
            });
        },
    )
    .response
}

pub(super) fn show(ui: &mut egui::Ui, data: &AccountUsage, now_ms: f64) {
    let colors = crate::theme::palette(ui.ctx());
    let budget = Budget::new(data, now_ms);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.spacing_mut().interact_size.y = 16.0;
        headline(ui, colors, data, &budget);
        meter(ui, colors, data, &budget);
        ui.add_space(16.0);
        daily(ui, colors, data, &budget, now_ms);
        ui.add_space(16.0);
        models(ui, colors, data);
    });
}

fn headline(ui: &mut egui::Ui, colors: &Palette, data: &AccountUsage, budget: &Budget) {
    let (title, color, detail) = match budget.outlook {
        Outlook::RunsOut { date, reset } => {
            let before = match (reset - date).num_days() {
                0 => "Less than a day".into(),
                1 => "1 day".into(),
                n => format!("{n} days"),
            };
            (
                format!("Runs out ~{}", short(date)),
                colors.amber,
                Some(format!("{before} before the {} reset", short(reset))),
            )
        }
        Outlook::UsedUp => ("Budget used up".into(), colors.red, None),
        Outlook::OnTrack { reset } => (
            format!("{} left", money(budget.left.unwrap_or_default())),
            colors.text,
            Some(format!("On track to last until {}", short(reset))),
        ),
        Outlook::Unknown => (
            format!("{} left", money(budget.left.unwrap_or_default())),
            colors.text,
            None,
        ),
        Outlook::Unlimited => (
            format!("{} spent", money(data.spend)),
            colors.text,
            Some("No budget limit".into()),
        ),
    };
    let title = label(ui, bold(title, 26.0, color));
    if budget.outlook == Outlook::Unlimited {
        // No budget bar to carry it.
        title.on_hover_text(all_time(data));
    }
    if let Some(detail) = detail {
        label(ui, RichText::new(detail).size(12.0).color(colors.muted));
    }
}
fn all_time(data: &AccountUsage) -> String {
    format!("{} all-time", money(data.total))
}

fn meter(ui: &mut egui::Ui, colors: &Palette, data: &AccountUsage, budget: &Budget) {
    let resets = budget.reset.map(|d| {
        RichText::new(format!("Resets {}", short(d)))
            .size(11.0)
            .color(colors.muted)
    });
    let (Some(ratio), Some(max)) = (data.ratio(), data.max) else {
        if let Some(resets) = resets {
            label(ui, resets);
        }
        return;
    };
    let mut tone = level(colors, ratio);
    let warned = matches!(budget.outlook, Outlook::RunsOut { .. } | Outlook::UsedUp);
    if warned && tone == colors.accent {
        tone = colors.amber;
    }
    let left = if warned {
        format!("{} left", money(budget.left.unwrap_or_default()))
    } else {
        "Budget".into()
    };
    ui.add_space(14.0);
    let percent = if tone == colors.accent {
        colors.muted
    } else {
        tone
    };
    line(
        ui,
        16.0,
        |ui| {
            label(ui, bold(left, 12.0, colors.text));
        },
        Some(
            RichText::new(format!("{:.0}% used", ratio * 100.0))
                .size(12.0)
                .color(percent),
        ),
    );
    // The hover target includes the space around the thin bar.
    let (hit, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    let bar = Rect::from_center_size(hit.center(), Vec2::new(hit.width(), 6.0));
    ui.painter().rect_filled(bar, 3, colors.border);
    let mut fill = bar;
    fill.set_width(bar.width() * ratio.clamp(0.0, 1.0));
    ui.painter().rect_filled(fill, 3, tone);
    response.on_hover_text(all_time(data));
    line(
        ui,
        14.0,
        |ui| {
            let text = format!("{} of {}", money(data.spend), money(max));
            label(ui, RichText::new(text).size(11.0).color(colors.muted));
        },
        resets,
    );
}

fn daily(ui: &mut egui::Ui, colors: &Palette, data: &AccountUsage, budget: &Budget, now_ms: f64) {
    let days = timeline(data, now_ms);
    let over = matches!(budget.outlook, Outlook::RunsOut { .. });
    let suggestion = budget.suggested.map(|n| {
        let legend = if days.is_empty() { "" } else { "- - " };
        RichText::new(format!("{legend}Suggested {}/day", money(n)))
            .size(11.0)
            .color(if over { colors.amber } else { colors.muted })
    });
    line(
        ui,
        16.0,
        |ui| {
            label(ui, bold("Daily spend", 12.0, colors.text));
        },
        suggestion,
    );
    ui.add_space(8.0);
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        ui.label(crate::theme::small(ui, "No daily activity reported yet."));
        return;
    };
    let (chart, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), CHART_HEIGHT),
        Sense::hover(),
    );
    // Scaled to fit the suggestion too, so its line is always inside the chart.
    let top = days
        .iter()
        .map(|d| d.1)
        .chain(budget.suggested)
        .fold(0.01, f64::max);
    let height = |spend: f64| chart.height() * (spend / top) as f32;
    let gap = if days.len() > 16 { 2.0 } else { 4.0 };
    let step = (chart.width() + gap) / days.len() as f32;
    for (i, (date, spend, count)) in days.iter().enumerate() {
        let left = chart.left() + step * i as f32;
        let column = Rect::from_min_max(
            egui::pos2(left, chart.top()),
            egui::pos2(left + step - gap, chart.bottom()),
        );
        let mut bar = column;
        bar.set_top(chart.bottom() - height(*spend).max(2.0));
        let color = if *spend > 0.0 {
            colors.accent
        } else {
            colors.border
        };
        let radius = CornerRadius {
            nw: 2,
            ne: 2,
            sw: 0,
            se: 0,
        };
        ui.painter().rect_filled(bar, radius, color);
        let text = format!("{}: {}, {}", short(*date), money(*spend), requests(*count));
        let response = ui.interact(
            column.expand2(Vec2::new(gap / 2.0, 0.0)),
            ui.id().with(("usage-day", i)),
            Sense::hover(),
        );
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.clone()));
        response.on_hover_text(text);
    }
    if let Some(suggested) = budget.suggested {
        let y = chart.bottom() - height(suggested).max(1.0);
        let y = y.max(chart.top() + 0.5);
        let color = if over { colors.amber } else { colors.text };
        ui.painter().extend(egui::Shape::dashed_line(
            &[egui::pos2(chart.left(), y), egui::pos2(chart.right(), y)],
            Stroke::new(1.0, color),
            3.0,
            3.0,
        ));
    }
    ui.add_space(4.0);
    let small = |date| RichText::new(short(date)).size(11.0).color(colors.muted);
    line(
        ui,
        14.0,
        |ui| {
            label(ui, small(first.0));
        },
        (days.len() > 1).then(|| small(last.0)),
    );
}

fn models(ui: &mut egui::Ui, colors: &Palette, data: &AccountUsage) {
    line(
        ui,
        16.0,
        |ui| {
            label(ui, bold("Models", 12.0, colors.text));
        },
        Some(
            RichText::new(requests(data.requests))
                .size(11.0)
                .color(colors.muted),
        ),
    );
    if data.models.is_empty() {
        return;
    }
    // "1 more" would take the same row as the model itself.
    let shown = if data.models.len() <= TOP_MODELS + 1 {
        data.models.len()
    } else {
        TOP_MODELS
    };
    let (top, rest) = data.models.split_at(shown);
    let rest_spend: f64 = rest.iter().map(|m| m.spend).sum();
    let shade = |i: usize| match i {
        0 => colors.accent,
        1 => colors.accent.lerp_to_gamma(colors.sidebar, 0.26),
        2 => colors.accent.lerp_to_gamma(colors.sidebar, 0.49),
        3 => colors.accent.lerp_to_gamma(colors.sidebar, 0.66),
        _ => colors.dim.lerp_to_gamma(colors.sidebar, 0.5),
    };
    ui.add_space(8.0);
    let mut parts: Vec<f64> = top.iter().map(|m| m.spend).collect();
    if !rest.is_empty() {
        parts.push(rest_spend);
    }
    stack(ui, colors, &parts, shade);
    ui.add_space(6.0);
    for (i, model) in top.iter().enumerate() {
        model_row(ui, &model.name, model.spend, Some(shade(i)), colors.text);
    }
    if rest.is_empty() {
        return;
    }
    let id = ui.id().with("usage-more-models");
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let text = if open {
        "Show less".to_owned()
    } else {
        format!("{} more", rest.len())
    };
    let row = line(
        ui,
        22.0,
        |ui| {
            dot(ui, shade(TOP_MODELS));
            label(ui, RichText::new(&text).size(12.0).color(colors.text));
            let (rect, _) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::hover());
            let c = rect.center();
            let y = if open { -1.5 } else { 1.5 };
            ui.painter().add(egui::Shape::line(
                vec![
                    c + egui::vec2(-3.0, -y),
                    c + egui::vec2(0.0, y),
                    c + egui::vec2(3.0, -y),
                ],
                Stroke::new(1.2, colors.muted),
            ));
        },
        Some(
            RichText::new(money(rest_spend))
                .size(12.0)
                .color(colors.muted),
        ),
    );
    let toggle = ui
        .interact(row.rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    toggle.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, &text)
    });
    if toggle.has_focus() {
        ui.painter().rect_stroke(
            row.rect.expand2(Vec2::new(4.0, 0.0)),
            4,
            Stroke::new(1.0, colors.accent),
            egui::StrokeKind::Inside,
        );
    }
    if toggle.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
        ui.ctx().request_repaint();
    }
    if open {
        for model in rest {
            model_row(ui, &model.name, model.spend, None, colors.muted);
        }
    }
}
fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(15.0, 7.0), Sense::hover());
    ui.painter()
        .rect_filled(Rect::from_min_size(rect.min, Vec2::splat(7.0)), 2, color);
}
fn model_row(ui: &mut egui::Ui, name: &str, spend: f64, color: Option<Color32>, text: Color32) {
    let muted = crate::theme::palette(ui.ctx()).muted;
    line(
        ui,
        22.0,
        |ui| {
            match color {
                Some(color) => dot(ui, color),
                None => ui.add_space(15.0),
            }
            label(ui, RichText::new(name).size(12.0).color(text));
        },
        Some(RichText::new(money(spend)).size(12.0).color(muted)),
    );
}
fn stack(ui: &mut egui::Ui, colors: &Palette, parts: &[f64], shade: impl Fn(usize) -> Color32) {
    let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
    let total: f64 = parts.iter().sum();
    if total <= 0.0 {
        ui.painter().rect_filled(bar, 3, colors.border);
        return;
    }
    let gap = 2.0;
    let usable = (bar.width() - gap * (parts.len() - 1) as f32).max(0.0);
    let mut x = bar.left();
    for (i, part) in parts.iter().enumerate() {
        let width = usable * (part / total) as f32;
        let segment = Rect::from_min_size(egui::pos2(x, bar.top()), Vec2::new(width, 8.0));
        let left = if i == 0 { 3 } else { 0 };
        let right = if i + 1 == parts.len() { 3 } else { 0 };
        let radius = CornerRadius {
            nw: left,
            sw: left,
            ne: right,
            se: right,
        };
        ui.painter().rect_filled(segment, radius, shade(i));
        x += width + gap;
    }
}

#[cfg(test)]
mod tests;
