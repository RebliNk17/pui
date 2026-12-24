use super::super::{DaySpend, ModelSpend, Usage};
use super::*;

/// 2026-12-23 19:00 UTC.
const NOW: f64 = 1_798_052_400_000.0;

fn day(date: &str) -> NaiveDate {
    parse_day(date).unwrap()
}
fn overspending() -> AccountUsage {
    let days = [
        ("2026-12-23", 292.66, 688),
        ("2026-12-22", 871.46, 1391),
        ("2026-12-21", 361.89, 2113),
        ("2026-12-20", 543.62, 1444),
        ("2026-12-17", 68.53, 871),
        ("2026-12-16", 69.28, 483),
        ("2026-12-14", 49.66, 419),
        ("2026-12-13", 163.65, 980),
    ];
    let models = [
        ("claude-opus-5-6", 1063.0),
        ("gpt-6.2-astra", 459.54),
        ("claude-opus-5-5", 293.0),
        ("gemini-4-neon", 226.98),
        ("gemini-4-argon", 153.44),
        ("gemini-4-carbon", 116.13),
        ("gpt-6.2-sol", 68.06),
        ("gemini-4-hydrogen", 23.17),
    ];
    AccountUsage {
        provider: "LiteLLM".into(),
        spend: 2420.53,
        max: Some(3000.0),
        reset: Some("2027-01-01T00:00:00Z".into()),
        duration: "30d".into(),
        month: "2026-12-01".into(),
        month_spend: 2420.75,
        requests: 8389,
        total: 5140.0,
        models: models
            .map(|(name, spend)| ModelSpend {
                name: name.into(),
                spend,
            })
            .into(),
        days: days
            .map(|(date, spend, requests)| DaySpend {
                date: date.into(),
                spend,
                requests,
            })
            .into(),
    }
}
fn on_track() -> AccountUsage {
    let mut data = overspending();
    data.spend *= 0.4;
    for d in &mut data.days {
        d.spend *= 0.4;
    }
    data
}

#[test]
fn forecast_runs_out_before_the_reset_at_the_recent_pace() {
    let budget = Budget::new(&overspending(), NOW);
    assert_eq!(
        budget.outlook,
        Outlook::RunsOut {
            date: day("2026-12-25"),
            reset: day("2027-01-01")
        }
    );
    assert_eq!(money(budget.left.unwrap()), "$579");
    assert_eq!(money(budget.suggested.unwrap()), "$72");
}
#[test]
fn slower_spending_is_on_track_and_still_gets_a_suggestion() {
    let budget = Budget::new(&on_track(), NOW);
    assert_eq!(
        budget.outlook,
        Outlook::OnTrack {
            reset: day("2027-01-01")
        }
    );
    assert_eq!(money(budget.suggested.unwrap()), "$254");
    // No spending in the last week is a pace of zero, not a division by zero.
    let mut idle = on_track();
    idle.days.retain(|d| d.date.as_str() < "2026-12-17");
    assert!(matches!(
        Budget::new(&idle, NOW).outlook,
        Outlook::OnTrack { .. }
    ));
}
#[test]
fn forecast_falls_back_without_limit_reset_history_or_budget() {
    let with = |change: fn(&mut AccountUsage)| {
        let mut data = overspending();
        change(&mut data);
        Budget::new(&data, NOW)
    };
    let unlimited = with(|d| d.max = None);
    assert_eq!(
        (unlimited.outlook, unlimited.suggested),
        (Outlook::Unlimited, None)
    );
    let no_reset = with(|d| d.reset = None);
    assert_eq!(
        (no_reset.outlook, no_reset.suggested),
        (Outlook::Unknown, None)
    );
    let elapsed = with(|d| d.reset = Some("2026-12-23T18:00:00Z".into()));
    assert_eq!(
        (elapsed.outlook, elapsed.suggested),
        (Outlook::Unknown, None)
    );
    let used_up = with(|d| d.spend = 3100.0);
    assert_eq!(
        (used_up.outlook, used_up.suggested),
        (Outlook::UsedUp, None)
    );
    let no_history = with(|d| d.days.clear());
    assert_eq!(no_history.outlook, Outlook::Unknown);
    assert!(no_history.suggested.is_some());
    // A cached report from last month says nothing about this month's pace.
    let old = with(|d| d.month = "2026-11-01".into());
    assert_eq!(old.outlook, Outlook::Unknown);
}
#[test]
fn early_in_the_month_there_is_too_little_history_to_forecast() {
    let mut data = overspending();
    data.month = "2027-01-01".into();
    data.reset = Some("2027-02-01".into());
    data.days = vec![DaySpend {
        date: "2027-01-01".into(),
        spend: 500.0,
        requests: 1,
    }];
    let jan = |d: i64| NOW + (9 + d - 1) as f64 * 86_400_000.0;
    assert_eq!(Budget::new(&data, jan(2)).outlook, Outlook::Unknown);
    // From day 3, averaged over the days so far: $167/day.
    assert!(matches!(
        Budget::new(&data, jan(3)).outlook,
        Outlook::RunsOut { .. }
    ));
}
#[test]
fn reset_dates_parse_with_and_without_time_or_zone() {
    for value in [
        "2027-01-01",
        "2027-01-01T00:00:00Z",
        "2027-01-01T00:00:00.000000+00:00",
        "2027-01-01T00:00:00",
        "2027-01-01T02:00:00+02:00",
    ] {
        assert_eq!(
            parse_reset(value).map(|t| t.to_rfc3339()).as_deref(),
            Some("2027-01-01T00:00:00+00:00"),
            "{value}"
        );
    }
    assert_eq!(parse_reset("soon"), None);
    assert_eq!(parse_reset("é027-01-01"), None);
}
#[test]
fn timeline_fills_quiet_days_and_reaches_today() {
    let mut data = overspending();
    let days = timeline(&data, NOW);
    assert_eq!(days.len(), 11);
    assert_eq!(days[0], (day("2026-12-13"), 163.65, 980));
    assert_eq!(days[2], (day("2026-12-15"), 0.0, 0));
    let tomorrow = timeline(&data, NOW + 86_400_000.0);
    assert_eq!(tomorrow.last().unwrap().0, day("2026-12-24"));
    // Last month's cached report is not padded into this month.
    let january = timeline(&data, NOW + 20.0 * 86_400_000.0);
    assert_eq!(january.last().unwrap().0, day("2026-12-23"));
    data.days.clear();
    assert!(timeline(&data, NOW).is_empty());
}
#[test]
fn amounts_are_whole_dollars_with_separators() {
    assert_eq!(money(2420.53), "$2,421");
    assert_eq!(money(1_234_567.0), "$1,234,567");
    assert_eq!(money(579.47), "$579");
    assert_eq!(money(0.42), "$0.42");
    assert_eq!(money(0.0), "$0");
    assert_eq!(money(9.999), "$10");
    assert_eq!(requests(1), "1 request");
    assert_eq!(requests(8389), "8,389 requests");
}

