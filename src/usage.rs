//! Account budget and per-provider subscription limits, distinct from session cost and context
//! usage. No credential handling in Rust: the Node helper returns aggregates only.
mod budget;
use eframe::egui::{self, Align, FontId, Layout, RichText, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ModelSpend {
    pub name: String,
    pub spend: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct DaySpend {
    pub date: String,
    pub spend: f64,
    pub requests: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct AccountUsage {
    pub provider: String,
    pub spend: f64,
    pub max: Option<f64>,
    pub reset: Option<String>,
    pub duration: String,
    pub month: String,
    pub month_spend: f64,
    pub requests: u64,
    pub total: f64,
    pub models: Vec<ModelSpend>,
    #[serde(default)]
    pub days: Vec<DaySpend>,
}
/// One rate-limit window such as a 5-hour session, weekly cap or per-model quota.
#[derive(Clone, Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct UsageWindow {
    pub label: String,
    /// Percent of the window consumed, 0–100.
    pub used: f64,
    /// Reset time, Unix milliseconds.
    #[serde(default)]
    pub resets: Option<f64>,
    #[serde(default)]
    pub detail: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, Default, Debug)]
pub struct ProviderUsage {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    #[serde(default)]
    pub models: Vec<UsageWindow>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
}
#[derive(Deserialize, Default)]
struct Report {
    #[serde(default)]
    providers: Vec<ProviderUsage>,
    #[serde(default)]
    unsupported: Vec<String>,
    #[serde(default)]
    litellm: Option<AccountUsage>,
    #[serde(default)]
    litellm_error: Option<String>,
}
impl ProviderUsage {
    /// Most constrained headline window (models excluded unless there are no general windows).
    fn peak(&self) -> Option<&UsageWindow> {
        let list = if self.windows.is_empty() {
            &self.models
        } else {
            &self.windows
        };
        list.iter().max_by(|a, b| a.used.total_cmp(&b.used))
    }
}
impl AccountUsage {
    fn ratio(&self) -> Option<f32> {
        self.max
            .filter(|n| *n > 0.0)
            .map(|max| (self.spend / max).max(0.0) as f32)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CachedUsage {
    pub data: Option<AccountUsage>,
    pub providers: Vec<ProviderUsage>,
    pub unsupported: Vec<String>,
    pub litellm_error: Option<String>,
}
/// Active rate-limit / budget warning shown above the composer when a window is nearly full.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageWarning {
    /// Stable dismissal key for this window + reset epoch + severity tier.
    pub key: String,
    pub provider_name: String,
    pub title: String,
    pub detail: String,
    pub percent: f64,
    pub critical: bool,
}

#[derive(Default)]
pub struct Usage {
    /// LiteLLM gateway budget, when that provider is configured.
    pub data: Option<AccountUsage>,
    pub providers: Vec<ProviderUsage>,
    pub unsupported: Vec<String>,
    litellm_error: Option<String>,
    rx: Option<Receiver<Result<Report, String>>>,
    pub error: Option<String>,
    last: Option<Instant>,
}
impl Usage {
    pub fn from_cached(cached: CachedUsage) -> Self {
        Self {
            data: cached.data,
            providers: cached.providers,
            unsupported: cached.unsupported,
            litellm_error: cached.litellm_error,
            ..Default::default()
        }
    }
    pub fn cached(&self) -> Option<CachedUsage> {
        if self.data.is_none() && self.providers.is_empty() && self.unsupported.is_empty() {
            return None;
        }
        Some(CachedUsage {
            data: self.data.clone(),
            providers: self.providers.clone(),
            unsupported: self.unsupported.clone(),
            litellm_error: self.litellm_error.clone(),
        })
    }
    pub fn demo() -> Self {
        Self {
            data: Some(AccountUsage {
                provider: "LiteLLM · preview".into(),
                spend: 119.0,
                max: Some(2500.0),
                reset: Some("2026-12-01".into()),
                duration: "30d".into(),
                month: "2026-11-01".into(),
                month_spend: 119.0,
                requests: 1195,
                total: 15433.0,
                models: vec![
                    ModelSpend {
                        name: "claude-opus-5-5".into(),
                        spend: 84.33,
                    },
                    ModelSpend {
                        name: "gpt-6.1-sol".into(),
                        spend: 35.06,
                    },
                ],
                days: vec![
                    DaySpend {
                        date: "2026-11-03".into(),
                        spend: 39.0,
                        requests: 395,
                    },
                    DaySpend {
                        date: "2026-11-02".into(),
                        spend: 50.0,
                        requests: 500,
                    },
                    DaySpend {
                        date: "2026-11-01".into(),
                        spend: 30.0,
                        requests: 300,
                    },
                ],
            }),
            providers: vec![
                ProviderUsage {
                    id: "anthropic".into(),
                    name: "Claude".into(),
                    plan: Some("Max".into()),
                    windows: vec![
                        demo_window(
                            "5-hour session",
                            68.0,
                            DEMO_NOW + 2.0 * HOUR + 14.0 * MINUTE,
                        ),
                        demo_window(
                            "Weekly · all models",
                            8.0,
                            DEMO_NOW + 4.0 * DAY + 6.0 * HOUR,
                        ),
                    ],
                    models: vec![demo_window(
                        "Weekly · Opus",
                        21.0,
                        DEMO_NOW + 4.0 * DAY + 6.0 * HOUR,
                    )],
                    ..Default::default()
                },
                ProviderUsage {
                    id: "openai-codex".into(),
                    name: "ChatGPT · Codex".into(),
                    plan: Some("pro".into()),
                    windows: vec![
                        demo_window("5-hour session", 34.0, DEMO_NOW + 3.0 * HOUR),
                        demo_window("Weekly", 52.0, DEMO_NOW + 2.0 * DAY),
                    ],
                    ..Default::default()
                },
                ProviderUsage {
                    id: "antigravity".into(),
                    name: "Google Antigravity".into(),
                    models: vec![
                        demo_window("Gemini 3 Pro", 40.0, DEMO_NOW + 5.0 * HOUR),
                        demo_window("Claude Sonnet 4.5", 12.0, DEMO_NOW + 5.0 * HOUR),
                    ],
                    ..Default::default()
                },
            ],
            unsupported: vec!["Google (API key)".into()],
            ..Default::default()
        }
    }
    /// A reset time has passed since the last fetch, so cached percentages are stale.
    fn reset_elapsed(&self) -> bool {
        let now = now_ms();
        self.providers
            .iter()
            .flat_map(|p| p.windows.iter().chain(&p.models))
            .any(|w| w.resets.is_some_and(|r| r <= now))
    }
    /// Highest headline usage across subscriptions and the gateway budget.
    fn headline(&self) -> Option<(String, f32)> {
        let mut best = self
            .providers
            .iter()
            .filter_map(|p| p.peak().map(|w| (p.name.clone(), (w.used / 100.0) as f32)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some(ratio) = self.data.as_ref().and_then(AccountUsage::ratio)
            && best.as_ref().is_none_or(|b| ratio > b.1)
        {
            best = Some(("LiteLLM".into(), ratio));
        }
        best
    }
    fn summary(&self) -> String {
        let now = now_ms();
        let mut lines = Vec::new();
        for provider in &self.providers {
            for w in &provider.windows {
                lines.push(format!(
                    "{} · {}: {:.0}%{}",
                    provider.name,
                    w.label,
                    w.used,
                    w.resets
                        .map(|r| format!(" · resets {}", until(r, now)))
                        .unwrap_or_default()
                ));
            }
        }
        if let Some(ratio) = self.data.as_ref().and_then(AccountUsage::ratio) {
            lines.push(format!("LiteLLM budget: {:.0}%", ratio * 100.0));
        }
        if lines.is_empty() {
            "Account and subscription usage · separate from chat context and session cost".into()
        } else {
            lines.join("\n")
        }
    }
    /// Returns a warning banner when the active provider (or any provider if unmatched)
    /// has a rate-limit window or gateway budget at or above 80%.
    pub fn warning_banner(&self, active_provider: &str) -> Option<UsageWarning> {
        self.warning_banner_at(active_provider, now_ms())
    }

    fn warning_banner_at(&self, active_provider: &str, now: f64) -> Option<UsageWarning> {
        const WARN_PCT: f64 = 80.0;
        const CRIT_PCT: f64 = 95.0;

        let active = active_provider.trim().to_ascii_lowercase();
        let provider_matches = |p: &ProviderUsage| -> bool {
            if active.is_empty() {
                return false;
            }
            let id = p.id.to_ascii_lowercase();
            let name = p.name.to_ascii_lowercase();
            id == active
                || name == active
                || (active.contains("anthropic")
                    && (id.contains("claude") || id.contains("anthropic")))
                || (active.contains("claude")
                    && (id.contains("claude") || id.contains("anthropic")))
                || (active.contains("openai")
                    && (id.contains("openai") || id.contains("chatgpt") || id.contains("codex")))
                || (active.contains("antigravity") && id.contains("antigravity"))
                || (active.contains("gemini") && (id.contains("gemini") || id.contains("google")))
        };

        let matching: Vec<&ProviderUsage> = self
            .providers
            .iter()
            .filter(|p| provider_matches(p))
            .collect();
        let candidates: Vec<&ProviderUsage> = if matching.is_empty() {
            self.providers.iter().collect()
        } else {
            matching
        };

        let mut best: Option<UsageWarning> = None;
        for provider in candidates {
            let list = if provider.windows.is_empty() {
                &provider.models
            } else {
                &provider.windows
            };
            for w in list {
                if w.used < WARN_PCT {
                    continue;
                }
                if best.as_ref().is_some_and(|b| b.percent >= w.used) {
                    continue;
                }
                let critical = w.used >= CRIT_PCT;
                let reset_suffix = w
                    .resets
                    .map(|r| {
                        let rel = until(r, now);
                        match absolute(r) {
                            Some(abs) => format!("Resets {rel} ({abs})"),
                            None => format!("Resets {rel}"),
                        }
                    })
                    .unwrap_or_default();
                let title = if critical {
                    format!("{} limit nearly reached ({:.0}%)", w.label, w.used)
                } else {
                    format!("Approaching {} limit ({:.0}%)", w.label, w.used)
                };
                let tier = if critical { "crit" } else { "warn" };
                let reset_epoch = w.resets.map(|r| (r / 60_000.0) as i64).unwrap_or(0);
                best = Some(UsageWarning {
                    key: format!("{}:{}:{reset_epoch}:{tier}", provider.id, w.label),
                    provider_name: provider.name.clone(),
                    title,
                    detail: reset_suffix,
                    percent: w.used,
                    critical,
                });
            }
        }

        if let Some(acct) = &self.data
            && let Some(ratio) = acct.ratio()
        {
            let pct = (ratio as f64) * 100.0;
            if pct >= WARN_PCT && best.as_ref().is_none_or(|b| pct > b.percent) {
                let critical = pct >= CRIT_PCT;
                let tier = if critical { "crit" } else { "warn" };
                let reset_key = acct.reset.as_deref().unwrap_or("");
                let detail = acct
                    .reset
                    .as_deref()
                    .map(|s| format!("Resets {}", s.get(..10).unwrap_or(s)))
                    .unwrap_or_default();
                best = Some(UsageWarning {
                    key: format!("litellm:{reset_key}:{tier}"),
                    provider_name: "LiteLLM".into(),
                    title: format!("Approaching budget limit ({pct:.0}%)"),
                    detail,
                    percent: pct,
                    critical,
                });
            }
        }

        best
    }

    pub fn refresh(&mut self, ctx: &egui::Context, force: bool) {
        let max_age = if force { Duration::ZERO } else { REFRESH_AGE };
        self.refresh_older_than(ctx, max_age);
    }
    /// Whether the last attempt, successful or not, is at least `max_age` old.
    fn stale(&self, max_age: Duration) -> bool {
        self.last.is_none_or(|t| t.elapsed() >= max_age) || self.reset_elapsed()
    }
    fn refresh_older_than(&mut self, ctx: &egui::Context, max_age: Duration) {
        if self.rx.is_some() || !self.stale(max_age) {
            return;
        }
        self.last = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = fetch();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub fn poll(&mut self) {
        if let Some(result) = self.rx.as_ref().and_then(|r| r.try_recv().ok()) {
            match result {
                Ok(report) => {
                    self.data = report.litellm;
                    self.providers = report.providers;
                    self.unsupported = report.unsupported;
                    self.litellm_error = report.litellm_error;
                    self.error = None;
                }
                Err(error) => self.error = Some(error),
            }
            self.rx = None;
        }
    }
    pub fn footer(&mut self, ui: &mut egui::Ui, demo: bool) {
        let colors = crate::theme::palette(ui.ctx());
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(self.summary());
        let p = ui.painter();
        let logo = egui::Rect::from_center_size(
            rect.left_center() + egui::vec2(12.0, 0.0),
            Vec2::splat(23.0),
        );
        p.rect_filled(logo, 6, colors.hover);
        p.text(
            logo.center(),
            egui::Align2::CENTER_CENTER,
            "π",
            FontId::proportional(17.0),
            colors.accent,
        );
        let headline = self.headline();
        let title = match &headline {
            Some((name, _)) if !self.providers.is_empty() => name.clone(),
            _ => "Local account".into(),
        };
        let ring_center =
            rect.right_center() - egui::vec2(FOOTER_RING_RADIUS + FOOTER_RING_STROKE, 0.0);
        let title_right =
            (ring_center.x - FOOTER_RING_RADIUS - FOOTER_RING_STROKE - 8.0).max(rect.left() + 32.0);
        let title = p.layout_no_wrap(title, FontId::proportional(11.0), colors.text);
        let clip = egui::Rect::from_min_max(
            rect.left_top() + egui::vec2(32.0, 0.0),
            egui::pos2(title_right, rect.bottom()),
        );
        p.with_clip_rect(clip).galley(
            egui::pos2(clip.left(), rect.center().y - title.size().y / 2.0),
            title,
            colors.text,
        );
        let ratio = headline.map(|(_, ratio)| ratio);
        ring(
            ui,
            ring_center,
            FOOTER_RING_RADIUS,
            FOOTER_RING_STROKE,
            ratio,
        );
        let opening = response.clicked()
            && !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
        if opening && !demo {
            self.refresh_older_than(ui.ctx(), REFRESH_AGE_ON_OPEN);
        }
        self.popover(&response, demo);
    }
    pub(super) fn popover(&mut self, response: &egui::Response, demo: bool) {
        egui::Popup::from_toggle_button_response(response)
            .align(egui::RectAlign::TOP_START)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .width(300.0_f32.min((response.ctx.screen_rect().width() - 32.0).max(160.0)))
            .frame(
                egui::Frame::popup(&response.ctx.style())
                    .inner_margin(egui::Margin::symmetric(0, 6)),
            )
            .show(|ui| {
                let max_height = (ui.ctx().screen_rect().height() - 32.0).max(80.0);
                // Popups default to at most 400pt, which would scroll with room to spare.
                ui.set_max_height(max_height);
                egui::ScrollArea::vertical()
                    .id_salt("usage_panel")
                    .max_height(max_height)
                    .show(ui, |ui| {
                        // Equal side margins; the floating scrollbar, when needed, fits in the
                        // right one.
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(PANEL_MARGIN, 8))
                            .show(ui, |ui| self.panel(ui, demo));
                    });
            });
    }
    fn panel(&mut self, ui: &mut egui::Ui, demo: bool) {
        let now = if demo { DEMO_NOW } else { now_ms() };
        if self.panel_at(ui, now) && !demo {
            self.refresh(ui.ctx(), true);
        }
    }
    /// Returns whether Retry was clicked.
    fn panel_at(&self, ui: &mut egui::Ui, now: f64) -> bool {
        let colors = crate::theme::palette(ui.ctx());
        let busy = self.rx.is_some();
        let mut retry = false;
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 16.0;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Usage")
                        .font(FontId::new(
                            13.0,
                            egui::FontFamily::Name("body-bold".into()),
                        ))
                        .color(colors.text),
                );
                if busy {
                    ui.add(egui::Spinner::new().size(12.0).color(colors.muted))
                        .on_hover_text("Refreshing account usage…");
                }
            });
        });
        // Reset countdowns are relative to now; keep them current while the panel is open.
        ui.ctx().request_repaint_after(Duration::from_secs(30));
        for (index, provider) in self.providers.iter().enumerate() {
            if index > 0 {
                ui.separator();
            }
            retry |= ui
                .push_id(&provider.id, |ui| provider_section(ui, provider, now, busy))
                .inner;
        }
        if let Some(error) = &self.litellm_error {
            if !self.providers.is_empty() {
                ui.separator();
            }
            ui.label(RichText::new("LiteLLM").size(12.0).strong());
            retry |= error_row(ui, error, busy);
        }
        if let Some(data) = &self.data {
            if !self.providers.is_empty() {
                ui.separator();
                ui.label(RichText::new("LiteLLM").size(12.0).strong());
            }
            budget::show(ui, data, now);
        } else if self.providers.is_empty() && self.litellm_error.is_none() {
            ui.label(crate::theme::small(
                ui,
                if self.rx.is_some() {
                    "Loading account usage…"
                } else if self.last.is_some() && self.error.is_none() {
                    "No subscription usage found. Connect Claude, ChatGPT, Copilot or Antigravity in Settings → Providers."
                } else {
                    "No account usage reported yet."
                },
            ));
        }
        if !self.unsupported.is_empty() {
            ui.label(
                RichText::new(format!(
                    "Usage not reported by: {}",
                    self.unsupported.join(", ")
                ))
                .size(10.0)
                .color(colors.dim),
            );
        }
        if let Some(error) = &self.error {
            retry |= error_row(ui, error, busy);
        }
        retry
    }
}
/// Minimum age before automatic refreshes (chat connected, agent finished) query again.
const REFRESH_AGE: Duration = Duration::from_secs(300);
/// Opening the popover asks for fresher numbers; there is no manual refresh button.
const REFRESH_AGE_ON_OPEN: Duration = Duration::from_secs(60);
/// Side margin of the popover. Must hold the scrollbar (width + inner margin).
const PANEL_MARGIN: i8 = 14;
/// An error with a Retry link, hidden while a refresh is already running.
fn error_row(ui: &mut egui::Ui, error: &str, busy: bool) -> bool {
    let colors = crate::theme::palette(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.spacing_mut().interact_size.y = 14.0;
        ui.label(RichText::new(error).size(10.0).color(colors.muted));
        !busy
            && ui
                .link(RichText::new("Retry").size(10.0).color(colors.accent))
                .clicked()
    })
    .inner
}
const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0 * MINUTE;
const DAY: f64 = 24.0 * HOUR;
/// Fixed clock for demo/screenshot fixtures so countdowns are deterministic.
const DEMO_NOW: f64 = 1_795_000_000_000.0;
fn demo_window(label: &str, used: f64, resets: f64) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used,
        resets: Some(resets),
        detail: None,
    }
}
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}
/// Relative reset countdown: "in 2h 14m", "in 4d 6h", or "now" once elapsed.
fn until(resets: f64, now: f64) -> String {
    let left = resets - now;
    if left <= 0.0 {
        return "now".into();
    }
    let minutes = (left / MINUTE).ceil() as u64;
    let (d, h, m) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if d > 0 {
        format!("in {d}d {h}h")
    } else if h > 0 {
        format!("in {h}h {m}m")
    } else {
        format!("in {m}m")
    }
}
fn absolute(resets: f64) -> Option<String> {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(resets as i64)
        .single()
        .map(|t| t.format("Resets %a %b %-d, %H:%M").to_string())
}
fn level(colors: &crate::theme::Palette, ratio: f32) -> egui::Color32 {
    if ratio >= 0.9 {
        colors.red
    } else if ratio >= 0.75 {
        colors.amber
    } else {
        colors.accent
    }
}
fn meter(ui: &mut egui::Ui, window: &UsageWindow, now: f64) {
    let colors = crate::theme::palette(ui.ctx());
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.spacing_mut().interact_size.y = 16.0;
        let row = ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let reset = window
                    .resets
                    .map(|r| format!(" · resets {}", until(r, now)))
                    .unwrap_or_default();
                ui.label(crate::theme::small(
                    ui,
                    format!("{:.0}%{reset}", window.used),
                ));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&window.label).size(12.0)).truncate());
                });
            });
        });
        if let Some(text) = window.resets.and_then(absolute) {
            row.response.on_hover_text(text);
        }
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
        ui.painter().rect_filled(rect, 2, colors.hover);
        let ratio = (window.used / 100.0).clamp(0.0, 1.0) as f32;
        let mut fill = rect;
        fill.set_width(rect.width() * ratio);
        ui.painter().rect_filled(fill, 2, level(colors, ratio));
        if let Some(detail) = &window.detail {
            ui.label(RichText::new(detail).size(10.0).color(colors.dim));
        }
    });
}
/// Returns whether Retry was clicked.
fn provider_section(ui: &mut egui::Ui, provider: &ProviderUsage, now: f64, busy: bool) -> bool {
    let colors = crate::theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(RichText::new(&provider.name).size(12.0).strong());
        if let Some(plan) = &provider.plan {
            ui.label(RichText::new(plan).size(10.0).color(colors.muted));
        }
    });
    for window in &provider.windows {
        meter(ui, window, now);
    }
    if !provider.models.is_empty() {
        ui.label(crate::theme::caption(ui, "BY MODEL"));
        for window in &provider.models {
            meter(ui, window, now);
        }
    }
    for note in &provider.notes {
        ui.label(RichText::new(note).size(10.0).color(colors.muted));
    }
    provider
        .error
        .as_ref()
        .is_some_and(|error| error_row(ui, error, busy))
}
const FOOTER_RING_RADIUS: f32 = 11.0;
const FOOTER_RING_STROKE: f32 = 2.0;

