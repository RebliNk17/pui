//! Native Software Factory Control Plane UI — 5 cohesive tabs covering all 6 Gartner pillars:
//! 1. Factory floor (KPIs, visual 8-Capability Network, Human Escalation Inbox, Live Runs + Inspector)
//! 2. Intent queue & Intent Studio
//! 3. Shared Engineering Context & 8 Reusable Capabilities
//! 4. Governance & Assurance Matrix
//! 5. Observability & Immutable Audit Trail
use super::*;
use crate::factory::{
    assurance::{AssuranceDimension, GateStatus, Severity},
    context::{self, ServiceEntry},
    governance::PermissionScope,
    intent::{AutonomyMode, Capability, IntentStatus, RiskTier},
    orchestrator::{FactoryRun, RunStatus, StageStatus},
    telemetry::{self, AuditActor},
};

mod board;
use board::{BoardColumn, FactoryConfirm, IntentAction, icon_action, request_confirm};

fn risk_color(tier: RiskTier, colors: &theme::Palette) -> Color32 {
    match tier {
        RiskTier::Low => colors.green,
        RiskTier::Medium => colors.blue,
        RiskTier::High => colors.amber,
        RiskTier::Critical => colors.red,
    }
}

fn cap_color(cap: Capability, colors: &theme::Palette) -> Color32 {
    match cap {
        Capability::Understand => colors.blue,
        Capability::Plan => colors.accent,
        Capability::Design => colors.accent,
        Capability::Build => colors.green,
        Capability::Evaluate => colors.amber,
        Capability::Secure => colors.red,
        Capability::Release => colors.green,
        Capability::Operate => colors.blue,
    }
}

fn run_status_color(status: RunStatus, colors: &theme::Palette) -> Color32 {
    match status {
        RunStatus::Running => colors.accent,
        RunStatus::NeedsHuman => colors.amber,
        RunStatus::Shipped => colors.green,
        RunStatus::Failed => colors.red,
        RunStatus::Queued | RunStatus::Cancelled => colors.muted,
    }
}

fn gate_color(status: GateStatus, colors: &theme::Palette) -> Color32 {
    match status {
        GateStatus::Pass => colors.green,
        GateStatus::Warn | GateStatus::Overridden => colors.amber,
        GateStatus::Fail => colors.red,
        GateStatus::Pending => colors.muted,
    }
}

fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    let _ = theme::badge(ui, label, color);
}

fn action_pill(
    ui: &mut egui::Ui,
    label: &str,
    hue: Color32,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let fill = if !enabled {
        colors.surface
    } else if primary {
        hue.gamma_multiply(0.20)
    } else {
        colors.surface
    };
    let stroke = if !enabled {
        colors.border
    } else if primary {
        hue.gamma_multiply(0.45)
    } else {
        colors.border
    };
    let fg = if !enabled { colors.dim } else { colors.text };
    let resp = ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(11.5).color(fg))
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, stroke))
            .corner_radius(7)
            .min_size(Vec2::new(0.0, 26.0)),
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Board column. The header is plain text; a column backed by a capability recipe gets
/// an explicit configure button instead of a clickable title. Returns `true` on configure.
fn kanban_column_frame(
    ui: &mut egui::Ui,
    width: f32,
    title: &str,
    count: usize,
    hue: Color32,
    recipe: Option<Capability>,
    body: impl FnOnce(&mut egui::Ui),
) -> bool {
    let colors = theme::palette(ui.ctx());
    let mut configure = false;
    egui::Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0_f32, colors.border))
        .corner_radius(11)
        .inner_margin(egui::Margin::symmetric(10, 10))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width((width - 22.0).max(160.0));
                // Top colored column accent bar
                let (bar, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
                ui.painter().rect_filled(bar, 2, hue.gamma_multiply(0.75));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(12.0).strong().color(colors.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(cap) = recipe {
                            configure = icon_action(
                                ui,
                                Icon::Settings,
                                &format!("Configure {} recipe", cap.label()),
                                "Edit the instructions this stage's workers receive.",
                                true,
                            )
                            .clicked();
                        }
                        status_pill(ui, &count.to_string(), hue);
                    });
                });
                ui.add_space(6.0);
                body(ui);
            });
        });
    configure
}

fn render_kanban_run_card(
    ui: &mut egui::Ui,
    run: &FactoryRun,
    selected: bool,
    col_hue: Color32,
) -> bool {
    let colors = theme::palette(ui.ctx());
    let fill = if selected {
        colors.accent_bg
    } else {
        colors.bg
    };
    let border = if selected {
        colors.accent.gamma_multiply(0.55)
    } else {
        colors.border
    };
    let stage_word = run
        .pending_gate
        .as_ref()
        .map(|g| format!("{} gate", g.capability.label()))
        .or_else(|| run.current_capability().map(|c| c.label().to_owned()))
        .unwrap_or_else(|| run.status.label().to_owned());

    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(9, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                status_pill(ui, &stage_word, col_hue);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("${:.2}", run.total_cost_usd))
                            .size(10.5)
                            .color(colors.muted),
                    );
                });
            });
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(&run.intent_title)
                        .size(11.8)
                        .strong()
                        .color(colors.text),
                )
                .wrap(),
            );
            ui.add_space(5.0);
            // Compact segmented progress bar across full stages
            let bar_w = ui.available_width();
            let seg_count = run.stages.len().max(1);
            let gap = 2.0;
            let seg_w = ((bar_w - gap * (seg_count - 1) as f32) / seg_count as f32).max(6.0);
            let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 4.0), Sense::hover());
            for (i, st) in run.stages.iter().enumerate() {
                let x = bar_rect.left() + i as f32 * (seg_w + gap);
                let r =
                    egui::Rect::from_min_size(egui::pos2(x, bar_rect.top()), Vec2::new(seg_w, 4.0));
                let c = match st.status {
                    StageStatus::Passed => colors.green,
                    StageStatus::Running => colors.accent,
                    StageStatus::WaitingHuman => colors.amber,
                    StageStatus::Failed => colors.red,
                    StageStatus::Pending | StageStatus::Skipped => colors.border,
                };
                ui.painter().rect_filled(r, 2, c);
            }
            if run.repairs_used > 0 || run.pr_url.is_some() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if run.repairs_used > 0 {
                        status_pill(ui, &format!("{} repair", run.repairs_used), colors.amber);
                    }
                    if let Some(pr) = &run.pr_url {
                        ui.hyperlink_to(
                            RichText::new("View PR →").size(10.5).color(colors.blue),
                            pr,
                        );
                    }
                });
            }
        })
        .response
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.clicked()
}

fn apply_markdown_format(
    ctx: &egui::Context,
    edit_id: egui::Id,
    value: &mut String,
    prefix: &str,
    suffix: &str,
    placeholder: &str,
) {
    use egui::text::{CCursor, CCursorRange};
    let mut state = egui::TextEdit::load_state(ctx, edit_id).unwrap_or_default();
    let count = value.chars().count();
    let range = state
        .cursor
        .char_range()
        .unwrap_or_else(|| CCursorRange::one(CCursor::new(count)));
    let chars = range.as_sorted_char_range();
    let byte = |n| value.char_indices().nth(n).map_or(value.len(), |(i, _)| i);
    let (start, end) = (byte(chars.start), byte(chars.end));
    let prefix = if start == 0 || value[..start].ends_with('\n') {
        prefix.trim_start_matches('\n')
    } else {
        prefix
    };
    let inner = if start == end {
        placeholder
    } else {
        &value[start..end]
    };
    let inner_start = chars.start.min(count) + prefix.chars().count();
    let selection = CCursorRange::two(
        CCursor::new(inner_start),
        CCursor::new(inner_start + inner.chars().count()),
    );
    let replacement = format!("{prefix}{inner}{suffix}");
    let mut undo = state.undoer();
    undo.add_undo(&(range, value.clone()));
    value.replace_range(start..end, &replacement);
    undo.feed_state(ctx.input(|i| i.time), &(selection, value.clone()));
    undo.add_undo(&(selection, value.clone()));
    state.set_undoer(undo);
    state.cursor.set_char_range(Some(selection));
    state.store(ctx, edit_id);
    ctx.memory_mut(|m| m.request_focus(edit_id));
}

/// Rich WYSIWYG-style Markdown Editor with a formatting toolbar (converts clicks to
/// clean Markdown) and instant Preview / Split / Markdown view modes rendered via
/// Pui's native themed Markdown engine.
fn wysiwyg_markdown_editor(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    title: &str,
    hint: &str,
    value: &mut String,
    mode: &mut ContextEditorMode,
) -> bool {
    let colors = theme::palette(ui.ctx());
    let mut changed = false;
    let edit_id = ui.make_persistent_id((id_salt, "md-editor"));

    egui::Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0_f32, colors.border))
        .corner_radius(11)
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Top bar: Title + Mode selector (Preview / Split / Markdown)
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(title).size(12.5).strong().color(colors.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for m in ContextEditorMode::ALL.into_iter().rev() {
                                let active = *mode == m;
                                if action_pill(ui, m.label(), colors.accent, active, true).clicked()
                                {
                                    *mode = m;
                                }
                            }
                        });
                    });
                });

            // All three modes edit the same Markdown document.
            {
                let (sep, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(sep, 0, colors.border);
                egui::Frame::new()
                    .fill(colors.bg.gamma_multiply(0.55))
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                            for (label, tip, pre, suf, ph) in [
                                ("H2", "Heading 2", "\n## ", "\n", "Section heading"),
                                ("H3", "Heading 3", "\n### ", "\n", "Subsection"),
                                ("B", "Bold", "**", "**", "bold text"),
                                ("I", "Italic", "*", "*", "italic text"),
                                ("`Code`", "Inline code", "`", "`", "symbol"),
                                ("• List", "Bullet item", "\n- ", "", "List item"),
                                ("1. List", "Numbered item", "\n1. ", "", "Step one"),
                                ("> Quote", "Callout / Quote", "\n> ", "", "Important note"),
                                ("</> Block", "Code block", "\n```\n", "\n```\n", "command"),
                            ] {
                                let resp = ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(label)
                                                .size(11.0)
                                                .strong()
                                                .color(colors.muted),
                                        )
                                        .fill(colors.surface)
                                        .stroke(Stroke::new(1.0_f32, colors.border))
                                        .corner_radius(6)
                                        .min_size(Vec2::new(0.0, 22.0)),
                                    )
                                    .on_hover_text(tip)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if resp.clicked() {
                                    apply_markdown_format(ui.ctx(), edit_id, value, pre, suf, ph);
                                    changed = true;
                                }
                            }
                        });
                    });
            }

            let (sep2, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(sep2, 0, colors.border);

            // Body pane(s)
            egui::Frame::new()
                .fill(colors.bg)
                .corner_radius(egui::CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 10,
                    se: 10,
                })
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let avail = ui.available_width();
                    let effective = if *mode == ContextEditorMode::Split && avail < 640.0 {
                        ContextEditorMode::Visual
                    } else {
                        *mode
                    };
                    match effective {
                        ContextEditorMode::Visual => {
                            changed |=
                                composer_text::edit_document(ui, edit_id, value, hint).changed();
                        }
                        ContextEditorMode::Markdown => {
                            changed |= ui
                                .add(
                                    egui::TextEdit::multiline(value)
                                        .id(edit_id)
                                        .hint_text(hint)
                                        .frame(false)
                                        .desired_rows(7)
                                        .desired_width(f32::INFINITY)
                                        .font(FontId::proportional(12.2)),
                                )
                                .changed();
                        }
                        ContextEditorMode::Split => {
                            let half = ((avail - 16.0) / 2.0).max(200.0);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.vertical(|ui| {
                                    ui.set_width(half);
                                    ui.label(RichText::new("Editor").size(10.0).color(colors.dim));
                                    ui.add_space(3.0);
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::multiline(value)
                                                .id(edit_id)
                                                .hint_text(hint)
                                                .frame(false)
                                                .desired_rows(8)
                                                .desired_width(half)
                                                .font(FontId::proportional(12.0)),
                                        )
                                        .changed();
                                });
                                let (vline, _) =
                                    ui.allocate_exact_size(Vec2::new(1.0, 180.0), Sense::hover());
                                ui.painter().rect_filled(vline, 0, colors.border);
                                ui.vertical(|ui| {
                                    ui.set_width(half);
                                    ui.label(
                                        RichText::new("Live Markdown Preview")
                                            .size(10.0)
                                            .color(colors.dim),
                                    );
                                    ui.add_space(3.0);
                                    if value.trim().is_empty() {
                                        ui.label(RichText::new(hint).size(12.0).color(colors.dim));
                                    } else {
                                        crate::markdown::show(ui, value);
                                    }
                                });
                            });
                        }
                    }
                });
        });

    changed
}

fn factory_input(ui: &mut egui::Ui, value: &mut String, hint: &str, multiline: bool) {
    let colors = theme::palette(ui.ctx());
    egui::Frame::new()
        .fill(colors.bg)
        .stroke(Stroke::new(1.0_f32, colors.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if multiline {
                ui.add(
                    egui::TextEdit::multiline(value)
                        .hint_text(hint)
                        .frame(false)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .font(FontId::proportional(12.0)),
                );
            } else {
                ui.add(
                    egui::TextEdit::singleline(value)
                        .hint_text(hint)
                        .frame(false)
                        .desired_width(f32::INFINITY)
                        .font(FontId::proportional(12.0)),
                );
            }
        });
}