type Labels = Vec<(String, Rect)>;
fn walk(shape: &egui::Shape, labels: &mut Labels) {
    match shape {
        egui::Shape::Text(text) => labels.push((
            text.galley.text().to_owned(),
            text.galley.rect.translate(text.pos.to_vec2()),
        )),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, labels)),
        _ => {}
    }
}
struct Panel {
    ctx: egui::Context,
    usage: Usage,
    width: f32,
    time: f64,
    height: f32,
    retried: bool,
}
impl Panel {
    fn new(usage: Usage, theme: crate::theme::Theme, width: f32) -> Self {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        theme.apply(&ctx);
        Self {
            ctx,
            usage,
            width,
            time: 0.0,
            height: 0.0,
            retried: false,
        }
    }
    fn gateway(data: AccountUsage) -> Self {
        let usage = Usage {
            data: Some(data),
            ..Default::default()
        };
        Self::new(usage, crate::theme::Theme::Dark, 272.0)
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> Labels {
        // Short enough for a press and release to count as a click.
        self.time += 0.3;
        let input = egui::RawInput {
            time: Some(self.time),
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(self.width, 1400.0),
            )),
            events,
            ..Default::default()
        };
        let output = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    let panel = ui.scope(|ui| self.usage.panel_at(ui, NOW));
                    self.retried |= panel.inner;
                    self.height = panel.response.rect.height();
                });
        });
        let mut labels = Vec::new();
        output
            .shapes
            .iter()
            .for_each(|s| walk(&s.shape, &mut labels));
        labels
    }
    fn settle(&mut self) -> Labels {
        self.frame(vec![]);
        self.frame(vec![])
    }
    fn click(&mut self, pos: egui::Pos2) -> Labels {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle()
    }
    fn hover(&mut self, pos: egui::Pos2) -> Labels {
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        for _ in 0..4 {
            self.settle();
        }
        self.settle()
    }
}
fn find(labels: &Labels, text: &str) -> Rect {
    labels
        .iter()
        .find(|(s, _)| s == text)
        .unwrap_or_else(|| panic!("missing {text:?} in {labels:?}"))
        .1
}
fn has(labels: &Labels, text: &str) -> bool {
    labels.iter().any(|(s, _)| s == text)
}