fn ring(ui: &egui::Ui, center: egui::Pos2, radius: f32, stroke: f32, ratio: Option<f32>) {
    let colors = crate::theme::palette(ui.ctx());
    let p = ui.painter();
    p.circle_stroke(center, radius, Stroke::new(stroke, colors.border));
    if let Some(ratio) = ratio {
        let fraction = ratio.clamp(0.0, 1.0);
        if fraction > 0.005 {
            let sweep = fraction * std::f32::consts::TAU;
            let segments = (fraction * 40.0).ceil().max(4.0) as usize;
            let start = -std::f32::consts::FRAC_PI_2;
            let points = (0..=segments)
                .map(|i| {
                    let a = start + sweep * i as f32 / segments as f32;
                    center + egui::vec2(a.cos(), a.sin()) * radius
                })
                .collect();
            p.add(egui::Shape::line(
                points,
                Stroke::new(stroke, level(colors, ratio)),
            ));
        }
    }
    let label = ratio
        .map(|n| format!("{:.0}%", n * 100.0))
        .unwrap_or_else(|| "—".into());
    let mut size = 9.0;
    let max_width = (radius - stroke) * 2.0 - 2.0;
    let galley = loop {
        let galley = p.layout_no_wrap(label.clone(), FontId::proportional(size), colors.muted);
        if galley.size().x <= max_width || size <= 6.5 {
            break galley;
        }
        size -= 0.5;
    };
    p.galley(center - galley.size() / 2.0, galley, colors.muted);
}
pub(crate) fn sdk() -> Option<PathBuf> {
    crate::runtime::sdk()
}
fn fetch() -> Result<Report, String> {
    let sdk = sdk()
        .filter(|p| p.is_file())
        .ok_or("Pi SDK not found. Set PUI_PI_SDK to its dist/index.js.")?;
    let mut command = Command::new(crate::runtime::node_binary());
    command
        .args([
            "--input-type=module",
            "--eval",
            include_str!("../scripts/usage.mjs"),
        ])
        .arg(sdk)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::runtime::configure(&mut command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .spawn()
        .map_err(|_| "Could not start Node for account usage.")?;
    let start = Instant::now();
    loop {
        if child
            .try_wait()
            .map_err(|_| "Usage query failed.")?
            .is_some()
        {
            break;
        }
        if start.elapsed() > Duration::from_secs(22) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Usage request timed out.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let output = child
        .wait_with_output()
        .map_err(|_| "Usage query failed.")?;
    let record: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "Usage returned an invalid response.")?;
    if let Some(error) = record["error"].as_str() {
        return Err(error.into());
    }
    parse_report(&record["usage"])
}
fn parse_report(value: &serde_json::Value) -> Result<Report, String> {
    serde_json::from_value(value.clone()).map_err(|_| "Usage data was not recognized.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_is_account_usage_not_session_context() {
        let data = Usage::demo().data.unwrap();
        assert_eq!(data.requests, 1195);
        assert_eq!(data.total, 15433.0);
        assert!((data.ratio().unwrap() - 0.0476).abs() < 0.0001);
        assert_eq!(data.models.len(), 2);
        assert_eq!(data.days.len(), 3);
        assert_eq!(
            data.days.iter().map(|day| day.spend).sum::<f64>(),
            data.month_spend
        );
        assert_eq!(
            data.days.iter().map(|day| day.requests).sum::<u64>(),
            data.requests
        );
    }
    #[test]
    fn older_usage_payloads_do_not_require_daily_activity() {
        let data: AccountUsage = serde_json::from_value(serde_json::json!({
            "provider": "LiteLLM", "spend": 119, "max": 2500, "reset": null,
            "duration": "30d", "month": "2026-11-01", "month_spend": 119,
            "requests": 1195, "total": 15433, "models": []
        }))
        .unwrap();
        assert!(data.days.is_empty());
    }
    #[test]
    fn helper_report_parses_subscriptions_and_optional_gateway() {
        let report = parse_report(&serde_json::json!({
            "providers": [{ "id": "anthropic", "name": "Claude",
                "windows": [{ "label": "5-hour session", "used": 68, "resets": 1795038599647.0 }],
                "models": [{ "label": "Weekly · Opus", "used": 10 }], "notes": [] },
                { "id": "openai-codex", "name": "ChatGPT · Codex", "error": "ChatGPT usage unavailable (HTTP 401)." }],
            "unsupported": ["Google (API key)"], "litellm": null, "litellm_error": null
        }))
        .unwrap();
        assert_eq!(report.providers.len(), 2);
        assert_eq!(report.providers[0].windows[0].resets, Some(1795038599647.0));
        assert_eq!(report.providers[0].models[0].resets, None);
        assert!(report.providers[1].windows.is_empty());
        assert!(report.litellm.is_none());
        assert_eq!(report.unsupported, ["Google (API key)"]);
    }
    #[test]
    fn reset_countdowns_are_compact_and_flag_elapsed_windows() {
        let now = DEMO_NOW;
        assert_eq!(until(now + 14.0 * MINUTE, now), "in 14m");
        assert_eq!(until(now + 2.0 * HOUR + 14.0 * MINUTE, now), "in 2h 14m");
        assert_eq!(until(now + 4.0 * DAY + 6.0 * HOUR, now), "in 4d 6h");
        assert_eq!(until(now - 1.0, now), "now");
        let usage = Usage {
            providers: vec![ProviderUsage {
                windows: vec![demo_window("5-hour session", 50.0, now_ms() - 1.0)],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(
            usage.reset_elapsed(),
            "an elapsed reset bypasses the refresh throttle"
        );
    }
    #[test]
    fn footer_headline_is_most_constrained_subscription_or_budget() {
        let usage = Usage::demo();
        let (name, ratio) = usage.headline().unwrap();
        assert_eq!(name, "Claude");
        assert!((ratio - 0.68).abs() < 0.001);
        let only_models = ProviderUsage {
            name: "Google Antigravity".into(),
            models: vec![demo_window("Gemini 3 Pro", 40.0, DEMO_NOW)],
            ..Default::default()
        };
        assert_eq!(only_models.peak().unwrap().used, 40.0);
        let gateway = Usage {
            data: Usage::demo().data,
            ..Default::default()
        };
        assert_eq!(gateway.headline().unwrap().0, "LiteLLM");
    }
    fn painted_labels(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => labels.push((
                text.galley.text().to_owned(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    painted_labels(shape, labels);
                }
            }
            _ => {}
        }
    }
    #[test]
    fn breakdowns_are_compact_in_both_themes_and_narrow_windows() {
        for dark in [false, true] {
            for width in [280.0, 320.0] {
                for zoom in [1.0, 1.5] {
                    let ctx = egui::Context::default();
                    crate::theme::install(&ctx);
                    ctx.set_visuals(if dark {
                        egui::Visuals::dark()
                    } else {
                        egui::Visuals::light()
                    });
                    ctx.set_zoom_factor(zoom);
                    let mut usage = Usage::demo();
                    let mut labels = Vec::new();
                    for _ in 0..3 {
                        let output = ctx.run(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    Vec2::new(width, 1400.0),
                                )),
                                ..Default::default()
                            },
                            |ctx| {
                                egui::CentralPanel::default().show(ctx, |ui| usage.panel(ui, true));
                            },
                        );
                        labels.clear();
                        for shape in output.shapes {
                            painted_labels(&shape.shape, &mut labels);
                        }
                    }
                    let rect = |label: &str| labels.iter().find(|(s, _)| s == label).unwrap().1;
                    assert!(rect("gpt-6.1-sol").top() - rect("claude-opus-5-5").top() < 24.0);
                    for label in [
                        "LiteLLM",
                        "Daily spend",
                        "Models",
                        "1,195 requests",
                        "Nov 1",
                    ] {
                        assert!(labels.iter().any(|(s, _)| s == label), "missing {label}");
                    }
                    assert!(labels.iter().any(|(s, _)| s == "68% · resets in 2h 14m"));
                    assert!(labels.iter().any(|(s, _)| s == "Weekly · Opus"));
                    assert!(labels.iter().any(|(s, _)| s == "Gemini 3 Pro"));
                    assert!(
                        labels
                            .iter()
                            .any(|(s, _)| s == "Usage not reported by: Google (API key)")
                    );
                    for (label, bounds) in &labels {
                        assert!(
                            bounds.right() <= ctx.screen_rect().right() + 1.0,
                            "label {label:?} outside {width}pt panel at {zoom}x: {bounds:?}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn footer_click_opens_budget_panel() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut usage = Usage::demo();
        let pos = egui::pos2(80.0, 30.0);
        for events in [
            vec![],
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| usage.footer(ui, true));
                },
            );
        }
        assert!(egui::Popup::is_any_open(&ctx));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| usage.footer(ui, true));
            },
        );
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(usage.rx.is_none(), "Demo must not fetch account usage");
    }

    #[test]
    fn warning_banner_triggers_above_eighty_percent_and_prefers_active_provider() {
        let now = 1_700_000_000_000.0;
        let mut usage = Usage {
            providers: vec![
                ProviderUsage {
                    id: "claude".into(),
                    name: "Claude".into(),
                    windows: vec![UsageWindow {
                        label: "5-hour session".into(),
                        used: 84.0,
                        resets: Some(now + 3_600_000.0),
                        detail: None,
                    }],
                    ..Default::default()
                },
                ProviderUsage {
                    id: "openai".into(),
                    name: "OpenAI".into(),
                    windows: vec![UsageWindow {
                        label: "Weekly".into(),
                        used: 96.0,
                        resets: Some(now + 7_200_000.0),
                        detail: None,
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let claude = usage
            .warning_banner_at("anthropic", now)
            .expect("claude warning");
        assert_eq!(claude.provider_name, "Claude");
        assert!(!claude.critical);
        assert!(claude.title.contains("84%"));
        assert!(claude.detail.contains("Resets in"));

        let openai = usage
            .warning_banner_at("openai", now)
            .expect("openai critical warning");
        assert_eq!(openai.provider_name, "OpenAI");
        assert!(openai.critical);
        assert!(openai.title.contains("96%"));

        usage.providers[0].windows[0].used = 79.0;
        assert!(usage.warning_banner_at("anthropic", now).is_none());
    }

    #[test]
    fn footer_shows_ring_with_percentage_inside_in_both_themes_and_states() {
        fn walk(
            shape: &egui::Shape,
            labels: &mut Vec<(String, egui::Rect)>,
            circles: &mut Vec<egui::epaint::CircleShape>,
            paths: &mut Vec<egui::epaint::PathShape>,
            rects: &mut Vec<egui::epaint::RectShape>,
        ) {
            match shape {
                egui::Shape::Text(text) => labels.push((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                egui::Shape::Circle(circle) => circles.push(*circle),
                egui::Shape::Path(path) => paths.push(path.clone()),
                egui::Shape::Rect(rect) => rects.push(rect.clone()),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        walk(shape, labels, circles, paths, rects);
                    }
                }
                _ => {}
            }
        }

        let cases: [(Option<f64>, &str, bool); 6] = [
            (None, "—", false),
            (Some(0.0), "0%", false),
            (Some(1.0), "1%", true),
            (Some(50.0), "50%", true),
            (Some(80.0), "80%", true),
            (Some(100.0), "100%", true),
        ];
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            for width in [196.0, 260.0] {
                for zoom in [1.0, 1.5] {
                    for (pct, expected_label, expects_arc) in cases {
                        let ctx = egui::Context::default();
                        crate::theme::install(&ctx);
                        theme.apply(&ctx);
                        ctx.set_zoom_factor(zoom);
                        let mut usage = match pct {
                            Some(used) => Usage {
                                providers: vec![ProviderUsage {
                                    id: "antigravity".into(),
                                    name: "Google Antigravity".into(),
                                    models: vec![demo_window("Gemini 3 Pro", used, DEMO_NOW)],
                                    ..Default::default()
                                }],
                                ..Default::default()
                            },
                            None => Usage::default(),
                        };
                        let mut labels = Vec::new();
                        let mut circles = Vec::new();
                        let mut paths = Vec::new();
                        let mut rects = Vec::new();
                        for _ in 0..2 {
                            let output = ctx.run(
                                egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        Vec2::new(width, 60.0),
                                    )),
                                    ..Default::default()
                                },
                                |ctx| {
                                    egui::CentralPanel::default()
                                        .show(ctx, |ui| usage.footer(ui, true));
                                },
                            );
                            labels.clear();
                            circles.clear();
                            paths.clear();
                            rects.clear();
                            for shape in &output.shapes {
                                walk(
                                    &shape.shape,
                                    &mut labels,
                                    &mut circles,
                                    &mut paths,
                                    &mut rects,
                                );
                            }
                        }
                        let ring_circle = circles
                            .iter()
                            .find(|c| (c.radius - FOOTER_RING_RADIUS).abs() < 0.01)
                            .expect("footer usage ring");
                        let ring_bounds = egui::Rect::from_center_size(
                            ring_circle.center,
                            Vec2::splat(FOOTER_RING_RADIUS * 2.0),
                        );
                        let pct_rect = labels
                            .iter()
                            .find(|(text, _)| text == expected_label)
                            .unwrap_or_else(|| {
                                panic!("missing label {expected_label:?} in {labels:?}")
                            })
                            .1;
                        assert!(
                            ring_bounds.contains_rect(pct_rect),
                            "label {expected_label:?} must sit inside the ring at theme={theme:?} width={width} zoom={zoom}: {pct_rect:?} not in {ring_bounds:?}"
                        );
                        let colors = crate::theme::palette(&ctx);
                        let expected_color = pct.map(|u| level(colors, (u / 100.0) as f32));
                        let matching_arcs = paths
                            .iter()
                            .filter(|p| {
                                expected_color.is_some_and(|c| {
                                    p.stroke.color == egui::epaint::ColorMode::Solid(c)
                                })
                            })
                            .count();
                        assert_eq!(
                            matching_arcs,
                            usize::from(expects_arc),
                            "unexpected arc count for pct={pct:?}"
                        );
                        assert!(
                            !rects.iter().any(|r| (r.rect.height() - 3.0).abs() < 0.1),
                            "horizontal progress bar should be replaced by the ring"
                        );
                    }
                }
            }
        }
    }
}