impl Pui {
    pub(in crate::app) fn factory_panel(&mut self, ctx: &egui::Context) {
        let colors = theme::palette(ctx);
        if let Some(reason) = self.factory.storage_blocked().map(str::to_owned) {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("Software Factory");
                ui.label(reason);
                if let Some(dir) = self.factory.store_dir.clone()
                    && self.factory.store_lock.is_none()
                    && action_pill(ui, "Retry", colors.blue, false, true).clicked()
                {
                    self.factory.storage_error = None;
                    self.factory.open_store(dir);
                }
                if action_pill(ui, "Back to chat", colors.muted, false, true).clicked() {
                    self.factory.open = false;
                }
            });
            return;
        }
        if self.factory.inspector.is_some() {
            self.factory_inspector_panel(ctx);
            return;
        }
        let now = crate::factory::now_secs();
        let metrics =
            telemetry::compute_metrics(&self.factory.store.intents, &self.factory.store.runs, now);
        let waiting_intents = metrics.queued_intents
            + self
                .factory
                .store
                .intents
                .iter()
                .filter(|i| i.status == IntentStatus::Draft)
                .count();

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(colors.bg)
                    .inner_margin(egui::Margin::symmetric(24, 16)),
            )
            .show(ctx, |ui| {
                // Header row
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            icons::inline(ui, Icon::Spark, colors.accent);
                            ui.label(
                                RichText::new("Software Factory")
                                    .size(18.0)
                                    .strong()
                                    .color(colors.text),
                            );
                            status_pill(
                                ui,
                                self.factory.store.policy.default_autonomy.label(),
                                colors.accent,
                            );
                            let active_triggers = self.factory.store.triggers.active_rule_count();
                            if active_triggers > 0 {
                                status_pill(
                                    ui,
                                    &format!("{active_triggers} trigger{}", if active_triggers == 1 { "" } else { "s" }),
                                    colors.green,
                                );
                            }
                        });
                        ui.label(
                            RichText::new(
                                "Turn intents into reviewed changes: plan, build, check and release with human approval where policy requires it.",
                            )
                            .size(11.5)
                            .color(colors.muted),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        // Never discard an open draft or a running AI refiner.
                        let editing =
                            self.factory.draft.open || self.factory.draft.refining_agent.is_some();
                        let new_label = if editing { "Continue draft" } else { "+ New intent" };
                        let new_tip = if editing {
                            "Return to the intent you are editing. Close it first to start another."
                        } else {
                            "Describe new work for the Factory."
                        };
                        let new_clicked = action_pill(ui, new_label, colors.accent, true, true)
                            .on_hover_text(new_tip)
                            .clicked();
                        if new_clicked && editing {
                            self.factory.draft.open = true;
                            self.factory.tab = FactoryTab::Queue;
                        } else if new_clicked {
                            let default_autonomy = self.factory.store.policy.default_autonomy;
                            let default_budget = self.factory.store.policy.default_run_budget_usd;
                            let default_checks = self
                                .factory
                                .store
                                .context_for(&self.prefs.cwd)
                                .map(|c| c.default_checks.clone())
                                .unwrap_or_default();
                            self.factory.draft.reset(
                                default_autonomy,
                                default_budget,
                                &default_checks,
                            );
                            self.factory.tab = FactoryTab::Queue;
                        }
                        if action_pill(ui, "Back to chat", colors.muted, false, true).clicked() {
                            self.factory.open = false;
                        }
                    });
                });

                ui.add_space(10.0);

                // Tab bar
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for tab in FactoryTab::ALL {
                        let selected = self.factory.tab == tab;
                        let label = if tab == FactoryTab::Floor && metrics.needs_human > 0 {
                            format!("{} ({})", tab.label(), metrics.needs_human)
                        } else if tab == FactoryTab::Queue && waiting_intents > 0 {
                            format!("{} ({waiting_intents})", tab.label())
                        } else {
                            tab.label().to_owned()
                        };
                        let resp = ui
                            .add(
                                egui::Button::new(RichText::new(label).size(12.0).color(
                                    if selected {
                                        colors.text
                                    } else {
                                        colors.muted
                                    },
                                ))
                                .fill(if selected {
                                    colors.accent_bg
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(Stroke::NONE)
                                .corner_radius(7)
                                .min_size(Vec2::new(0.0, 28.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            self.factory.tab = tab;
                        }
                    }
                });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(8.0);

                // Notice / Error banner
                if let Some(err) = self.factory.error.clone() {
                    egui::Frame::new()
                        .fill(colors.red.gamma_multiply(0.12))
                        .stroke(Stroke::new(1.0_f32, colors.red.gamma_multiply(0.35)))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&err).size(12.0).color(colors.red));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if action_pill(ui, "Dismiss", colors.red, false, true).clicked() {
                                        self.factory.error = None;
                                    }
                                });
                            });
                        });
                    ui.add_space(8.0);
                } else if let Some(note) = self.factory.notice.clone() {
                    egui::Frame::new()
                        .fill(colors.green.gamma_multiply(0.11))
                        .stroke(Stroke::new(1.0_f32, colors.green.gamma_multiply(0.30)))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&note).size(12.0).color(colors.green));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if action_pill(ui, "Dismiss", colors.green, false, true)
                                        .clicked()
                                    {
                                        self.factory.notice = None;
                                    }
                                });
                            });
                        });
                    ui.add_space(8.0);
                }

                egui::ScrollArea::vertical()
                    .id_salt(("factory-scroll", self.factory.tab))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match self.factory.tab {
                            FactoryTab::Floor => self.render_factory_floor(ui, &metrics),
                            FactoryTab::Queue => self.render_factory_queue(ui),
                            FactoryTab::Context => self.render_factory_context(ui),
                            FactoryTab::Governance => self.render_factory_governance(ui),
                            FactoryTab::Observability => {
                                self.render_factory_observability(ui, &metrics, now)
                            }
                        }
                        ui.add_space(20.0);
                    });
            });
    }

    fn render_factory_floor(&mut self, ui: &mut egui::Ui, metrics: &telemetry::FactoryMetrics) {
        let colors = theme::palette(ui.ctx());
        let max_lanes = self.factory.store.policy.max_concurrent_lanes;
        // Runs waiting for approval keep their lane reserved.
        let busy_lanes = self.factory.active_lanes_count();
        let avail = ui.available_width();

        // 1. KPI strip (5 compact colorful cards)
        let kpis = [
            (
                "Lanes in use",
                format!("{busy_lanes}/{max_lanes}"),
                if busy_lanes > 0 {
                    colors.accent
                } else {
                    colors.muted
                },
            ),
            (
                "Needs human",
                metrics.needs_human.to_string(),
                if metrics.needs_human > 0 {
                    colors.amber
                } else {
                    colors.green
                },
            ),
            ("Shipped", metrics.shipped.to_string(), colors.green),
            (
                "First-pass assurance",
                format!("{:.0}%", metrics.first_pass_assurance_pct),
                colors.blue,
            ),
            (
                "Spend (24h / total)",
                format!(
                    "${:.2} / ${:.2}",
                    metrics.today_spend_usd, metrics.total_spend_usd
                ),
                if metrics.today_spend_usd >= self.factory.store.policy.daily_budget_usd * 0.8 {
                    colors.amber
                } else {
                    colors.text
                },
            ),
        ];
        let cols = if avail >= 760.0 {
            5
        } else if avail >= 480.0 {
            3
        } else {
            2
        };
        let gap = 8.0;
        let card_w = ((avail - gap * (cols - 1) as f32) / cols as f32).max(110.0);
        for chunk in kpis.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (title, value, hue) in chunk {
                    egui::Frame::new()
                        .fill(colors.surface)
                        .stroke(Stroke::new(1.0_f32, colors.border))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width((card_w - 26.0).max(76.0));
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.label(RichText::new(*title).size(10.5).color(colors.muted));
                                ui.label(RichText::new(value).size(16.0).strong().color(*hue));
                            });
                        });
                }
            });
            ui.add_space(gap);
        }

        ui.add_space(4.0);

        // 2. Production Pipeline Kanban Board (plain full words — zero acronyms)
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Production Pipeline")
                    .size(13.5)
                    .strong()
                    .color(colors.text),
            );
            if let Some(b) = metrics.bottleneck {
                status_pill(
                    ui,
                    &format!("Busiest stage: {}", b.label()),
                    cap_color(b, colors),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if action_pill(ui, "List", colors.accent, !self.factory.floor_kanban, true)
                    .clicked()
                {
                    self.factory.floor_kanban = false;
                }
                if action_pill(ui, "Kanban", colors.accent, self.factory.floor_kanban, true)
                    .clicked()
                {
                    self.factory.floor_kanban = true;
                }
            });
        });
        ui.add_space(6.0);

        // Human Escalation & Gate Inbox (kept top-priority when any run needs sign-off)
        let gated_runs: Vec<FactoryRun> = self
            .factory
            .store
            .runs
            .iter()
            .filter(|r| r.status == RunStatus::NeedsHuman)
            .cloned()
            .collect();
        if !gated_runs.is_empty() {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Needs Your Approval")
                        .size(13.0)
                        .strong()
                        .color(colors.amber),
                );
                status_pill(ui, &format!("{} waiting", gated_runs.len()), colors.amber);
            });
            ui.add_space(6.0);
            for run in gated_runs {
                self.render_escalation_card(ui, &run);
                ui.add_space(8.0);
            }
            ui.add_space(4.0);
        }

        if self.factory.floor_kanban {
            self.render_factory_kanban_board(ui);
            ui.add_space(12.0);
            // Selected run Evidence Inspector directly below the Kanban board
            if let Some(selected_id) = self.factory.selected_run.clone()
                && let Some(run) = self
                    .factory
                    .store
                    .runs
                    .iter()
                    .find(|r| r.id == selected_id)
                    .cloned()
            {
                ui.label(
                    RichText::new("Selected run")
                        .size(13.0)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(6.0);
                self.render_run_inspector(ui, &run);
                ui.add_space(12.0);
            }
        } else {
            self.render_factory_runs_list(ui, avail);
            ui.add_space(12.0);
        }

        // Jira Backlog Board (preserved below pipeline)
        self.render_factory_jira_board(ui);
        self.render_factory_confirm(ui.ctx());
    }

    fn render_factory_kanban_board(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let waiting_intents: Vec<_> = self
            .factory
            .store
            .intents
            .iter()
            .filter(|i| matches!(i.status, IntentStatus::Queued | IntentStatus::Draft))
            .cloned()
            .collect();
        let runs = &self.factory.store.runs;
        if self.factory.selected_run.is_none() {
            self.factory.selected_run = runs.first().map(|r| r.id.clone());
        }
        let selected_id = self.factory.selected_run.clone();

        let mut columns: Vec<(BoardColumn, Vec<&FactoryRun>)> =
            BoardColumn::ALL.iter().map(|c| (*c, Vec::new())).collect();
        for run in runs {
            let col = board::board_column(run);
            if let Some((_, list)) = columns.iter_mut().find(|(c, _)| *c == col) {
                list.push(run);
            }
        }
        // The stopped column only appears when it has cards.
        columns.retain(|(c, list)| *c != BoardColumn::Stopped || !list.is_empty());

        let col_count = columns.len() + 1;
        let gap = 8.0;
        let avail = ui.available_width();
        let col_w = ((avail - gap * (col_count - 1) as f32) / col_count as f32).max(205.0);

        let mut launch_intent_id: Option<String> = None;
        let mut configure_cap: Option<Capability> = None;
        let admitted: Vec<bool> = waiting_intents
            .iter()
            .map(|i| self.factory.admissions.contains_key(&i.id))
            .collect();

        egui::ScrollArea::horizontal()
            .id_salt("factory-kanban-board-scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;

                    // Column 1: intents not yet running (Drafts and Queued)
                    kanban_column_frame(ui, col_w, "Drafts & queued", waiting_intents.len(), colors.muted, None, |ui| {
                        if waiting_intents.is_empty() {
                            ui.label(
                                RichText::new("Nothing waiting to start")
                                    .size(11.0)
                                    .color(colors.dim),
                            );
                        }
                        for (intent, admitted) in waiting_intents.iter().zip(&admitted) {
                            egui::Frame::new()
                                .fill(colors.bg)
                                .stroke(Stroke::new(1.0_f32, colors.border))
                                .corner_radius(8)
                                .inner_margin(egui::Margin::symmetric(9, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&intent.title)
                                                .size(11.5)
                                                .strong()
                                                .color(colors.text),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(3.0);
                                    ui.horizontal_wrapped(|ui| {
                                        let draft = intent.status == IntentStatus::Draft;
                                        status_pill(
                                            ui,
                                            intent.status.label(),
                                            if draft { colors.muted } else { colors.blue },
                                        );
                                        status_pill(ui, intent.risk_tier.label(), colors.muted);
                                        match board::intent_action(intent, *admitted) {
                                            IntentAction::Launch => {
                                                if action_pill(ui, "Launch", colors.green, true, true)
                                                    .on_hover_text("Start this intent now, or queue it if every lane is busy.")
                                                    .clicked()
                                                {
                                                    launch_intent_id = Some(intent.id.clone());
                                                }
                                            }
                                            IntentAction::WaitingForLane => {
                                                ui.label(
                                                    RichText::new("Starts when a lane is free")
                                                        .size(10.5)
                                                        .color(colors.muted),
                                                );
                                            }
                                            IntentAction::Retry | IntentAction::None => {}
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    });

                    for (column, col_runs) in &columns {
                        let col_hue = column.hue(colors);
                        let configure = kanban_column_frame(
                            ui,
                            col_w,
                            column.title(),
                            col_runs.len(),
                            col_hue,
                            column.recipe(),
                            |ui| {
                                if col_runs.is_empty() {
                                    ui.label(
                                        RichText::new("No runs here")
                                            .size(11.0)
                                            .color(colors.dim),
                                    );
                                }
                                let limit = if matches!(column, BoardColumn::Stopped | BoardColumn::Shipped) { 12 } else { usize::MAX };
                                for run in col_runs.iter().take(limit) {
                                    let is_sel = selected_id.as_deref() == Some(run.id.as_str());
                                    if render_kanban_run_card(ui, run, is_sel, col_hue) {
                                        self.factory.selected_run = Some(run.id.clone());
                                    }
                                    ui.add_space(6.0);
                                }
                                if col_runs.len() > limit {
                                    ui.label(theme::small(ui, format!("Showing the newest {limit}. Switch to List to see all runs.")));
                                }
                            },
                        );
                        if configure {
                            configure_cap = column.recipe();
                        }
                    }
                });
            });

        if let Some(id) = launch_intent_id {
            self.launch_factory_intent_from_ui(&id);
        } else if let Some(cap) = configure_cap {
            self.factory.selected_capability = cap;
            self.factory.tab = FactoryTab::Context;
        }
    }

    /// Launch request from a Factory button. The notice reflects what the runner did:
    /// a busy factory queues the intent, a refused admission keeps the runner's error.
    fn launch_factory_intent_from_ui(&mut self, id: &str) {
        self.factory.notice = None;
        let error_before = self.factory.error.clone();
        self.start_factory_run_for_intent(id);
        if self.factory.error != error_before {
            return;
        }
        let status = self
            .factory
            .store
            .intents
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.status);
        if let Some(msg) = board::launch_outcome(status) {
            self.factory.notice = Some(msg.into());
        }
    }

    fn render_factory_runs_list(&mut self, ui: &mut egui::Ui, avail: f32) {
        let colors = theme::palette(ui.ctx());
        if self.factory.store.runs.is_empty() {
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.border))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(16, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("No factory runs yet.")
                            .size(13.0)
                            .strong()
                            .color(colors.text),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Click \"+ New intent\" or use \"Send to Software Factory\" on any chat in the sidebar.",
                        )
                        .size(12.0)
                        .color(colors.muted),
                    );
                });
            return;
        }

        let runs_snapshot = self.factory.store.runs.clone();
        if self.factory.selected_run.is_none() {
            self.factory.selected_run = runs_snapshot.first().map(|r| r.id.clone());
        }
        let selected_id = self.factory.selected_run.clone();
        let wide = avail >= 860.0;
        if wide {
            let left_w = (avail * 0.44).clamp(320.0, 460.0);
            let right_w = (avail - left_w - 12.0).max(320.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    for run in &runs_snapshot {
                        let is_sel = selected_id.as_deref() == Some(run.id.as_str());
                        self.render_run_list_card(ui, run, is_sel);
                        ui.add_space(6.0);
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    if let Some(run) = runs_snapshot
                        .iter()
                        .find(|r| Some(r.id.as_str()) == selected_id.as_deref())
                    {
                        self.render_run_inspector(ui, run);
                    }
                });
            });
        } else {
            for run in &runs_snapshot {
                let is_sel = selected_id.as_deref() == Some(run.id.as_str());
                self.render_run_list_card(ui, run, is_sel);
                ui.add_space(6.0);
            }
            if let Some(run) = runs_snapshot
                .iter()
                .find(|r| Some(r.id.as_str()) == selected_id.as_deref())
            {
                ui.add_space(8.0);
                self.render_run_inspector(ui, run);
            }
        }
    }

    fn render_escalation_card(&mut self, ui: &mut egui::Ui, run: &FactoryRun) {
        let colors = theme::palette(ui.ctx());
        let gate_cap = run
            .pending_gate
            .as_ref()
            .map(|g| g.capability)
            .or_else(|| run.current_capability())
            .unwrap_or(Capability::Release);
        let reason = run
            .pending_gate
            .as_ref()
            .map(|g| g.reason.as_str())
            .unwrap_or("Awaiting human sign-off");
        let ready = run.evidence.scorecard.release_ready();
        let host_consent = self.factory_host_consent_pending(&run.id);

        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.amber.gamma_multiply(0.45)))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    status_pill(ui, &format!("{} Gate", gate_cap.label()), colors.amber);
                    ui.label(
                        RichText::new(&run.intent_title)
                            .size(13.0)
                            .strong()
                            .color(colors.text),
                    );
                    if let Some(branch) = &run.branch {
                        ui.label(
                            RichText::new(branch)
                                .size(11.0)
                                .monospace()
                                .color(colors.muted),
                        );
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(RichText::new(reason).size(12.0).color(colors.muted)).wrap(),
                );
                ui.add_space(6.0);

                // Compact 5-dimension assurance strip
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    for dim in AssuranceDimension::ALL {
                        let res = run.evidence.scorecard.get(dim);
                        let col = gate_color(res.status, colors);
                        status_pill(
                            ui,
                            &format!("{}: {}", dim.label(), res.status.label()),
                            col,
                        );
                    }
                    if run.evidence.diff.files_changed > 0 {
                        ui.label(
                            RichText::new(format!(
                                "{} files (+{} -{})",
                                run.evidence.diff.files_changed,
                                run.evidence.diff.lines_added,
                                run.evidence.diff.lines_removed
                            ))
                            .size(11.0)
                            .color(colors.muted),
                        );
                    }
                });

                ui.add_space(8.0);
                let note = self
                    .factory
                    .gate_note_inputs
                    .entry(run.id.clone())
                    .or_default();
                factory_input(
                    ui,
                    note,
                    "Optional approval note, override rationale, or revision feedback…",
                    false,
                );
                let current_note = note.clone();

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    if ready || host_consent {
                        let label = if host_consent { "Approve listed host actions".to_owned() } else { format!("Approve & run {}", gate_cap.label()) };
                        if action_pill(
                            ui,
                            &label,
                            colors.green,
                            true,
                            true,
                        )
                        .clicked()
                        {
                            self.approve_factory_gate(&run.id, false, current_note.clone());
                            self.factory.gate_note_inputs.remove(&run.id);
                        }
                    } else if action_pill(
                        ui,
                        "Record audited override & advance",
                        colors.amber,
                        true,
                        !current_note.trim().is_empty(),
                    )
                    .on_disabled_hover_text("Enter an audit rationale above to override a failing/pending assurance gate.")
                    .clicked()
                    {
                        self.approve_factory_gate(&run.id, true, current_note.clone());
                        self.factory.gate_note_inputs.remove(&run.id);
                    }
                    if action_pill(
                        ui,
                        "Request revision",
                        colors.accent,
                        false,
                        !current_note.trim().is_empty(),
                    )
                    .on_hover_text("Send the note above back to Build as revision instructions.")
                    .on_disabled_hover_text("Write what should change in the note above first.")
                    .clicked()
                    {
                        self.request_factory_revision(&run.id, current_note.clone());
                        self.factory.gate_note_inputs.remove(&run.id);
                    }
                    let showing = self.factory.selected_run.as_deref() == Some(run.id.as_str());
                    if action_pill(ui, "Show evidence", colors.muted, showing, !showing)
                        .on_hover_text("Show this run's checks, stages and findings below.")
                        .on_disabled_hover_text("This run's evidence is shown below.")
                        .clicked()
                    {
                        self.factory.selected_run = Some(run.id.clone());
                    }
                    if action_pill(ui, "Cancel run…", colors.red, false, true).clicked() {
                        request_confirm(
                            ui.ctx(),
                            FactoryConfirm::CancelRun {
                                id: run.id.clone(),
                                title: run.intent_title.clone(),
                            },
                        );
                    }
                });
            });
    }

    fn render_run_list_card(&mut self, ui: &mut egui::Ui, run: &FactoryRun, selected: bool) {
        let colors = theme::palette(ui.ctx());
        let hue = run_status_color(run.status, colors);
        let fill = if selected {
            colors.accent_bg
        } else {
            colors.surface
        };
        let border = if selected {
            colors.accent.gamma_multiply(0.45)
        } else {
            colors.border
        };

        let resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    status_pill(ui, run.status.label(), hue);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("${:.2}", run.total_cost_usd))
                                .size(11.0)
                                .color(colors.muted),
                        );
                        if run.repairs_used > 0 {
                            ui.label(
                                RichText::new(format!("{} repair", run.repairs_used))
                                    .size(10.5)
                                    .color(colors.amber),
                            );
                        }
                    });
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&run.intent_title)
                            .size(12.5)
                            .strong()
                            .color(colors.text),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                // Segmented stage progress bar
                let bar_w = ui.available_width();
                let seg_count = run.stages.len().max(1);
                let gap = 3.0;
                let seg_w = ((bar_w - gap * (seg_count - 1) as f32) / seg_count as f32).max(8.0);
                let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 5.0), Sense::hover());
                for (i, st) in run.stages.iter().enumerate() {
                    let x = bar_rect.left() + i as f32 * (seg_w + gap);
                    let r = egui::Rect::from_min_size(
                        egui::pos2(x, bar_rect.top()),
                        Vec2::new(seg_w, 5.0),
                    );
                    let c = match st.status {
                        StageStatus::Passed => colors.green,
                        StageStatus::Running => colors.accent,
                        StageStatus::WaitingHuman => colors.amber,
                        StageStatus::Failed => colors.red,
                        StageStatus::Pending | StageStatus::Skipped => colors.border,
                    };
                    ui.painter().rect_filled(r, 2, c);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let cur = match run.status {
                        RunStatus::Running | RunStatus::NeedsHuman => {
                            run.current_capability().map_or("Finishing", |c| c.label())
                        }
                        status => status.label(),
                    };
                    ui.label(
                        RichText::new(format!("{} · {}", run.blueprint_id, cur))
                            .size(10.5)
                            .color(colors.muted),
                    );
                });
            })
            .response
            .interact(Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            self.factory.selected_run = Some(run.id.clone());
        }
    }

    fn render_run_inspector(&mut self, ui: &mut egui::Ui, run: &FactoryRun) {
        let colors = theme::palette(ui.ctx());
        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&run.intent_title)
                            .size(13.5)
                            .strong()
                            .color(colors.text),
                    );
                    status_pill(ui, run.status.label(), run_status_color(run.status, colors));
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Run `{}` · Blueprint `{}` · Spend ${:.2}",
                            run.id, run.blueprint_id, run.total_cost_usd
                        ))
                        .size(11.0)
                        .color(colors.muted),
                    );
                    if let Some(branch) = &run.branch {
                        ui.label(
                            RichText::new(format!("· {branch}"))
                                .size(11.0)
                                .monospace()
                                .color(colors.accent),
                        );
                    }
                });
                if let Some(pr) = &run.pr_url {
                    ui.add_space(4.0);
                    ui.hyperlink_to(
                        RichText::new(format!("Open PR: {pr}"))
                            .size(11.5)
                            .color(colors.blue),
                        pr,
                    );
                }

                ui.add_space(10.0);
                ui.label(
                    RichText::new("Assurance Scorecard")
                        .size(12.0)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(4.0);
                for dim in AssuranceDimension::ALL {
                    let res = run.evidence.scorecard.get(dim);
                    ui.horizontal(|ui| {
                        ui.set_min_width(96.0);
                        ui.label(RichText::new(dim.label()).size(11.5).color(colors.muted));
                        status_pill(ui, res.status.label(), gate_color(res.status, colors));
                        ui.add(
                            egui::Label::new(
                                RichText::new(&res.summary).size(11.5).color(colors.text),
                            )
                            .wrap(),
                        );
                    });
                }

                ui.add_space(10.0);
                ui.label(
                    RichText::new("Capability Pipeline Timeline")
                        .size(12.0)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(4.0);
                for (stage_idx, stage) in run.stages.iter().enumerate() {
                    let st_col = match stage.status {
                        StageStatus::Passed => colors.green,
                        StageStatus::Running => colors.accent,
                        StageStatus::WaitingHuman => colors.amber,
                        StageStatus::Failed => colors.red,
                        StageStatus::Pending | StageStatus::Skipped => colors.dim,
                    };
                    egui::Frame::new()
                        .fill(colors.bg)
                        .stroke(Stroke::new(1.0_f32, colors.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(stage.capability.label())
                                        .size(12.0)
                                        .strong()
                                        .color(cap_color(stage.capability, colors)),
                                );
                                status_pill(ui, stage.status.label(), st_col);
                                if stage.attempt > 0 {
                                    ui.label(
                                        RichText::new(format!("attempt {}", stage.attempt))
                                            .size(10.5)
                                            .color(colors.dim),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let owner = agents::FactoryWorkerOwner::Stage {
                                        run_id: run.id.clone(),
                                        stage_idx,
                                    };
                                    if let Some(aid) = &stage.agent_id
                                        && self.owns_factory_worker(aid, &owner)
                                        && action_pill(
                                            ui,
                                            "Inspect worker",
                                            colors.blue,
                                            false,
                                            true,
                                        )
                                        .clicked()
                                    {
                                        self.open_factory_inspector(owner, aid.clone());
                                    }
                                    if stage.cost_usd > 0.0 {
                                        ui.label(
                                            RichText::new(format!("${:.2}", stage.cost_usd))
                                                .size(10.5)
                                                .color(colors.muted),
                                        );
                                    }
                                });
                            });
                            if !stage.summary.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&stage.summary)
                                            .size(11.5)
                                            .color(colors.muted),
                                    )
                                    .wrap(),
                                );
                            }
                            if let Some(err) = &stage.error {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(err).size(11.5).color(colors.red),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    ui.add_space(4.0);
                }

                // Frozen Checks & Evidence
                if !run.evidence.checks.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Deterministic Check Evidence")
                            .size(12.0)
                            .strong()
                            .color(colors.text),
                    );
                    ui.add_space(4.0);
                    for chk in &run.evidence.checks {
                        let c = if chk.passed { colors.green } else { colors.red };
                        ui.horizontal_wrapped(|ui| {
                            status_pill(ui, if chk.passed { "PASS" } else { "FAIL" }, c);
                            ui.label(
                                RichText::new(&chk.command)
                                    .size(11.0)
                                    .monospace()
                                    .color(colors.text),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "({}ms, exit {})",
                                    chk.duration_ms, chk.exit_code
                                ))
                                .size(10.5)
                                .color(colors.dim),
                            );
                        });
                    }
                }

                if !run.evidence.findings.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Security & Policy Findings")
                            .size(12.0)
                            .strong()
                            .color(colors.text),
                    );
                    ui.add_space(4.0);
                    for f in &run.evidence.findings {
                        let c = match f.severity {
                            Severity::Critical | Severity::High => colors.red,
                            Severity::Medium => colors.amber,
                            Severity::Low => colors.muted,
                        };
                        ui.horizontal_wrapped(|ui| {
                            status_pill(ui, f.severity.label(), c);
                            ui.label(RichText::new(&f.message).size(11.5).color(colors.text));
                        });
                    }
                }
            });
    }

    fn render_factory_jira_board(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let mut sync_now = false;
        let mut enqueue_ticket: Option<(crate::jira::Ticket, crate::jira::Status, bool)> = None;
        let mut structure_ticket: Option<(crate::jira::Ticket, crate::jira::Status)> = None;
        let mut toggle_watch = false;

        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(14, 11))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new("Jira tickets")
                            .size(13.0)
                            .strong()
                            .color(colors.text),
                    );
                    let watch_on = self.factory.store.triggers.jira.enabled;
                    let auto_launch = self.factory.store.triggers.jira.auto_launch;
                    status_pill(
                        ui,
                        match (watch_on, auto_launch) {
                            (true, true) => "Watching · starts work",
                            (true, false) => "Watching · creates drafts",
                            (false, _) => "Not watching",
                        },
                        if watch_on { colors.green } else { colors.muted },
                    );
                    if !self.factory.jira_board_tickets.is_empty() {
                        status_pill(
                            ui,
                            &format!("{} tickets", self.factory.jira_board_tickets.len()),
                            colors.accent,
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let sync_label = if self.factory.jira_poll_in_flight {
                            "Syncing…"
                        } else {
                            "Sync Jira"
                        };
                        if action_pill(
                            ui,
                            sync_label,
                            colors.accent,
                            false,
                            !self.factory.jira_poll_in_flight && !self.demo,
                        )
                        .on_hover_text("Load your recent Jira tickets now.")
                        .on_disabled_hover_text(if self.demo {
                            "Jira is not available in the demo workspace."
                        } else {
                            "A Jira sync is already running."
                        })
                        .clicked()
                        {
                            sync_now = true;
                        }
                        let (watch_btn, watch_tip) = if watch_on {
                            ("Stop watching", "Stop checking Jira for ticket status changes.")
                        } else if auto_launch {
                            ("Watch Jira", "Check Jira about every minute. Tickets that move to a trigger status start Factory work. Change this in Governance.")
                        } else {
                            ("Watch Jira", "Check Jira about every minute. Tickets that move to a trigger status become drafts for you to review. Change this in Governance.")
                        };
                        if action_pill(ui, watch_btn, colors.green, watch_on, true)
                            .on_hover_text(watch_tip)
                            .clicked()
                        {
                            toggle_watch = true;
                        }
                    });
                });

                if let Some(err) = &self.factory.jira_board_error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).size(11.5).color(colors.red));
                } else if self.factory.jira_board_tickets.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if self.factory.jira_poll_in_flight {
                            "Fetching your recent Jira tickets via Atlassian MCP…"
                        } else {
                            "Choose Sync Jira to load your recent tickets."
                        })
                        .size(11.5)
                        .color(colors.muted),
                    );
                } else {
                    ui.add_space(8.0);
                    let editing = self.factory.draft.open;
                    let total = self.factory.jira_board_tickets.len();
                    for (ticket, st) in self.factory.jira_board_tickets.iter().take(8) {
                        let existing_intent = self.factory.store.intents.iter().find(|i| {
                            matches!(&i.trigger, crate::factory::intent::TriggerSource::Ticket(k) if k.eq_ignore_ascii_case(&ticket.key))
                        });
                        let st_lower = st.status.to_ascii_lowercase();
                        let st_color = if matches!(
                            st_lower.as_str(),
                            "done" | "closed" | "resolved" | "deployed" | "completed"
                        ) {
                            colors.green
                        } else if st_lower.contains("progress")
                            || st_lower.contains("review")
                            || st_lower.contains("dev")
                        {
                            colors.accent
                        } else {
                            colors.muted
                        };

                        egui::Frame::new()
                            .fill(colors.bg)
                            .stroke(Stroke::new(1.0_f32, colors.border))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if ui
                                        .link(
                                            RichText::new(&ticket.key)
                                                .size(12.0)
                                                .strong()
                                                .color(colors.accent),
                                        )
                                        .on_hover_text("Open ticket in Jira")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        let url =
                                            st.url.as_deref().unwrap_or(&ticket.url).to_owned();
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                                    }
                                    status_pill(
                                        ui,
                                        if st.status.is_empty() {
                                            "Open"
                                        } else {
                                            &st.status
                                        },
                                        st_color,
                                    );
                                    if !st.priority.is_empty() {
                                        status_pill(ui, &st.priority, colors.muted);
                                    }
                                    if let Some(intent) = existing_intent {
                                        status_pill(
                                            ui,
                                            &format!("Factory · {}", intent.status.label()),
                                            colors.green,
                                        );
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        if existing_intent.is_none() {
                                            if action_pill(
                                                ui,
                                                "Start work",
                                                colors.green,
                                                true,
                                                true,
                                            )
                                            .on_hover_text(
                                                "Create an intent from this ticket and start it now, or queue it if every lane is busy.",
                                            )
                                            .clicked()
                                            {
                                                enqueue_ticket =
                                                    Some((ticket.clone(), st.clone(), true));
                                            }
                                            if action_pill(
                                                ui,
                                                "Draft with AI",
                                                colors.accent,
                                                false,
                                                !editing,
                                            )
                                            .on_hover_text(
                                                "Open this ticket in the intent editor and let AI suggest criteria and checks.",
                                            )
                                            .on_disabled_hover_text(
                                                "Finish or close the intent you are editing first.",
                                            )
                                            .clicked()
                                            {
                                                structure_ticket =
                                                    Some((ticket.clone(), st.clone()));
                                            }
                                        }
                                    });
                                });
                                if !st.summary.is_empty() {
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(&st.summary)
                                            .size(11.5)
                                            .color(colors.text),
                                    );
                                }
                            });
                        ui.add_space(4.0);
                    }
                    if total > 8 {
                        ui.label(
                            RichText::new(format!("Showing the 8 most recent of {total} tickets."))
                                .size(10.5)
                                .color(colors.dim),
                        );
                    }
                }
            });

        if toggle_watch {
            self.factory.store.triggers.jira.enabled = !self.factory.store.triggers.jira.enabled;
            self.factory.persist();
            if self.factory.store.triggers.jira.enabled {
                self.trigger_jira_poll_now();
            }
        }
        if sync_now {
            self.trigger_jira_poll_now();
        }
        if let Some((ticket, st, launch_now)) = enqueue_ticket {
            self.enqueue_jira_ticket_in_factory(&ticket, &st, launch_now);
        }
        if let Some((ticket, st)) = structure_ticket
            && !self.factory.draft.open
        {
            let default_autonomy = self.factory.store.policy.default_autonomy;
            let default_budget = self.factory.store.policy.default_run_budget_usd;
            let default_checks = self
                .factory
                .store
                .context_for(&self.prefs.cwd)
                .map(|c| c.default_checks.clone())
                .unwrap_or_default();
            self.factory
                .draft
                .reset(default_autonomy, default_budget, &default_checks);
            self.factory.draft.trigger_ticket = ticket.key.clone();
            self.factory.draft.title = format!("{}: {}", ticket.key, st.summary);
            self.factory.draft.raw_intake = format!(
                "{}: {}\nStatus: {}\nPriority: {}\n\n{}",
                ticket.key, st.summary, st.status, st.priority, st.description
            );
            self.factory.tab = FactoryTab::Queue;
            self.start_intent_structuring();
        }
    }

    fn render_factory_queue(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());

        self.render_factory_jira_board(ui);
        ui.add_space(10.0);

        // Collapsible Intent Studio form
        if self.factory.draft.open {
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.accent.gamma_multiply(0.40)))
                .corner_radius(11)
                .inner_margin(egui::Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Intent editor")
                                .size(14.0)
                                .strong()
                                .color(colors.text),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if action_pill(ui, "Close", colors.muted, false, true).clicked() {
                                self.factory.draft.open = false;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    // Quick AI Intake box: paste a rough prompt, Jira key, or GitHub issue URL
                    let refining_agent = self.factory.draft.refining_agent.clone();
                    let refining = refining_agent.is_some();
                    let live_refiner_status = refining_agent
                        .as_deref()
                        .map(|aid| self.factory_worker_live_status(aid));
                    let mut trigger_refine = false;
                    let mut cancel_refine = false;
                    let mut inspect_refiner: Option<String> = None;
                    egui::Frame::new()
                        .fill(colors.accent.gamma_multiply(0.08))
                        .stroke(Stroke::new(1.0_f32, colors.accent.gamma_multiply(0.30)))
                        .corner_radius(9)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                icons::inline(ui, Icon::Spark, colors.accent);
                                ui.label(
                                    RichText::new("Quick Intake · Rough prompt or Jira / GitHub ticket")
                                        .size(12.0)
                                        .strong()
                                        .color(colors.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if refining {
                                        if action_pill(ui, "Cancel", colors.red, false, true)
                                            .clicked()
                                        {
                                            cancel_refine = true;
                                        }
                                        if let Some(aid) = &refining_agent
                                            && self.owns_factory_worker(
                                                aid,
                                                &agents::FactoryWorkerOwner::Refiner,
                                            )
                                            && action_pill(ui, "Inspect worker", colors.blue, false, true)
                                                .clicked()
                                        {
                                            inspect_refiner = Some(aid.clone());
                                        }
                                        ui.spinner();
                                        ui.label(
                                            RichText::new(
                                                live_refiner_status
                                                    .as_deref()
                                                    .unwrap_or("Structuring…"),
                                            )
                                            .size(11.5)
                                            .color(colors.accent),
                                        );
                                    } else if action_pill(
                                        ui,
                                        "✦ Structure with AI",
                                        colors.accent,
                                        true,
                                        true,
                                    )
                                    .on_hover_text(
                                        "Inspects the repo & referenced ticket in read-only mode to populate title, objective, constraints, acceptance criteria, frozen checks, and holdout scenarios.",
                                    )
                                    .clicked()
                                    {
                                        trigger_refine = true;
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            factory_input(
                                ui,
                                &mut self.factory.draft.raw_intake,
                                "Paste a rough idea, Jira key (e.g. ALTM-15402), GitHub issue URL, or full ticket text, then click \"✦ Structure with AI\"…",
                                true,
                            );
                        });
                    if trigger_refine {
                        self.start_intent_structuring();
                    } else if cancel_refine {
                        self.cancel_intent_structuring();
                    } else if let Some(aid) = inspect_refiner {
                        self.open_factory_inspector(agents::FactoryWorkerOwner::Refiner, aid);
                    }
                    ui.add_space(10.0);

                    ui.label(RichText::new("Title").size(11.5).color(colors.muted));
                    factory_input(
                        ui,
                        &mut self.factory.draft.title,
                        "e.g., Add rate limiting to webhook ingress",
                        false,
                    );
                    ui.add_space(6.0);

                    ui.label(RichText::new("Machine-readable Objective").size(11.5).color(colors.muted));
                    factory_input(
                        ui,
                        &mut self.factory.draft.objective,
                        "Describe the desired behavior, inputs/outputs, edge cases, and rationale…",
                        true,
                    );
                    ui.add_space(6.0);

                    ui.horizontal_top(|ui| {
                        let half = ((ui.available_width() - 8.0) / 2.0).max(120.0);
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            ui.label(RichText::new("Constraints").size(11.5).color(colors.muted));
                            factory_input(
                                ui,
                                &mut self.factory.draft.constraints,
                                "Invariants, compatibility, performance limits…",
                                false,
                            );
                        });
                        ui.vertical(|ui| {
                            ui.set_width(half);
                            ui.label(RichText::new("Non-goals").size(11.5).color(colors.muted));
                            factory_input(
                                ui,
                                &mut self.factory.draft.non_goals,
                                "Explicit out-of-scope items…",
                                false,
                            );
                        });
                    });
                    ui.add_space(8.0);

                    // Blueprint selector
                    ui.label(RichText::new("SDLC Blueprint").size(11.5).color(colors.muted));
                    let bps = self.factory.store.blueprints.clone();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        for bp in &bps {
                            let active = self.factory.draft.blueprint_id == bp.id;
                            if action_pill(ui, &bp.name, colors.accent, active, true).clicked() {
                                self.factory.draft.blueprint_id = bp.id.clone();
                                self.factory.draft.risk_tier = bp.default_risk;
                                self.factory.draft.autonomy = bp.default_autonomy;
                            }
                        }
                    });
                    if let Some(bp) = bps.iter().find(|b| b.id == self.factory.draft.blueprint_id) {
                        let seq: Vec<&str> = bp.capabilities.iter().map(|c| c.label()).collect();
                        ui.label(
                            RichText::new(format!("Flow: {}", seq.join(" → ")))
                                .size(11.0)
                                .color(colors.muted),
                        );
                    }
                    ui.add_space(8.0);

                    // Risk + Autonomy + Budget row
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Risk:").size(11.5).color(colors.muted));
                        for tier in RiskTier::ALL {
                            let active = self.factory.draft.risk_tier == tier;
                            let hue = risk_color(tier, colors);
                            if action_pill(ui, tier.label(), hue, active, true).clicked() {
                                self.factory.draft.risk_tier = tier;
                            }
                        }
                        ui.add_space(10.0);
                        ui.label(RichText::new("Autonomy:").size(11.5).color(colors.muted));
                        for mode in AutonomyMode::ALL {
                            let active = self.factory.draft.autonomy == mode;
                            if action_pill(ui, mode.label(), colors.accent, active, true)
                                .on_hover_text(mode.summary())
                                .clicked()
                            {
                                self.factory.draft.autonomy = mode;
                            }
                        }
                    });
                    ui.add_space(8.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Budget cap ($):").size(11.5).color(colors.muted));
                        ui.allocate_ui(Vec2::new(84.0, 28.0), |ui| {
                            factory_input(ui, &mut self.factory.draft.budget_usd, "8.00", false);
                        });
                        ui.add_space(10.0);
                        ui.label(RichText::new("Ticket / Trigger:").size(11.5).color(colors.muted));
                        ui.allocate_ui(Vec2::new(180.0, 28.0), |ui| {
                            factory_input(
                                ui,
                                &mut self.factory.draft.trigger_ticket,
                                "e.g., ALTM-15402 or GitHub URL",
                                false,
                            );
                        });
                        ui.add_space(10.0);
                        ui.checkbox(&mut self.factory.draft.open_pr, "Push verified commit for manual PR review")
                            .on_hover_text("Release asks before pushing the exact verified commit. Open the PR and enable Auto-fix separately after checking the remote SHA.");
                    });
                    ui.add_space(8.0);

                    ui.label(
                        RichText::new("Acceptance Criteria (one per line)")
                            .size(11.5)
                            .color(colors.muted),
                    );
                    factory_input(
                        ui,
                        &mut self.factory.draft.criteria_lines,
                        "All rate-limit responses return HTTP 429 with Retry-After header",
                        true,
                    );
                    ui.add_space(6.0);

                    ui.label(
                        RichText::new("Frozen Executable Checks (shell commands run deterministically in Evaluate)")
                            .size(11.5)
                            .color(colors.muted),
                    );
                    factory_input(
                        ui,
                        &mut self.factory.draft.checks_lines,
                        "cargo test --offline\ncargo clippy --all-targets -- -D warnings",
                        true,
                    );
                    ui.add_space(6.0);

                    ui.label(
                        RichText::new("Holdout Scenarios (hidden from Build agent; checked only by Evaluate)")
                            .size(11.5)
                            .color(colors.muted),
                    );
                    factory_input(
                        ui,
                        &mut self.factory.draft.holdout_lines,
                        "Verify concurrent burst of 50 requests does not leak memory or drop audit events",
                        true,
                    );

                    if let Some(err) = &self.factory.draft.error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(11.5).color(colors.red));
                    }

                    if let Some(src) = &self.factory.draft.source_session {
                        let repo_display = self
                            .factory
                            .draft
                            .target_repo
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| self.prefs.cwd.display().to_string());
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            status_pill(ui, "From session", colors.blue);
                            ui.label(
                                RichText::new(format!("Target repo: {repo_display}"))
                                    .size(11.0)
                                    .color(colors.muted),
                            );
                            ui.checkbox(
                                &mut self.factory.draft.archive_source_session,
                                "Archive original session when submitted",
                            );
                        });
                        let _ = src;
                    }
                    ui.add_space(10.0);
                    let refining = self.factory.draft.refining_agent.is_some();
                    let busy_tip = "Wait for AI drafting to finish, or cancel it, before submitting.";
                    ui.horizontal(|ui| {
                        if action_pill(ui, "Start now", colors.green, true, !refining)
                            .on_hover_text("Create the intent and start it now. If every lane is busy it waits in the queue.")
                            .on_disabled_hover_text(busy_tip)
                            .clicked()
                        {
                            self.factory.notice = None;
                            let error_before = self.factory.error.clone();
                            match self.submit_factory_intent(true) {
                                Ok(id) => {
                                    self.factory.tab = FactoryTab::Floor;
                                    if self.factory.error == error_before {
                                        let status = self
                                            .factory
                                            .store
                                            .intents
                                            .iter()
                                            .find(|i| i.id == id)
                                            .map(|i| i.status);
                                        if let Some(msg) = board::launch_outcome(status) {
                                            self.factory.notice = Some(msg.into());
                                        }
                                    }
                                }
                                Err(e) => self.factory.draft.error = Some(e),
                            }
                        }
                        if action_pill(ui, "Add to queue", colors.accent, false, !refining)
                            .on_hover_text("Create the intent. It starts automatically when a lane is free.")
                            .on_disabled_hover_text(busy_tip)
                            .clicked()
                        {
                            match self.submit_factory_intent(false) {
                                Ok(_) => {
                                    self.factory.notice =
                                        Some("Intent queued for next available lane.".into());
                                }
                                Err(e) => self.factory.draft.error = Some(e),
                            }
                        }
                    });
                });
            ui.add_space(12.0);
        }

        // Filter row
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for f in QueueFilter::ALL {
                let active = self.factory.filter == f;
                // The Queued filter also lists drafts; say so.
                let label = if f == QueueFilter::Queued {
                    "Drafts & queued"
                } else {
                    f.label()
                };
                if action_pill(ui, label, colors.accent, active, true).clicked() {
                    self.factory.filter = f;
                }
            }
            ui.allocate_ui(Vec2::new(220.0, 28.0), |ui| {
                factory_input(ui, &mut self.factory.search, "Filter intents…", false);
            });
        });
        ui.add_space(10.0);

        let query = self.factory.search.trim().to_ascii_lowercase();
        let intents: Vec<_> = self
            .factory
            .store
            .intents
            .iter()
            .filter(|i| {
                let status_ok = match self.factory.filter {
                    QueueFilter::All => true,
                    QueueFilter::NeedsHuman => i.status == IntentStatus::NeedsHuman,
                    QueueFilter::Running => i.status == IntentStatus::Running,
                    QueueFilter::Queued => {
                        matches!(i.status, IntentStatus::Queued | IntentStatus::Draft)
                    }
                    QueueFilter::Shipped => i.status == IntentStatus::Shipped,
                    QueueFilter::Failed => {
                        matches!(i.status, IntentStatus::Failed | IntentStatus::Cancelled)
                    }
                };
                status_ok
                    && (query.is_empty()
                        || i.title.to_ascii_lowercase().contains(&query)
                        || i.objective.to_ascii_lowercase().contains(&query))
            })
            .cloned()
            .collect();

        if intents.is_empty() {
            ui.label(
                RichText::new(if self.factory.store.intents.is_empty() {
                    "No intents yet. Choose New intent to describe work for the Factory."
                } else {
                    "No intents match this filter."
                })
                .size(12.0)
                .color(colors.muted),
            );
            self.render_factory_confirm(ui.ctx());
            return;
        }

        let mut launch_id = None;
        let mut delete_id = None;
        let mut inspect_run = None;

        for intent in intents {
            let admitted = self.factory.admissions.contains_key(&intent.id);
            let run_exists = intent
                .active_run_id
                .as_ref()
                .is_some_and(|rid| self.factory.store.runs.iter().any(|r| &r.id == rid));
            let st_col = match intent.status {
                IntentStatus::Running => colors.accent,
                IntentStatus::NeedsHuman => colors.amber,
                IntentStatus::Shipped => colors.green,
                IntentStatus::Failed => colors.red,
                IntentStatus::Draft | IntentStatus::Queued | IntentStatus::Cancelled => {
                    colors.muted
                }
            };
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.border))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        status_pill(ui, intent.status.label(), st_col);
                        ui.label(
                            RichText::new(&intent.title)
                                .size(13.0)
                                .strong()
                                .color(colors.text),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_action(
                                ui,
                                Icon::Trash,
                                "Remove intent",
                                if board::intent_removable(&intent) {
                                    "Remove this intent from the queue. You will be asked to confirm."
                                } else {
                                    "Cancel this intent's run on the Factory floor before removing it."
                                },
                                board::intent_removable(&intent),
                            )
                            .clicked()
                            {
                                delete_id = Some((intent.id.clone(), intent.title.clone()));
                            }
                            if let Some(rid) = &intent.active_run_id
                                && run_exists
                                && action_pill(ui, "Show run", colors.blue, false, true)
                                    .on_hover_text("Open this intent's run on the Factory floor.")
                                    .clicked()
                            {
                                inspect_run = Some(rid.clone());
                            }
                            match board::intent_action(&intent, admitted) {
                                IntentAction::Launch | IntentAction::Retry => {
                                    let retry = board::intent_action(&intent, admitted) == IntentAction::Retry;
                                    if action_pill(ui, if retry { "Run again" } else { "Launch" }, colors.green, true, true)
                                        .on_hover_text("Start this intent now, or queue it if every lane is busy.")
                                        .clicked()
                                    {
                                        launch_id = Some(intent.id.clone());
                                    }
                                }
                                IntentAction::WaitingForLane => {
                                    ui.label(
                                        RichText::new("Starts when a lane is free")
                                            .size(11.0)
                                            .color(colors.muted),
                                    );
                                }
                                IntentAction::None => {}
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&intent.objective).size(12.0).color(colors.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Blueprint: {} · Risk: {} · Autonomy: {} · Budget: ${:.2} · Trigger: {} · Criteria: {}",
                            intent.blueprint_id,
                            intent.risk_tier.label(),
                            intent.autonomy.label(),
                            intent.budget_usd,
                            intent.trigger.label(),
                            intent.acceptance_criteria.len()
                        ))
                        .size(10.5)
                        .color(colors.dim),
                    );
                });
            ui.add_space(6.0);
        }

        if let Some(id) = launch_id {
            let error_before = self.factory.error.clone();
            self.launch_factory_intent_from_ui(&id);
            if self.factory.error == error_before {
                self.factory.tab = FactoryTab::Floor;
            }
        }
        if let Some(rid) = inspect_run {
            self.factory.selected_run = Some(rid);
            self.factory.tab = FactoryTab::Floor;
        }
        if let Some((id, title)) = delete_id {
            request_confirm(ui.ctx(), FactoryConfirm::RemoveIntent { id, title });
        }
        self.render_factory_confirm(ui.ctx());
    }

    fn factory_context_repo(&self) -> PathBuf {
        self.factory
            .draft
            .target_repo
            .as_ref()
            .unwrap_or(&self.prefs.cwd)
            .clone()
    }

    fn render_factory_context(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let cwd = self.factory_context_repo();
        let now = crate::factory::now_secs();
        let mut changed = false;

        let io_blocked = self.factory_file_io_blocked();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Shared context")
                    .size(13.5)
                    .strong()
                    .color(colors.text),
            );
            ui.label(
                RichText::new(cwd.display().to_string())
                    .size(11.0)
                    .monospace()
                    .color(colors.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_pill(ui, "Load from repo…", colors.muted, false, io_blocked.is_none())
                    .on_hover_text("Replace this context and add custom blueprints from .pui/factory/ in this repository.")
                    .on_disabled_hover_text(io_blocked.unwrap_or_default())
                    .clicked()
                {
                    request_confirm(ui.ctx(), FactoryConfirm::LoadRepository(cwd.clone()));
                }
                if action_pill(ui, "Save to repo", colors.blue, false, io_blocked.is_none())
                    .on_hover_text("Write this context and your custom blueprints to .pui/factory/ so they can be committed.")
                    .on_disabled_hover_text(io_blocked.unwrap_or_default())
                    .clicked()
                {
                    changed |= self.save_factory_context_to_repo(&cwd, now);
                }
                let has_context = self
                    .factory
                    .store
                    .context_for(&cwd)
                    .is_some_and(|c| !c.architecture.trim().is_empty() || !c.default_checks.is_empty());
                let scan_label = if has_context { "Rescan repository…" } else { "Scan repository" };
                if action_pill(ui, scan_label, colors.green, true, io_blocked.is_none())
                    .on_disabled_hover_text(io_blocked.unwrap_or_default())
                    .on_hover_text("Detect an architecture summary and default checks from this repository's files. Replaces the architecture text below.")
                    .clicked()
                {
                    if has_context {
                        request_confirm(ui.ctx(), FactoryConfirm::ScanRepository(cwd.clone()));
                    } else {
                        self.scan_factory_repository(&cwd, now);
                    }
                }
            });
        });

        ui.add_space(10.0);

        // Rich WYSIWYG Markdown Editors for Architecture & Policies
        {
            let mut arch_mode = self.factory.arch_editor_mode;
            let mut pol_mode = self.factory.policies_editor_mode;
            let pack = self.factory.store.context_for_mut(&cwd);
            if wysiwyg_markdown_editor(
                ui,
                ("factory-arch-editor", &cwd),
                "Architecture & Repository Topology",
                "Describe key modules, data flow, runtime boundaries, and invariants…",
                &mut pack.architecture,
                &mut arch_mode,
            ) {
                changed = true;
            }
            ui.add_space(10.0);
            if wysiwyg_markdown_editor(
                ui,
                ("factory-policies-editor", &cwd),
                "Engineering Policies & Coding Standards",
                "Add team conventions, banned patterns, security rules, and testing requirements…",
                &mut pack.policies,
                &mut pol_mode,
            ) {
                changed = true;
            }
            self.factory.arch_editor_mode = arch_mode;
            self.factory.policies_editor_mode = pol_mode;
        }

        ui.add_space(12.0);

        // Decision Log (ADRs)
        ui.label(
            RichText::new("Architecture decisions")
                .size(12.5)
                .strong()
                .color(colors.text),
        );
        ui.add_space(4.0);
        let decisions = self
            .factory
            .store
            .context_for(&cwd)
            .map(|c| c.decisions.clone())
            .unwrap_or_default();
        for adr in decisions.iter().rev().take(12) {
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        status_pill(ui, &adr.id, colors.accent);
                        ui.label(
                            RichText::new(&adr.title)
                                .size(12.0)
                                .strong()
                                .color(colors.text),
                        );
                    });
                    ui.label(RichText::new(&adr.rationale).size(11.5).color(colors.muted));
                });
            ui.add_space(4.0);
        }
        ui.horizontal_wrapped(|ui| {
            ui.allocate_ui(Vec2::new(220.0, 28.0), |ui| {
                factory_input(
                    ui,
                    &mut self.factory.adr_draft.title,
                    "Decision title…",
                    false,
                );
            });
            ui.allocate_ui(Vec2::new(320.0, 28.0), |ui| {
                factory_input(
                    ui,
                    &mut self.factory.adr_draft.rationale,
                    "Why, and what it trades off…",
                    false,
                );
            });
            let has_title = !self.factory.adr_draft.title.trim().is_empty();
            if action_pill(ui, "Add decision", colors.accent, true, has_title)
                .on_hover_text(
                    "Record this decision. Factory workers receive recent decisions as context.",
                )
                .on_disabled_hover_text("Enter a decision title first.")
                .clicked()
            {
                let t = self.factory.adr_draft.title.trim().to_owned();
                let r = self.factory.adr_draft.rationale.trim().to_owned();
                self.factory
                    .store
                    .context_for_mut(&cwd)
                    .add_decision(t, r, None, now);
                self.factory.adr_draft = AdrDraft::default();
                changed = true;
            }
        });

        ui.add_space(12.0);

        // Service Ownership Registry
        ui.label(
            RichText::new("Service owners")
                .size(12.5)
                .strong()
                .color(colors.text),
        );
        ui.add_space(4.0);
        let services = self
            .factory
            .store
            .context_for(&cwd)
            .map(|c| c.services.clone())
            .unwrap_or_default();
        for svc in &services {
            ui.label(
                RichText::new(format!(
                    "• {} ({}) — Owner: {}{}",
                    svc.name,
                    svc.path_prefix,
                    svc.owner,
                    if svc.runbook.is_empty() {
                        String::new()
                    } else {
                        format!(" · Runbook: {}", svc.runbook)
                    }
                ))
                .size(11.5)
                .color(colors.text),
            );
        }
        ui.horizontal_wrapped(|ui| {
            ui.allocate_ui(Vec2::new(140.0, 28.0), |ui| {
                factory_input(
                    ui,
                    &mut self.factory.service_draft.name,
                    "Service name",
                    false,
                );
            });
            ui.allocate_ui(Vec2::new(140.0, 28.0), |ui| {
                factory_input(
                    ui,
                    &mut self.factory.service_draft.owner,
                    "Owner / team",
                    false,
                );
            });
            ui.allocate_ui(Vec2::new(150.0, 28.0), |ui| {
                factory_input(
                    ui,
                    &mut self.factory.service_draft.path_prefix,
                    "Path prefix (e.g. src/api/)",
                    false,
                );
            });
            let has_name = !self.factory.service_draft.name.trim().is_empty();
            if action_pill(ui, "Add service", colors.blue, false, has_name)
                .on_disabled_hover_text("Enter a service name first.")
                .clicked()
            {
                let entry = ServiceEntry {
                    name: self.factory.service_draft.name.trim().to_owned(),
                    owner: self.factory.service_draft.owner.trim().to_owned(),
                    path_prefix: self.factory.service_draft.path_prefix.trim().to_owned(),
                    runbook: self.factory.service_draft.runbook.trim().to_owned(),
                };
                self.factory
                    .store
                    .context_for_mut(&cwd)
                    .services
                    .push(entry);
                self.factory.service_draft = ServiceDraft::default();
                changed = true;
            }
        });

        ui.add_space(14.0);

        // 8 Reusable Capability Recipes
        ui.label(
            RichText::new("Stage instructions")
                .size(12.5)
                .strong()
                .color(colors.text),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for cap in Capability::ALL {
                let sel = self.factory.selected_capability == cap;
                if action_pill(ui, cap.label(), cap_color(cap, colors), sel, true).clicked() {
                    self.factory.selected_capability = cap;
                }
            }
        });
        ui.add_space(6.0);
        let cap = self.factory.selected_capability;
        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(cap.label())
                            .size(13.0)
                            .strong()
                            .color(cap_color(cap, colors)),
                    );
                    status_pill(
                        ui,
                        if cap.default_access() == "worktree" {
                            "Writes in a worktree"
                        } else {
                            "Read-only"
                        },
                        colors.muted,
                    );
                });
                ui.label(
                    RichText::new(cap.description())
                        .size(11.5)
                        .color(colors.muted),
                );
                ui.add_space(6.0);
                let recipe = self
                    .factory
                    .store
                    .context_for_mut(&cwd)
                    .capability_recipes
                    .entry(cap)
                    .or_default();
                let before_inst = recipe.instructions.clone();
                ui.label(
                    RichText::new("Added to every worker prompt for this stage:")
                        .size(11.0)
                        .color(colors.muted),
                );
                factory_input(
                    ui,
                    &mut recipe.instructions,
                    "Add domain rules, check conventions, or architectural checklists…",
                    true,
                );
                if recipe.instructions != before_inst {
                    changed = true;
                }
                ui.add_space(6.0);
                let mut model_str = recipe.model_override.clone().unwrap_or_default();
                let before_model = model_str.clone();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Required provider/model (optional):")
                            .size(11.0)
                            .color(colors.muted),
                    )
                    .on_hover_text("If set, this stage only runs when the source chat uses this exact provider/model. Pui never switches models for you.");
                    ui.allocate_ui(Vec2::new(260.0, 28.0), |ui| {
                        factory_input(
                            ui,
                            &mut model_str,
                            "e.g., anthropic/claude-sonnet-4-5",
                            false,
                        );
                    });
                });
                if model_str != before_model {
                    recipe.model_override =
                        (!model_str.trim().is_empty()).then(|| model_str.trim().to_owned());
                    changed = true;
                }
            });

        ui.add_space(16.0);

        // Visual Blueprint Editor & Custom Capability Sequences
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Blueprints")
                    .size(13.0)
                    .strong()
                    .color(colors.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_pill(
                    ui,
                    "New blueprint",
                    colors.accent,
                    true,
                    !self.factory.blueprint_draft.open,
                )
                .on_hover_text("Create a custom sequence of stages.")
                .on_disabled_hover_text("Save or close the blueprint you are editing first.")
                .clicked()
                {
                    let default_autonomy = self.factory.store.policy.default_autonomy;
                    self.factory.blueprint_draft.new_blank(default_autonomy);
                }
            });
        });
        ui.add_space(6.0);

        if self.factory.blueprint_draft.open {
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.accent.gamma_multiply(0.45)))
                .corner_radius(11)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let heading = if self.factory.blueprint_draft.editing_id.is_some() {
                            "Edit blueprint"
                        } else {
                            "New blueprint"
                        };
                        ui.label(
                            RichText::new(heading)
                                .size(13.0)
                                .strong()
                                .color(colors.text),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if action_pill(ui, "Close", colors.muted, false, true).clicked() {
                                self.factory.blueprint_draft.open = false;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    ui.label(
                        RichText::new("Blueprint name")
                            .size(11.5)
                            .color(colors.muted),
                    );
                    factory_input(
                        ui,
                        &mut self.factory.blueprint_draft.name,
                        "e.g., Fast Hotfix & Canary Check",
                        false,
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new("Description").size(11.5).color(colors.muted));
                    factory_input(
                        ui,
                        &mut self.factory.blueprint_draft.description,
                        "When should engineers or triggers use this blueprint?",
                        false,
                    );
                    ui.add_space(8.0);

                    // Capability palette to append stages
                    ui.label(
                        RichText::new("Add a stage to the end:")
                            .size(11.5)
                            .color(colors.muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        let can_add = self.factory.blueprint_draft.capabilities.len() < 12;
                        for cap in Capability::ALL {
                            if action_pill(
                                ui,
                                &format!("+ {}", cap.label()),
                                cap_color(cap, colors),
                                false,
                                can_add,
                            )
                            .clicked()
                            {
                                self.factory.blueprint_draft.capabilities.push(cap);
                            }
                        }
                    });
                    ui.add_space(8.0);

                    // Ordered pipeline strip with reorder ← / → and remove ×
                    ui.label(
                        RichText::new(format!(
                            "Ordered Pipeline Sequence ({} stage{}):",
                            self.factory.blueprint_draft.capabilities.len(),
                            if self.factory.blueprint_draft.capabilities.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        ))
                        .size(11.5)
                        .strong()
                        .color(colors.text),
                    );
                    ui.add_space(4.0);
                    let mut move_left: Option<usize> = None;
                    let mut move_right: Option<usize> = None;
                    let mut remove_step: Option<usize> = None;
                    let len = self.factory.blueprint_draft.capabilities.len();
                    if len == 0 {
                        ui.label(
                            RichText::new(
                                "No stages yet — click capabilities above to build a pipeline.",
                            )
                            .size(11.5)
                            .color(colors.amber),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                            for (idx, cap) in
                                self.factory.blueprint_draft.capabilities.iter().enumerate()
                            {
                                let hue = cap_color(*cap, colors);
                                egui::Frame::new()
                                    .fill(hue.gamma_multiply(0.14))
                                    .stroke(Stroke::new(1.0_f32, hue.gamma_multiply(0.38)))
                                    .corner_radius(8)
                                    .inner_margin(egui::Margin::symmetric(8, 4))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}. {}",
                                                    idx + 1,
                                                    cap.label()
                                                ))
                                                .size(11.5)
                                                .strong()
                                                .color(hue),
                                            );
                                            let step = format!("{} stage {}", cap.label(), idx + 1);
                                            if icon_action(
                                                ui,
                                                Icon::ArrowLeft,
                                                &format!("Move {step} earlier"),
                                                "",
                                                idx > 0,
                                            )
                                            .clicked()
                                            {
                                                move_left = Some(idx);
                                            }
                                            if icon_action(
                                                ui,
                                                Icon::ArrowRight,
                                                &format!("Move {step} later"),
                                                "",
                                                idx + 1 < len,
                                            )
                                            .clicked()
                                            {
                                                move_right = Some(idx);
                                            }
                                            if icon_action(
                                                ui,
                                                Icon::Close,
                                                &format!("Remove {step}"),
                                                "",
                                                true,
                                            )
                                            .clicked()
                                            {
                                                remove_step = Some(idx);
                                            }
                                        });
                                    });
                            }
                        });
                    }
                    if let Some(i) = move_left.filter(|i| *i > 0) {
                        self.factory.blueprint_draft.capabilities.swap(i - 1, i);
                    } else if let Some(i) = move_right.filter(|i| i + 1 < len) {
                        self.factory.blueprint_draft.capabilities.swap(i, i + 1);
                    } else if let Some(i) = remove_step {
                        self.factory.blueprint_draft.capabilities.remove(i);
                    }

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Default risk:")
                                .size(11.5)
                                .color(colors.muted),
                        );
                        for tier in RiskTier::ALL {
                            let active = self.factory.blueprint_draft.default_risk == tier;
                            if action_pill(ui, tier.label(), risk_color(tier, colors), active, true).clicked() {
                                self.factory.blueprint_draft.default_risk = tier;
                            }
                        }
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("Default autonomy:")
                                .size(11.5)
                                .color(colors.muted),
                        );
                        for mode in AutonomyMode::ALL {
                            let active = self.factory.blueprint_draft.default_autonomy == mode;
                            if action_pill(ui, mode.label(), colors.accent, active, true).clicked()
                            {
                                self.factory.blueprint_draft.default_autonomy = mode;
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Default frozen checks (optional, one command per line)")
                            .size(11.5)
                            .color(colors.muted),
                    );
                    factory_input(
                        ui,
                        &mut self.factory.blueprint_draft.default_checks_lines,
                        "cargo test --offline",
                        true,
                    );

                    if let Some(err) = &self.factory.blueprint_draft.error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).size(11.5).color(colors.red));
                    }

                    ui.add_space(8.0);
                    let mut save_mode: Option<bool> = None; // false = local, true = local + repo
                    ui.horizontal_wrapped(|ui| {
                        if action_pill(ui, "Save blueprint", colors.green, true, true)
                            .on_hover_text("Save on this Mac.")
                            .clicked()
                        {
                            save_mode = Some(false);
                        }
                        if action_pill(ui, "Save and write to repo", colors.blue, false, io_blocked.is_none())
                            .on_hover_text("Save, then write all custom blueprints to .pui/factory/blueprints.json.")
                            .on_disabled_hover_text(io_blocked.unwrap_or_default())
                            .clicked()
                        {
                            save_mode = Some(true);
                        }
                    });
                    if let Some(sync_repo) = save_mode {
                        let checks: Vec<String> = self
                            .factory
                            .blueprint_draft
                            .default_checks_lines
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(str::to_owned)
                            .collect();
                        let edit_id = self.factory.blueprint_draft.editing_id.clone();
                        let name = self.factory.blueprint_draft.name.clone();
                        let desc = self.factory.blueprint_draft.description.clone();
                        let caps = self.factory.blueprint_draft.capabilities.clone();
                        let risk = self.factory.blueprint_draft.default_risk;
                        let auto = self.factory.blueprint_draft.default_autonomy;
                        match self.factory.store.upsert_custom_blueprint(
                            edit_id.as_deref(),
                            crate::factory::intent::Blueprint {
                                id: String::new(),
                                name,
                                description: desc,
                                capabilities: caps,
                                default_risk: risk,
                                default_autonomy: auto,
                                default_checks: checks,
                                builtin: false,
                            },
                        ) {
                            Ok(id) => {
                                self.factory.blueprint_draft.open = false;
                                self.factory.blueprint_draft.error = None;
                                changed = true;
                                if sync_repo {
                                    match self.factory.store.save_blueprints_to_repo(&cwd) {
                                        Ok(path) => {
                                            self.factory.notice = Some(format!(
                                                "Saved blueprint `{id}` and wrote it to {}.",
                                                path.display()
                                            ));
                                        }
                                        Err(e) => {
                                            self.factory.error = Some(format!(
                                                "Saved blueprint `{id}` on this Mac, but could not write it to the repository: {e}"
                                            ))
                                        }
                                    }
                                } else {
                                    self.factory.notice =
                                        Some(format!("Saved blueprint `{id}`."));
                                }
                            }
                            Err(e) => self.factory.blueprint_draft.error = Some(e),
                        }
                    }
                });
            ui.add_space(10.0);
        }

        // Blueprint catalog cards
        let all_bps = self.factory.store.blueprints.clone();
        let mut edit_bp = None;
        let mut dup_bp = None;
        let mut del_bp = None;
        for bp in &all_bps {
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.border))
                .corner_radius(9)
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&bp.name)
                                .size(12.5)
                                .strong()
                                .color(colors.text),
                        );
                        status_pill(
                            ui,
                            if bp.builtin { "Built-in" } else { "Custom" },
                            if bp.builtin {
                                colors.muted
                            } else {
                                colors.green
                            },
                        );
                        status_pill(ui, bp.default_risk.label(), colors.amber);
                        status_pill(ui, bp.default_autonomy.label(), colors.accent);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let editing = self.factory.blueprint_draft.open;
                            let busy = "Save or close the blueprint you are editing first.";
                            if !bp.builtin
                                && icon_action(
                                    ui,
                                    Icon::Trash,
                                    &format!("Delete {}", bp.name),
                                    "Delete this custom blueprint. You will be asked to confirm.",
                                    true,
                                )
                                .clicked()
                            {
                                del_bp = Some((bp.id.clone(), bp.name.clone()));
                            }
                            if !bp.builtin
                                && icon_action(
                                    ui,
                                    Icon::Edit,
                                    &format!("Edit {}", bp.name),
                                    if editing { busy } else { "" },
                                    !editing,
                                )
                                .clicked()
                            {
                                edit_bp = Some(bp.clone());
                            }
                            if icon_action(
                                ui,
                                Icon::Copy,
                                &format!("Duplicate {}", bp.name),
                                if editing {
                                    busy
                                } else {
                                    "Start a new custom blueprint from this one."
                                },
                                !editing,
                            )
                            .clicked()
                            {
                                dup_bp = Some(bp.clone());
                            }
                        });
                    });
                    if !bp.description.is_empty() {
                        ui.label(
                            RichText::new(&bp.description)
                                .size(11.5)
                                .color(colors.muted),
                        );
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                        for (idx, cap) in bp.capabilities.iter().enumerate() {
                            if idx > 0 {
                                ui.label(RichText::new("→").size(10.5).color(colors.dim));
                            }
                            status_pill(ui, cap.label(), cap_color(*cap, colors));
                        }
                    });
                });
            ui.add_space(6.0);
        }
        if let Some(bp) = edit_bp {
            self.factory.blueprint_draft.load_existing(&bp, false);
        } else if let Some(bp) = dup_bp {
            self.factory.blueprint_draft.load_existing(&bp, true);
        } else if let Some((id, name)) = del_bp {
            request_confirm(ui.ctx(), FactoryConfirm::DeleteBlueprint { id, name });
        }

        if changed {
            self.factory.persist();
        }
        self.render_factory_confirm(ui.ctx());
    }

    fn render_factory_governance(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let mut changed = false;

        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Autonomy and limits")
                        .size(13.5)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Default autonomy:").size(12.0).color(colors.muted));
                    for mode in AutonomyMode::ALL {
                        let active = self.factory.store.policy.default_autonomy == mode;
                        if action_pill(ui, mode.label(), colors.accent, active, true)
                            .on_hover_text(mode.summary())
                            .clicked()
                        {
                            self.factory.store.policy.default_autonomy = mode;
                            changed = true;
                        }
                    }
                });
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Runs at once:").size(12.0).color(colors.muted))
                        .on_hover_text("Runs waiting for your approval keep their lane.");
                    for n in 1..=6usize {
                        let active = self.factory.store.policy.max_concurrent_lanes == n;
                        if action_pill(ui, &n.to_string(), colors.blue, active, true).clicked() {
                            self.factory.store.policy.max_concurrent_lanes = n;
                            changed = true;
                        }
                    }
                });
                ui.add_space(8.0);

                let before_prot = self.factory.store.policy.escalate_on_protected_paths;
                let before_sec = self.factory.store.policy.escalate_on_high_security_finding;
                let before_crit = self.factory.store.policy.require_human_on_critical_risk;
                ui.checkbox(
                    &mut self.factory.store.policy.escalate_on_protected_paths,
                    "Ask for approval before Release when a change touches a protected path",
                );
                ui.checkbox(
                    &mut self.factory.store.policy.escalate_on_high_security_finding,
                    "Ask for approval before Release when a High or Critical security finding is open",
                );
                ui.checkbox(
                    &mut self.factory.store.policy.require_human_on_critical_risk,
                    "Always require human approval before Build and Release on Critical risk intents",
                );
                if self.factory.store.policy.escalate_on_protected_paths != before_prot
                    || self.factory.store.policy.escalate_on_high_security_finding != before_sec
                    || self.factory.store.policy.require_human_on_critical_risk != before_crit
                {
                    changed = true;
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Default run budget: ${:.2} · Daily limit: ${:.2} · Approval needed above {} files or {} changed lines",
                            self.factory.store.policy.default_run_budget_usd,
                            self.factory.store.policy.daily_budget_usd,
                            self.factory.store.policy.max_files_changed,
                            self.factory.store.policy.max_diff_lines
                        ))
                        .size(11.5)
                        .color(colors.muted),
                    );
                });
            });

        ui.add_space(12.0);

        // Protected Path Globs
        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Protected paths")
                        .size(13.0)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(6.0);
                let mut remove_idx = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for (idx, glob) in self
                        .factory
                        .store
                        .policy
                        .protected_path_globs
                        .iter()
                        .enumerate()
                    {
                        egui::Frame::new()
                            .fill(colors.amber.gamma_multiply(0.12))
                            .stroke(Stroke::new(1.0_f32, colors.amber.gamma_multiply(0.30)))
                            .corner_radius(7)
                            .inner_margin(egui::Margin { left: 8, right: 2, top: 1, bottom: 1 })
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    ui.label(
                                        RichText::new(glob).size(11.5).monospace().color(colors.text),
                                    );
                                    if icon_action(
                                        ui,
                                        Icon::Close,
                                        &format!("Remove protected path {glob}"),
                                        "",
                                        true,
                                    )
                                    .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                });
                            });
                    }
                    if self.factory.store.policy.protected_path_globs.is_empty() {
                        ui.label(
                            RichText::new("No protected paths. Release approval follows the other rules only.")
                                .size(11.5)
                                .color(colors.muted),
                        );
                    }
                });
                if let Some(idx) = remove_idx {
                    self.factory.store.policy.protected_path_globs.remove(idx);
                    changed = true;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.allocate_ui(Vec2::new(260.0, 28.0), |ui| {
                        factory_input(
                            ui,
                            &mut self.factory.new_protected_glob,
                            "e.g., db/migrations/**",
                            false,
                        );
                    });
                    let glob = self.factory.new_protected_glob.trim().to_owned();
                    let duplicate = self.factory.store.policy.protected_path_globs.contains(&glob);
                    if action_pill(ui, "Add path", colors.amber, true, !glob.is_empty() && !duplicate)
                        .on_disabled_hover_text(if duplicate {
                            "This path is already protected."
                        } else {
                            "Enter a path pattern first."
                        })
                        .clicked()
                    {
                        self.factory.store.policy.protected_path_globs.push(glob);
                        self.factory.new_protected_glob.clear();
                        changed = true;
                    }
                });
            });

        ui.add_space(12.0);

        // Per-Capability Permission Matrix
        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Stage permissions")
                        .size(13.0)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(6.0);
                ui.label(RichText::new("Read-only describes the agent. Shell checks and release commands require separate approval and can modify files.").size(11.0).color(colors.muted));
                for cap in Capability::ALL {
                    let scope = PermissionScope::required(cap);
                    let allowed = self.factory.store.policy.allows_stage(cap);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{:<12}", cap.label()))
                                .size(12.0)
                                .strong()
                                .color(cap_color(cap, colors)),
                        );
                        let hue = match scope {
                            PermissionScope::ReadOnly => colors.blue,
                            PermissionScope::WorktreeWrite => colors.green,
                            PermissionScope::ReleaseGated => colors.amber,
                        };
                        if allowed {
                            status_pill(ui, scope.label(), hue);
                        } else {
                            status_pill(ui, "Blocked by policy", colors.red);
                        }
                        ui.label(
                            RichText::new(cap.description())
                                .size(11.0)
                                .color(colors.muted),
                        );
                    });
                    ui.add_space(3.0);
                }
            });

        ui.add_space(12.0);

        // Continuous Execution Triggers (PR/CI Monitors & Scheduled Tasks)
        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Automatic triggers")
                            .size(13.0)
                            .strong()
                            .color(colors.text),
                    );
                    let count = self.factory.store.triggers.active_rule_count();
                    let pill_label = if count > 0 {
                        format!("{count} active")
                    } else {
                        "Off".into()
                    };
                    status_pill(
                        ui,
                        &pill_label,
                        if count > 0 { colors.green } else { colors.muted },
                    );
                });
                ui.label(
                    RichText::new(
                        "Create an intent when a bound pull request fails, Jira tickets change status, or a scheduled task fires. Each event creates at most one intent.",
                    )
                    .size(11.5)
                    .color(colors.muted),
                );
                ui.add_space(8.0);

                // PR / CI failure triggers
                ui.label(
                    RichText::new("Pull requests")
                        .size(12.0)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(4.0);
                let prev_ci = self.factory.store.triggers.pr_ci_failures_enabled;
                let prev_conf = self.factory.store.triggers.pr_merge_conflicts_enabled;
                let prev_rev = self.factory.store.triggers.pr_review_changes_enabled;
                let prev_auto = self.factory.store.triggers.pr_auto_launch;
                ui.checkbox(
                    &mut self.factory.store.triggers.pr_ci_failures_enabled,
                    "Create an intent when a bound pull request has failing checks",
                );
                ui.checkbox(
                    &mut self.factory.store.triggers.pr_merge_conflicts_enabled,
                    "Create an intent when a bound pull request has merge conflicts",
                );
                ui.checkbox(
                    &mut self.factory.store.triggers.pr_review_changes_enabled,
                    "Create an intent when reviewers request changes",
                );
                ui.checkbox(
                    &mut self.factory.store.triggers.pr_auto_launch,
                    "Start work automatically when a lane is free (otherwise save a draft for review)",
                );
                if self.factory.store.triggers.pr_ci_failures_enabled != prev_ci
                    || self.factory.store.triggers.pr_merge_conflicts_enabled != prev_conf
                    || self.factory.store.triggers.pr_review_changes_enabled != prev_rev
                    || self.factory.store.triggers.pr_auto_launch != prev_auto
                {
                    changed = true;
                }
                ui.add_space(6.0);
                let bps = self.factory.store.blueprints.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("PR blueprint:").size(11.5).color(colors.muted));
                    for bp in &bps {
                        let active = self.factory.store.triggers.pr_blueprint_id == bp.id;
                        if action_pill(ui, &bp.name, colors.accent, active, true).clicked() {
                            self.factory.store.triggers.pr_blueprint_id = bp.id.clone();
                            changed = true;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("PR autonomy:").size(11.5).color(colors.muted));
                    for mode in AutonomyMode::ALL {
                        let active = self.factory.store.triggers.pr_autonomy == mode;
                        if action_pill(ui, mode.label(), colors.blue, active, true).clicked() {
                            self.factory.store.triggers.pr_autonomy = mode;
                            changed = true;
                        }
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                // Jira Ticket Status → Software Factory Lifecycle Trigger
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Jira tickets")
                            .size(12.0)
                            .strong()
                            .color(colors.text),
                    );
                    if self.factory.store.triggers.jira.trigger_count > 0 {
                        status_pill(
                            ui,
                            &format!("{} triggered", self.factory.store.triggers.jira.trigger_count),
                            colors.green,
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let poll_label = if self.factory.jira_poll_in_flight {
                            "Syncing Jira…"
                        } else {
                            "Check Jira now"
                        };
                        if action_pill(
                            ui,
                            poll_label,
                            colors.accent,
                            false,
                            !self.factory.jira_poll_in_flight,
                        )
                        .clicked()
                        {
                            self.trigger_jira_poll_now();
                        }
                    });
                });
                ui.add_space(4.0);
                let prev_jira_en = self.factory.store.triggers.jira.enabled;
                let prev_jira_me = self.factory.store.triggers.jira.only_assigned_to_me;
                let prev_jira_auto = self.factory.store.triggers.jira.auto_launch;
                ui.checkbox(
                    &mut self.factory.store.triggers.jira.enabled,
                    "Watch Jira about every minute and create an intent when a ticket moves to a trigger status",
                );
                ui.checkbox(
                    &mut self.factory.store.triggers.jira.only_assigned_to_me,
                    "Only tickets assigned to me",
                );
                ui.checkbox(
                    &mut self.factory.store.triggers.jira.auto_launch,
                    "Start work automatically when a lane is free (otherwise save a draft for review)",
                );
                if self.factory.store.triggers.jira.enabled != prev_jira_en
                    || self.factory.store.triggers.jira.only_assigned_to_me != prev_jira_me
                    || self.factory.store.triggers.jira.auto_launch != prev_jira_auto
                {
                    changed = true;
                    if self.factory.store.triggers.jira.enabled && !prev_jira_en {
                        self.trigger_jira_poll_now();
                    }
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Project key:").size(11.5).color(colors.muted));
                    let prev_proj = self.factory.store.triggers.jira.project_key.clone();
                    ui.allocate_ui(Vec2::new(90.0, 28.0), |ui| {
                        factory_input(
                            ui,
                            &mut self.factory.store.triggers.jira.project_key,
                            "ALTM or *",
                            false,
                        );
                    });
                    if self.factory.store.triggers.jira.project_key != prev_proj {
                        changed = true;
                    }
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Trigger statuses (comma-separated):")
                            .size(11.5)
                            .color(colors.muted),
                    );
                    let prev_st = self.factory.store.triggers.jira.trigger_statuses.clone();
                    ui.allocate_ui(Vec2::new(280.0, 28.0), |ui| {
                        factory_input(
                            ui,
                            &mut self.factory.store.triggers.jira.trigger_statuses,
                            "In Progress, Ready for Dev, In Development",
                            false,
                        );
                    });
                    if self.factory.store.triggers.jira.trigger_statuses != prev_st {
                        changed = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Jira blueprint:").size(11.5).color(colors.muted));
                    for bp in &bps {
                        let active = self.factory.store.triggers.jira.blueprint_id == bp.id;
                        if action_pill(ui, &bp.name, colors.accent, active, true).clicked() {
                            self.factory.store.triggers.jira.blueprint_id = bp.id.clone();
                            changed = true;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Jira autonomy:").size(11.5).color(colors.muted));
                    for mode in AutonomyMode::ALL {
                        let active = self.factory.store.triggers.jira.autonomy == mode;
                        if action_pill(ui, mode.label(), colors.blue, active, true).clicked() {
                            self.factory.store.triggers.jira.autonomy = mode;
                            changed = true;
                        }
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                // Scheduled Tasks & Monitors rules
                ui.label(
                    RichText::new("Scheduled tasks and monitors")
                        .size(12.0)
                        .strong()
                        .color(colors.text),
                );
                ui.add_space(4.0);

                // Quick-bind any existing Scheduled Task or Monitor in Pui
                let live_jobs = self.automation.job_summaries();
                if !live_jobs.is_empty() {
                    ui.label(
                        RichText::new("Create an intent when one of these jobs fires:")
                            .size(11.0)
                            .color(colors.muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        for (jid, jname) in &live_jobs {
                            let already = self
                                .factory
                                .store
                                .triggers
                                .scheduled_rules
                                .iter()
                                .any(|r| r.job_id.as_deref() == Some(jid.as_str()));
                            let label = if already {
                                format!("✓ {jname}")
                            } else {
                                format!("Use \u{201c}{jname}\u{201d}")
                            };
                            if action_pill(ui, &label, colors.green, already, !already)
                                .on_disabled_hover_text("A rule for this job already exists below.")
                                .clicked()
                            {
                                self.factory.store.triggers.scheduled_rules.push(
                                    crate::factory::triggers::ScheduledTriggerRule {
                                        id: format!(
                                            "rule-{}",
                                            &uuid::Uuid::new_v4().to_string()[..6]
                                        ),
                                        enabled: true,
                                        job_id: Some(jid.clone()),
                                        job_name_filter: jname.clone(),
                                        blueprint_id: self.factory.new_trigger_blueprint.clone(),
                                        risk_tier: RiskTier::Medium,
                                        autonomy: self.factory.store.policy.default_autonomy,
                                        auto_launch: false,
                                        budget_usd: self.factory.store.policy.default_run_budget_usd,
                                        trigger_count: 0,
                                        last_triggered_at: None,
                                    },
                                );
                                changed = true;
                            }
                        }
                    });
                    ui.add_space(6.0);
                }

                let mut remove_rule = None;
                for (idx, rule) in self
                    .factory
                    .store
                    .triggers
                    .scheduled_rules
                    .iter_mut()
                    .enumerate()
                {
                    egui::Frame::new()
                        .fill(colors.bg)
                        .stroke(Stroke::new(1.0_f32, colors.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                let prev = rule.enabled;
                                ui.checkbox(&mut rule.enabled, "On")
                                    .on_hover_text("Turn this rule on or off.");
                                if rule.enabled != prev {
                                    changed = true;
                                }
                                let match_desc = if rule.job_id.is_some() {
                                    format!("Job \"{}\"", rule.job_name_filter)
                                } else {
                                    format!("Name contains \"{}\"", rule.job_name_filter)
                                };
                                ui.label(
                                    RichText::new(match_desc)
                                        .size(12.0)
                                        .strong()
                                        .color(colors.text),
                                );
                                status_pill(ui, &rule.blueprint_id, colors.accent);
                                status_pill(ui, rule.autonomy.label(), colors.blue);
                                let prev_al = rule.auto_launch;
                                ui.checkbox(&mut rule.auto_launch, "Start automatically")
                                    .on_hover_text("When off, a fired job creates a draft for you to review.");
                                if rule.auto_launch != prev_al {
                                    changed = true;
                                }
                                ui.label(
                                    RichText::new(format!("{} fired", rule.trigger_count))
                                        .size(10.5)
                                        .color(colors.dim),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icon_action(
                                        ui,
                                        Icon::Trash,
                                        "Remove rule",
                                        "Stop creating intents for this job. Intents it already created stay.",
                                        true,
                                    )
                                    .clicked()
                                    {
                                        remove_rule = Some(idx);
                                    }
                                });
                            });
                        });
                    ui.add_space(4.0);
                }
                if let Some(idx) = remove_rule {
                    self.factory.store.triggers.scheduled_rules.remove(idx);
                    changed = true;
                }

                // Add custom name-pattern rule
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.allocate_ui(Vec2::new(220.0, 28.0), |ui| {
                        factory_input(
                            ui,
                            &mut self.factory.new_trigger_filter,
                            "Job name filter (e.g. cve, nightly, *)",
                            false,
                        );
                    });
                    for bp in &bps {
                        let sel = self.factory.new_trigger_blueprint == bp.id;
                        if action_pill(ui, &bp.name, colors.muted, sel, true).clicked() {
                            self.factory.new_trigger_blueprint = bp.id.clone();
                        }
                    }
                    if action_pill(
                        ui,
                        "Add rule",
                        colors.green,
                        true,
                        !self.factory.new_trigger_filter.trim().is_empty(),
                    )
                    .on_disabled_hover_text("Enter part of a job name, or * for every job.")
                    .clicked()
                    {
                        self.factory.store.triggers.scheduled_rules.push(
                            crate::factory::triggers::ScheduledTriggerRule {
                                id: format!("rule-{}", &uuid::Uuid::new_v4().to_string()[..6]),
                                enabled: true,
                                job_id: None,
                                job_name_filter: self.factory.new_trigger_filter.trim().to_owned(),
                                blueprint_id: self.factory.new_trigger_blueprint.clone(),
                                risk_tier: RiskTier::Medium,
                                autonomy: self.factory.store.policy.default_autonomy,
                                auto_launch: false,
                                budget_usd: self.factory.store.policy.default_run_budget_usd,
                                trigger_count: 0,
                                last_triggered_at: None,
                            },
                        );
                        self.factory.new_trigger_filter.clear();
                        changed = true;
                    }
                });
            });

        if changed {
            self.factory.persist();
        }
    }

    fn render_factory_observability(
        &mut self,
        ui: &mut egui::Ui,
        metrics: &telemetry::FactoryMetrics,
        now: u64,
    ) {
        let colors = theme::palette(ui.ctx());

        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Factory summary")
                            .size(13.5)
                            .strong()
                            .color(colors.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let io_blocked = self.factory_file_io_blocked();
                        if action_pill(ui, "Export report", colors.accent, true, io_blocked.is_none())
                            .on_hover_text("Write a Markdown report of intents, runs and the audit log to a temporary file.")
                            .on_disabled_hover_text(io_blocked.unwrap_or_default())
                            .clicked()
                        {
                            let report = telemetry::export_audit_markdown(
                                &self.factory.store.intents,
                                &self.factory.store.runs,
                                &self.factory.store.audit,
                                now,
                            );
                            let path = std::env::temp_dir()
                                .join(format!("pui-factory-audit-{now}.md"));
                            match std::fs::write(&path, report) {
                                Ok(()) => {
                                    self.factory.exported_report_path = Some(path.clone());
                                    self.factory.notice =
                                        Some(format!("Exported the report to {}", path.display()));
                                }
                                Err(e) => {
                                    self.factory.error =
                                        Some(format!("Could not write the report: {e}"));
                                }
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                let finished = metrics.shipped + metrics.failed;
                let summary = if finished == 0 {
                    format!(
                        "No finished runs yet · {} run(s) total · Spend ${:.2}",
                        self.factory.store.runs.len(),
                        metrics.total_spend_usd
                    )
                } else {
                    format!(
                        "Average time to ship: {}m · Passed without repairs: {:.0}% · Needed repairs: {:.0}% · {} run(s) total · Spend ${:.2}",
                        metrics.avg_lead_time_secs / 60,
                        metrics.first_pass_assurance_pct,
                        metrics.repair_rate_pct,
                        self.factory.store.runs.len(),
                        metrics.total_spend_usd
                    )
                };
                ui.add(egui::Label::new(RichText::new(summary).size(12.0).color(colors.muted)).wrap());
            });

        ui.add_space(12.0);

        // Searchable Immutable Audit Log
        const AUDIT_ROWS: usize = 120;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Audit log ({} events kept)",
                    self.factory.store.audit.len()
                ))
                .size(13.0)
                .strong()
                .color(colors.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.allocate_ui(Vec2::new(240.0, 28.0), |ui| {
                    factory_input(
                        ui,
                        &mut self.factory.audit_filter,
                        "Filter audit events…",
                        false,
                    );
                });
            });
        });
        ui.add_space(6.0);

        let events = board::recent_audit(
            &self.factory.store.audit,
            &self.factory.audit_filter,
            AUDIT_ROWS + 1,
        );
        if events.is_empty() {
            ui.label(
                RichText::new(if self.factory.store.audit.is_empty() {
                    "No events yet. Factory actions and decisions appear here."
                } else {
                    "No events match this filter."
                })
                .size(12.0)
                .color(colors.muted),
            );
        }
        for ev in events.iter().take(AUDIT_ROWS) {
            let actor_col = match ev.actor {
                AuditActor::Human => colors.accent,
                AuditActor::Agent => colors.blue,
                AuditActor::System => colors.muted,
            };
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.border))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        status_pill(ui, ev.actor.label(), actor_col);
                        if let Some(cap) = ev.capability {
                            status_pill(ui, cap.label(), cap_color(cap, colors));
                        }
                        ui.label(
                            RichText::new(worktree_cleanup::format_age(
                                now.saturating_sub(ev.timestamp),
                            ))
                            .size(10.5)
                            .color(colors.dim),
                        );
                        ui.label(RichText::new(&ev.summary).size(11.5).color(colors.text))
                            .on_hover_text(format!("Event type: {}", ev.kind));
                    });
                });
            ui.add_space(4.0);
        }
        if events.len() > AUDIT_ROWS {
            ui.label(
                RichText::new(format!("Showing the newest {AUDIT_ROWS} matching events. Export the report for the full log."))
                    .size(10.5)
                    .color(colors.dim),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_factory_renders_all_five_tabs_cleanly_in_light_dark_and_narrow_widths() {
        for mode in [theme::Theme::Light, theme::Theme::Dark] {
            for size in [Vec2::new(620.0, 820.0), Vec2::new(1280.0, 860.0)] {
                let ctx = egui::Context::default();
                theme::install(&ctx);
                mode.apply(&ctx);
                let mut app = Pui::new(
                    &eframe::CreationContext::_new_kittest(ctx.clone()),
                    crate::Options {
                        demo: true,
                        ..Default::default()
                    },
                );
                app.open_factory();
                for tab in FactoryTab::ALL {
                    app.factory.tab = tab;
                    if tab == FactoryTab::Queue {
                        app.factory.draft.open = true;
                    } else if tab == FactoryTab::Context {
                        app.factory
                            .blueprint_draft
                            .new_blank(AutonomyMode::GateOnRelease);
                    }
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            ..Default::default()
                        },
                        |ctx| {
                            app.factory_panel(ctx);
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn software_factory_intent_submission_gate_approval_and_revision_flow() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            crate::Options {
                demo: false,
                ..Default::default()
            },
        );
        app.state.provider = "test".into();
        app.state.model = "fixture".into();
        app.factory
            .draft
            .reset(AutonomyMode::GateOnRelease, 8.0, &[]);
        app.factory.draft.title = "Add idempotency keys".into();
        app.factory.draft.objective = "Reject duplicate webhook deliveries cleanly".into();
        app.factory.draft.criteria_lines = "Duplicate keys return 200 without re-running".into();
        app.factory.draft.checks_lines = "cargo test --offline".into();

        let id = app.submit_factory_intent(true).unwrap();
        assert_eq!(app.factory.store.intents[0].id, id);
        assert_eq!(app.factory.store.runs.len(), 1);
        let run_id = app.factory.store.runs[0].id.clone();

        // Simulate reaching Release gate with passing scorecard -> pauses for human.
        {
            let run = &mut app.factory.store.runs[0];
            run.current_stage_idx = run.stages.len() - 1;
            for st in &mut run.stages[..run.current_stage_idx] {
                st.status = StageStatus::Passed;
            }
            run.evidence.scorecard.quality.status = GateStatus::Pass;
            run.evidence.scorecard.security.status = GateStatus::Pass;
            run.evidence.scorecard.architecture.status = GateStatus::Pass;
            run.evidence.scorecard.policy.status = GateStatus::Pass;
            run.evidence.scorecard.budget.status = GateStatus::Pass;
        }
        app.advance_factory_run(&run_id, false);
        assert_eq!(app.factory.store.runs[0].status, RunStatus::NeedsHuman);
        assert!(app.factory.store.runs[0].pending_gate.is_some());

        // Human requests revision -> loops cleanly back to Build with feedback.
        app.request_factory_revision(&run_id, "Add TTL expiry test".into());
        assert_eq!(app.factory.store.runs[0].status, RunStatus::Running);
        assert_eq!(
            app.factory.store.runs[0].current_capability(),
            Some(Capability::Build)
        );
        assert_eq!(
            app.factory.store.runs[0].revision_feedback.as_deref(),
            Some("Add TTL expiry test")
        );

        // An obsolete button must not approve or launch the revision's Build stage.
        app.approve_factory_gate(&run_id, false, "Stale click".into());
        assert!(
            !app.factory
                .store
                .audit
                .iter()
                .any(|event| event.kind == "gate_approved")
        );
        // The revised candidate finishes verification and presents a new Release decision.
        let run = &mut app.factory.store.runs[0];
        run.current_stage_idx = run.stages.len() - 1;
        for stage in &mut run.stages[..run.current_stage_idx] {
            stage.status = StageStatus::Passed;
        }
        app.advance_factory_run(&run_id, false);
        assert_eq!(app.factory.store.runs[0].status, RunStatus::NeedsHuman);
        app.approve_factory_gate(&run_id, false, "Reviewed revision".into());
        assert!(
            app.factory
                .store
                .audit
                .iter()
                .any(|ev| ev.actor == AuditActor::Human && ev.kind == "gate_approved")
        );
    }

    #[test]
    fn pr_ci_failure_monitor_automatically_enqueues_deduplicated_factory_intent() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            crate::Options {
                demo: false,
                ..Default::default()
            },
        );
        app.factory.store.triggers.pr_ci_failures_enabled = true;
        let agent = app.ensure_agent();
        let url = "https://github.com/acme/pui/pull/999";
        let _ = app.pr_control(&agent, &json!({ "action": "pr_bind", "url": url }));

        let failing_detail = pr_pane::PrDetail {
            url: url.into(),
            repo: "acme/pui".into(),
            number: 999,
            head_branch: "feat/factory".into(),
            state: pr_pane::PrState::Open,
            checks: vec![pr_pane::PrCheck {
                name: "rust-tests".into(),
                status: "COMPLETED".into(),
                conclusion: "FAILURE".into(),
                details_url: None,
            }],
            ..Default::default()
        };
        app.apply_pr_detail_update(&agent, failing_detail.clone());
        assert_eq!(app.factory.store.intents.len(), 1);
        assert!(app.factory.store.intents[0].title.contains("PR #999"));
        assert!(
            app.factory
                .store
                .audit
                .iter()
                .any(|ev| ev.kind == "trigger_pr_enqueued")
        );

        // Second identical poll must NOT enqueue a duplicate intent.
        app.apply_pr_detail_update(&agent, failing_detail);
        assert_eq!(app.factory.store.intents.len(), 1);
    }

    #[test]
    fn sending_session_to_factory_extracts_jsonl_context_targets_repo_and_archives_on_submit() {
        let tmp =
            std::env::temp_dir().join(format!("pui-session-to-factory-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let jsonl = tmp.join("chat.jsonl");
        std::fs::write(
            &jsonl,
            concat!(
                r#"{"type":"message","message":{"role":"user","content":[{"type":"text","text":"Fix flaky webhook retry race condition"}]}}"#,
                "\n",
                r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"Root cause is an unlocked retry counter in src/webhooks.rs."}]}}"#,
                "\n"
            ),
        )
        .unwrap();

        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            crate::Options {
                demo: false,
                ..Default::default()
            },
        );
        app.state.provider = "test".into();
        app.state.model = "fixture".into();
        let pref_key = app.chat_prefs_path(&jsonl);
        app.prefs.chats.entry(pref_key.clone()).or_default().pinned = true;

        app.send_session_to_factory(
            "Webhook retry race".into(),
            tmp.clone(),
            Some(jsonl.clone()),
            None,
        );
        assert!(app.factory.open);
        assert_eq!(app.factory.tab, FactoryTab::Queue);
        assert!(app.factory.draft.open);
        assert_eq!(app.factory.draft.title, "Webhook retry race");
        assert!(
            app.factory
                .draft
                .objective
                .contains("Fix flaky webhook retry race condition")
        );
        assert!(
            app.factory
                .draft
                .raw_intake
                .contains("unlocked retry counter")
        );
        assert!(app.factory.draft.archive_source_session);

        // Submitting moves it cleanly: creates Intent for `tmp` repo and archives+unpins original chat.
        app.submit_factory_intent(false).unwrap();
        assert_eq!(app.factory.store.intents.len(), 1);
        assert_eq!(app.factory.store.intents[0].repo, tmp);
        let meta = app.prefs.chats.get(&pref_key).unwrap();
        assert!(meta.archived);
        assert!(!meta.pinned);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