#[test]
fn both_states_show_the_approved_content_in_order() {
    for (data, expected) in [
        (
            overspending(),
            vec![
                "Usage",
                "Runs out ~Dec 25",
                "7 days before the Jan 1 reset",
                "$579 left",
                "$2,421 of $3,000",
                "Daily spend",
                "Dec 13",
                "Models",
                "claude-opus-5-6",
                "gpt-6.2-astra",
                "claude-opus-5-5",
                "gemini-4-neon",
                "4 more",
            ],
        ),
        (
            on_track(),
            vec![
                "Usage",
                "$2,032 left",
                "On track to last until Jan 1",
                "Budget",
                "$968 of $3,000",
                "Daily spend",
                "Dec 13",
                "Models",
                "claude-opus-5-6",
                "4 more",
            ],
        ),
    ] {
        let over = expected[1].starts_with("Runs");
        let labels = Panel::gateway(data).settle();
        let tops: Vec<f32> = expected.iter().map(|s| find(&labels, s).top()).collect();
        assert!(tops.is_sorted(), "{expected:?} {tops:?}");
        for text in ["Resets Jan 1", "Dec 23", "8,389 requests", "$361"] {
            find(&labels, text);
        }
        let (used, suggested) = if over {
            ("81% used", "- - Suggested $72/day")
        } else {
            ("32% used", "- - Suggested $254/day")
        };
        // Same row, in the same place, in both states.
        let row = if over { "$579 left" } else { "Budget" };
        assert!((find(&labels, used).center().y - find(&labels, row).center().y).abs() < 2.0);
        find(&labels, suggested);
        assert!(!has(&labels, "gemini-4-argon"));
    }
}
#[test]
fn fallback_states_are_labelled_plainly() {
    let mut data = overspending();
    data.max = None;
    let labels = Panel::gateway(data).settle();
    find(&labels, "$2,421 spent");
    find(&labels, "No budget limit");
    find(&labels, "Resets Jan 1");
    assert!(!labels.iter().any(|(s, _)| s.contains("Suggested")));

    let mut data = overspending();
    data.spend = 3100.0;
    let labels = Panel::gateway(data).settle();
    find(&labels, "Budget used up");
    find(&labels, "103% used");
    find(&labels, "Daily spend");
    assert!(!labels.iter().any(|(s, _)| s.contains("Suggested")));

    let mut data = overspending();
    data.days.clear();
    data.models.clear();
    let labels = Panel::gateway(data).settle();
    find(&labels, "$579 left");
    find(&labels, "No daily activity reported yet.");
    find(&labels, "Suggested $72/day");
}
#[test]
fn more_models_expand_and_collapse() {
    let mut panel = Panel::gateway(overspending());
    let labels = panel.settle();
    let labels = panel.click(find(&labels, "4 more").center());
    for model in [
        "gemini-4-argon",
        "gemini-4-carbon",
        "gpt-6.2-sol",
        "gemini-4-hydrogen",
    ] {
        find(&labels, model);
    }
    let labels = panel.click(find(&labels, "Show less").center());
    find(&labels, "4 more");
    assert!(!has(&labels, "gemini-4-argon"));
}
#[test]
fn a_single_extra_model_is_listed_instead_of_grouped() {
    let mut data = overspending();
    data.models.truncate(5);
    let labels = Panel::gateway(data).settle();
    find(&labels, "gemini-4-argon");
    assert!(!labels.iter().any(|(s, _)| s.ends_with(" more")));
}
#[test]
fn tooltips_keep_daily_requests_and_the_all_time_total() {
    let mut panel = Panel::gateway(overspending());
    let labels = panel.settle();
    let last_day = find(&labels, "Dec 23");
    let labels = panel.hover(last_day.center() - egui::vec2(0.0, 30.0));
    find(&labels, "Dec 23: $293, 688 requests");
    let amount = find(&labels, "$2,421 of $3,000");
    let labels = panel.hover(egui::pos2(amount.left() + 20.0, amount.top() - 11.0));
    find(&labels, "$5,140 all-time");
}
#[test]
fn panel_fits_the_smallest_window_without_scrolling() {
    // 620pt minimum window, 32pt popover allowance and 28pt of popover margins.
    let mut panel = Panel::gateway(overspending());
    let labels = panel.settle();
    assert!(panel.height <= 560.0, "collapsed {}", panel.height);
    // Also at 120% zoom while collapsed.
    assert!(panel.height <= 620.0 / 1.2 - 60.0, "120% {}", panel.height);
    panel.click(find(&labels, "4 more").center());
    assert!(panel.height <= 560.0, "expanded {}", panel.height);
}
/// The real popover, opened from the footer of a window `height` points tall.
fn popover(height: f32, expand: bool) -> Labels {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut usage = Usage {
        data: Some(overspending()),
        ..Default::default()
    };
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>| {
        time += 0.3;
        let input = egui::RawInput {
            time: Some(time),
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(860.0, height),
            )),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::TopBottomPanel::bottom("footer")
                .exact_height(45.0)
                .show(ctx, |ui| usage.footer(ui, true));
        });
        let mut labels = Vec::new();
        for clipped in &output.shapes {
            let mut found = Vec::new();
            walk(&clipped.shape, &mut found);
            found.retain(|(_, rect)| clipped.clip_rect.expand(1.0).contains_rect(*rect));
            labels.extend(found);
        }
        labels
    };
    let mut click = |pos: egui::Pos2| {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos)]);
        frame(vec![button(true)]);
        frame(vec![button(false)]);
        frame(vec![egui::Event::PointerGone]);
        frame(vec![]);
        frame(vec![])
    };
    let labels = click(egui::pos2(80.0, height - 22.0));
    if !expand {
        return labels;
    }
    let more = find(&labels, "4 more").center();
    click(more)
}
#[test]
fn popover_shows_every_row_unclipped_in_the_smallest_window() {
    for height in [620.0, 960.0] {
        let labels = popover(height, false);
        find(&labels, "Usage");
        find(&labels, "4 more");
        let labels = popover(height, true);
        find(&labels, "Usage");
        find(&labels, "gemini-4-hydrogen");
    }
}
#[test]
fn long_names_and_narrow_panels_stay_inside_in_both_themes() {
    for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
        for width in [160.0, 272.0] {
            let mut data = overspending();
            data.models[0].name = "a-very-long-model-name-".repeat(6);
            data.max = Some(30_000_000.0);
            data.spend = 24_000_000.0;
            let usage = Usage {
                data: Some(data),
                ..Default::default()
            };
            for (text, rect) in Panel::new(usage, theme, width).settle() {
                assert!(
                    rect.left() >= -1.0 && rect.right() <= width + 1.0,
                    "{text:?} outside {width}: {rect:?}"
                );
            }
        }
    }
}
#[test]
fn retry_appears_only_with_an_error() {
    let mut panel = Panel::gateway(overspending());
    assert!(!has(&panel.settle(), "Retry"));
    panel.usage.error = Some("Usage request timed out.".into());
    let labels = panel.settle();
    // Existing numbers stay visible next to the error.
    find(&labels, "Runs out ~Dec 25");
    // Wrapped text reports its whole line, so aim at the end of the link.
    panel.click(find(&labels, "Retry").right_center() - egui::vec2(4.0, 0.0));
    assert!(panel.retried);
    // Nothing to retry while a refresh is running.
    let (_tx, rx) = std::sync::mpsc::channel();
    panel.usage.rx = Some(rx);
    let labels = panel.settle();
    assert!(!has(&labels, "Retry"));
    find(&labels, "Runs out ~Dec 25");

    for usage in [
        Usage {
            litellm_error: Some("Usage unavailable.".into()),
            ..Default::default()
        },
        Usage {
            providers: vec![super::super::ProviderUsage {
                name: "Claude".into(),
                error: Some("HTTP 500".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
    ] {
        let labels = Panel::new(usage, crate::theme::Theme::Dark, 272.0).settle();
        find(&labels, "Retry");
    }
}
#[test]
fn opening_accepts_newer_data_than_automatic_refreshes() {
    use super::super::{REFRESH_AGE, REFRESH_AGE_ON_OPEN};
    use std::time::{Duration, Instant};
    let mut usage = Usage::default();
    assert!(usage.stale(REFRESH_AGE), "never fetched");
    let Some(two_minutes_ago) = Instant::now().checked_sub(Duration::from_secs(120)) else {
        return;
    };
    usage.last = Some(two_minutes_ago);
    assert!(usage.stale(REFRESH_AGE_ON_OPEN));
    assert!(!usage.stale(REFRESH_AGE));
    usage.last = Some(Instant::now());
    assert!(!usage.stale(REFRESH_AGE_ON_OPEN));
}
