//! Pi's reported total with clearly labeled, adapter-derived category estimates.
use crate::{
    inspector::detail,
    protocol::{PromptUsage, State},
};
use eframe::egui::{self, Align, Layout, RichText, Sense, Stroke, Vec2};

/// Right-aligned tabular column geometry shared by all breakdown rows.
const TOK_COL_RIGHT_OFFSET: f32 = 48.0;
const NUM_BLOCK_WIDTH: f32 = 104.0;

/// Rows hidden while empty; the core rows stay visible so the list keeps a stable shape.
const OPTIONAL_ROWS: [&str; 5] = [
    "Skills",
    "MCP server instructions",
    "Memory files",
    "Custom agents",
    "Other context",
];

pub fn number(value: f64) -> String {
    if value >= 1_000_000.0 {
        format!("{:.1}m", value / 1_000_000.0)
    } else if value >= 1000.0 {
        format!("{:.0}k", value / 1000.0)
    } else {
        format!("{value:.0}")
    }
}

/// Tokens at which this chat auto-compacts, as reported by the adapter.
pub fn compact_threshold(state: &State) -> Option<f64> {
    if state.context_window <= 0.0 || state.compaction_settings_error.is_some() {
        return None;
    }
    state.compact_tokens.map(|t| t as f64).or_else(|| {
        state
            .compact_percent
            .map(|p| state.context_window * f64::from(p) / 100.0)
    })
}

fn usage(state: &State) -> Option<f64> {
    state
        .context_tokens
        .or_else(|| state.context_breakdown.as_ref().map(|p| p.total()))
}

fn usage_ratio(state: &State) -> Option<f64> {
    let used = usage(state)?;
    let ratio = used / state.context_window;
    (state.context_window.is_finite() && state.context_window > 0.0 && ratio.is_finite())
        .then_some(ratio)
}

pub fn usage_fraction(state: &State) -> Option<f32> {
    usage_ratio(state).map(|ratio| ratio.clamp(0.0, 1.0) as f32)
}

pub fn usage_summary(state: &State) -> String {
    usage_ratio(state)
        .map(|fraction| {
            format!(
                "{}{:.0}%",
                if state.context_tokens.is_none() {
                    "~"
                } else {
                    ""
                },
                fraction * 100.0
            )
        })
        .unwrap_or_else(|| "Not reported".into())
}

#[cfg(test)]
pub fn show(ui: &mut egui::Ui, state: &State, demo: bool) {
    show_with_cwd(ui, state, std::path::Path::new(""), demo);
}

pub fn show_with_cwd(ui: &mut egui::Ui, state: &State, cwd: &std::path::Path, demo: bool) {
    let colors = crate::theme::palette(ui.ctx());
    let window = state.context_window;
    let parts = state.context_breakdown.as_ref();
    let estimated_total = state.context_tokens.is_none() && parts.is_some();
    let used = state.context_tokens.or_else(|| parts.map(|p| p.total()));
    let prefix = if estimated_total { "~" } else { "" };
    let scaled = parts.map(|p| p.scaled(used.unwrap_or_default()));
    let autocompact_buffer = compact_threshold(state).map_or(0.0, |t| (window - t).max(0.0));
    let free_tokens = used.map(|t| (window - t - autocompact_buffer).max(0.0));
    {
        let (header_rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width().max(40.0), 20.0),
            Sense::hover(),
        );
        let p = ui.painter();
        if let Some(t) = used.filter(|_| window > 0.0) {
            let mut left_job = egui::text::LayoutJob::default();
            left_job.append(
                &format!("{prefix}{:.0}%", t / window * 100.0),
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::proportional(12.0),
                    color: colors.text,
                    ..Default::default()
                },
            );
            left_job.append(
                " · ",
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::proportional(11.0),
                    color: colors.dim,
                    ..Default::default()
                },
            );
            left_job.append(
                &format!("{prefix}{} / {}", number(t), number(window)),
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::proportional(11.0),
                    color: colors.muted,
                    ..Default::default()
                },
            );
            left_job.wrap.max_width = header_rect.width().max(1.0);
            left_job.wrap.max_rows = 1;
            left_job.wrap.break_anywhere = true;
            left_job.wrap.overflow_character = Some('…');
            let left_galley = p.layout_job(left_job);
            let left_right = header_rect.left() + left_galley.size().x;
            p.galley(
                egui::pos2(
                    header_rect.left(),
                    header_rect.center().y - left_galley.size().y / 2.0,
                ),
                left_galley,
                colors.text,
            );
            if let Some(free) = free_tokens.filter(|f| *f > 0.0) {
                let free_galley = p.layout_no_wrap(
                    format!("{} free", number(free)),
                    egui::FontId::proportional(10.0),
                    colors.dim,
                );
                if left_right + 10.0 + free_galley.size().x <= header_rect.right() {
                    p.galley(
                        egui::pos2(
                            header_rect.right() - free_galley.size().x,
                            header_rect.center().y - free_galley.size().y / 2.0,
                        ),
                        free_galley,
                        colors.dim,
                    );
                }
            }
        } else {
            let left_galley = p.layout_no_wrap(
                "Not reported".into(),
                egui::FontId::proportional(11.5),
                colors.muted,
            );
            p.galley(
                egui::pos2(
                    header_rect.left(),
                    header_rect.center().y - left_galley.size().y / 2.0,
                ),
                left_galley,
                colors.muted,
            );
            p.text(
                header_rect.right_center(),
                egui::Align2::RIGHT_CENTER,
                "—",
                egui::FontId::proportional(11.0),
                colors.dim,
            );
        }
    }
    let grey = |shade: u8| egui::Color32::from_rgb(shade, shade, shade.saturating_add(8));
    let demo_cats = [
        ("Messages", 410000.0, colors.blue),
        ("MCP tools", 25700.0, colors.accent),
        (
            "System tools",
            18700.0,
            egui::Color32::from_rgb(47, 157, 143),
        ),
        (
            "System prompt",
            10800.0,
            egui::Color32::from_rgb(214, 158, 46),
        ),
        ("Skills", 9900.0, grey(150)),
        ("MCP server instructions", 3300.0, grey(125)),
        ("Memory files", 455.0, grey(105)),
        ("Custom agents", 60.0, grey(90)),
        ("Autocompact buffer", 33000.0, colors.dim),
        ("Free space", 88000.0, colors.hover),
    ];
    let live_cats = scaled.as_ref().map(|p| {
        let mut rows = vec![
            (
                "Messages",
                p.user + p.assistant + p.tool_results,
                colors.blue,
            ),
            ("MCP tools", p.mcp_tools, colors.accent),
            (
                "System tools",
                p.tools,
                egui::Color32::from_rgb(47, 157, 143),
            ),
            (
                "System prompt",
                p.system,
                egui::Color32::from_rgb(214, 158, 46),
            ),
            ("Skills", p.skills, grey(150)),
            ("MCP server instructions", p.mcp_instructions, grey(125)),
            ("Memory files", p.memory, grey(105)),
            ("Custom agents", p.agents, grey(90)),
            ("Other context", p.other, colors.dim),
        ];
        if autocompact_buffer > 0.0 {
            rows.push(("Autocompact buffer", autocompact_buffer, colors.dim));
        }
        rows.push((
            "Free space",
            (window - used.unwrap_or_default() - autocompact_buffer).max(0.0),
            colors.hover,
        ));
        rows
    });
    let cats = if demo {
        Some(demo_cats.as_slice())
    } else {
        live_cats.as_deref()
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
    ui.painter().rect_filled(rect, 3, colors.hover);
    if let Some(cats) = cats.filter(|_| window > 0.0) {
        let mut x = rect.left();
        for &(_, tokens, color) in cats {
            let width = ((tokens / window).clamp(0.0, 1.0) * rect.width() as f64) as f32;
            let width = width.min((rect.right() - x).max(0.0));
            ui.painter().rect_filled(
                egui::Rect::from_min_size(egui::pos2(x, rect.top()), Vec2::new(width, 5.0)),
                0,
                color,
            );
            x += width;
        }
    } else if let Some(tokens) = used.filter(|_| window > 0.0) {
        let mut fill = rect;
        fill.set_width((tokens / window).clamp(0.0, 1.0) as f32 * rect.width());
        ui.painter().rect_filled(fill, 3, colors.blue);
    }
    ui.add_space(7.0);

    // Sub-group 1: Category breakdown (open by default, smoothly collapsible).
    let breakdown_id = ui.make_persistent_id("ctx-category-breakdown");
    let mut breakdown_open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(breakdown_id))
        .unwrap_or(true);
    let breakdown_summary = if let Some(cats) = cats {
        let visible_rows = cats
            .iter()
            .filter(|&&(label, tokens, _)| !(tokens == 0.0 && OPTIONAL_ROWS.contains(&label)))
            .count();
        format!("{visible_rows} rows")
    } else {
        String::new()
    };
    if subgroup_header(ui, "Category breakdown", &breakdown_summary, breakdown_open) {
        breakdown_open = !breakdown_open;
        ui.ctx()
            .data_mut(|d| d.insert_temp(breakdown_id, breakdown_open));
    }

    if breakdown_open {
        ui.add_space(3.0);
        if let Some(cats) = cats {
            let mut gap_added = false;
            for &(label, tokens, color) in cats {
                if tokens == 0.0 && OPTIONAL_ROWS.contains(&label) {
                    continue;
                }
                if matches!(label, "Autocompact buffer" | "Free space") && !gap_added {
                    ui.add_space(4.0);
                    let (sep, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width().max(1.0), 1.0),
                        Sense::hover(),
                    );
                    ui.painter().hline(
                        sep.x_range(),
                        sep.center().y,
                        Stroke::new(1.0, colors.border.gamma_multiply(0.55)),
                    );
                    ui.add_space(4.0);
                    gap_added = true;
                }
                if label == "Messages" {
                    let id = ui.make_persistent_id("message-context");
                    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
                    let response = category(ui, label, tokens, window, color, true, open, !demo);
                    if response.clicked() {
                        open = !open;
                        ui.ctx().data_mut(|d| d.insert_temp(id, open));
                    }
                    if open {
                        ui.indent("parts", |ui| {
                            let values = scaled
                                .as_ref()
                                .filter(|_| !demo)
                                .map(|p| [p.user, p.assistant, p.tool_results])
                                .unwrap_or([14000.0, 92000.0, 367000.0]);
                            for (name, value) in ["You", "Replies & thinking", "Tool results"]
                                .into_iter()
                                .zip(values)
                            {
                                category(ui, name, value, window, color, false, false, !demo);
                            }
                        });
                    }
                } else {
                    category(
                        ui,
                        label,
                        tokens,
                        window,
                        color,
                        false,
                        false,
                        !demo && (label != "Free space" || estimated_total),
                    );
                }
            }
            if !demo {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("~ Estimated split of Pi context")
                            .size(10.0)
                            .color(colors.dim),
                    )
                    .wrap(),
                )
                .on_hover_text("Category proportions use Pi’s character-based token estimator on the active context, including prompt and tool schemas. They are scaled to Pi’s reported total when available; provider tokenization, hidden overhead and later extension changes can differ.");
            }
        } else {
            if let Some(tokens) = used {
                category(
                    ui,
                    "Context (reported)",
                    tokens,
                    window,
                    colors.blue,
                    false,
                    false,
                    false,
                );
                category(
                    ui,
                    "Free space",
                    (window - tokens).max(0.0),
                    window,
                    colors.hover,
                    false,
                    false,
                    false,
                );
            }
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new("Category estimates appear when the context adapter connects.")
                        .size(10.0)
                        .color(colors.dim),
                )
                .wrap(),
            );
        }
        if !demo {
            ui.add_space(3.0);
            let threshold = match (compact_threshold(state), state.compact_percent) {
                (Some(tokens), _) if state.compact_tokens.is_some() => {
                    format!("Auto-compacts at {} tokens", number(tokens))
                }
                (Some(tokens), Some(percent)) => {
                    format!("Auto-compacts at {percent}% · {} tokens", number(tokens))
                }
                _ if state.compaction_settings_error.is_some() => {
                    "Auto-compaction override unavailable".into()
                }
                _ => "Auto-compaction threshold not reported".into(),
            };
            ui.add(
                egui::Label::new(RichText::new(threshold).size(10.0).color(colors.dim)).wrap(),
            )
            .on_hover_text("The model limit is not the auto-compaction trigger. Use /autocompact or Settings → General to change it; the remaining space is a safety buffer. Overflow or truncated-response recovery can compact earlier.");
        }
    }

    ui.add_space(6.0);
    let demo_detail_val = demo.then(demo_detail);
    let ctx_detail = if demo {
        demo_detail_val.as_ref()
    } else {
        scaled.as_ref().map(|p| &p.detail)
    };

    // Sub-group 2: Deferred tools & usage details (cleanly collapsible below breakdown).
    let deferred_usage_id = ui.make_persistent_id("ctx-deferred-usage");
    let usage_details_already_open = egui::collapsing_header::CollapsingState::load(
        ui.ctx(),
        ui.make_persistent_id(egui::Id::new("usage-details")),
    )
    .is_some_and(|s| s.is_open());
    let any_resource_open = [
        "ctx-mcp-tools",
        "ctx-system-tools",
        "ctx-skills",
        "ctx-memory",
        "ctx-agents",
        "ctx-commands",
    ]
    .iter()
    .any(|key| {
        ui.ctx()
            .data(|d| d.get_temp::<bool>(ui.make_persistent_id(*key)))
            .unwrap_or(false)
    });
    let mut deferred_usage_open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(deferred_usage_id))
        .unwrap_or(usage_details_already_open || any_resource_open);

    let deferred_count = ctx_detail.map_or(0, |d| {
        let explicit = d.deferred_mcp_count + d.deferred_system_count;
        if explicit > 0 {
            explicit
        } else {
            usize::from(d.deferred_mcp > 0.0) + usize::from(d.deferred_system > 0.0)
        }
    });
    let tok_summary = session_token_summary(state);
    let deferred_usage_summary = match (deferred_count > 0, !tok_summary.is_empty()) {
        (true, true) => format!("{deferred_count} deferred · {tok_summary}"),
        (true, false) => format!("{deferred_count} deferred"),
        (false, true) => tok_summary.clone(),
        (false, false) => String::new(),
    };

    if subgroup_header(
        ui,
        "Deferred tools & usage details",
        &deferred_usage_summary,
        deferred_usage_open,
    ) {
        deferred_usage_open = !deferred_usage_open;
        ui.ctx()
            .data_mut(|d| d.insert_temp(deferred_usage_id, deferred_usage_open));
    }

    if deferred_usage_open {
        ui.add_space(3.0);
        if let Some(ctx_detail) = ctx_detail {
            let deferred = [
                ("MCP tools (deferred)", ctx_detail.deferred_mcp),
                ("System tools (deferred)", ctx_detail.deferred_system),
            ];
            let mut drew_deferred = false;
            for (label, tokens) in deferred.into_iter().filter(|(_, tokens)| *tokens > 0.0) {
                drew_deferred = true;
                category(ui, label, tokens, 0.0, colors.dim, false, false, true)
                    .on_hover_text("Registered but not sent to the model until a tool search or activation loads them.");
            }
            if drew_deferred {
                ui.add_space(4.0);
            }
        }
        show_loaded_resources(ui, state, cwd, ctx_detail);
        crate::section::Section::new("Usage details")
            .grouped()
            .summary(tok_summary)
            .icon(crate::icons::Icon::Details)
            .id_salt("usage-details")
            .show(ui, |ui| {
                ui.label(RichText::new("Prompt cache · last response").size(11.0));
                let usage = PromptUsage::last_response(&state.messages);
                if let Some(label) = usage.cache_label() {
                    ui.scope(|ui| detail(ui, "Cached input", &label))
                        .response
                        .on_hover_text(usage.cache_tooltip());
                } else {
                    detail(ui, "Cached input", "Not reported");
                }
                ui.add_space(7.0);
                ui.label(RichText::new("This session").size(11.0));
                for (label, key) in [
                    ("Input · uncached", "input"),
                    ("Output", "output"),
                    ("Cache read", "cacheRead"),
                    ("Cache write", "cacheWrite"),
                ] {
                    let value = state.tokens[key]
                        .as_f64()
                        .filter(|n| n.is_finite() && *n >= 0.0)
                        .map(number)
                        .unwrap_or_else(|| "Not reported".into());
                    detail(ui, label, &value);
                }
                ui.separator();
                let total = session_tokens(state)
                    .map(number)
                    .unwrap_or_else(|| "Not reported".into());
                detail(ui, "Total · session", &total);
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(if demo {
                            "Example category sizes, not your live session."
                        } else {
                            "Session totals are reported by Pi. Context categories estimate the active prompt, not cumulative usage. Replies include thinking and tool calls. Free space does not subtract the auto-compaction reserve."
                        })
                        .size(10.0)
                        .color(colors.dim),
                    )
                    .wrap(),
                );
            });
    }
}

/// A cumulative session total, deliberately distinct from live context usage.
fn session_tokens(state: &State) -> Option<f64> {
    let reported = state.tokens["total"]
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0);
    reported.or_else(|| {
        ["input", "output", "cacheRead", "cacheWrite"]
            .into_iter()
            .map(|key| {
                state.tokens[key]
                    .as_f64()
                    .filter(|n| n.is_finite() && *n >= 0.0)
            })
            .try_fold(0.0, |sum, value| value.map(|value| sum + value))
            .filter(|n| n.is_finite())
    })
}

/// Example lists for `--demo`, shaped like a busy session with many MCP tools.
fn demo_detail() -> crate::protocol::ContextDetail {
    let item = |name: &str, tokens: f64| crate::protocol::ContextItem {
        name: name.into(),
        tokens,
    };
    let mcp = [
        ("apply_agent_config", 307.0),
        ("apply_approval_request", 363.0),
        ("archive_agent_graph", 467.0),
        ("archive_flag", 235.0),
        ("copy_flag_config", 383.0),
        ("create_ai_config", 1400.0),
        ("create_ai_tool", 863.0),
        ("create_experiment", 2400.0),
    ];
    crate::protocol::ContextDetail {
        mcp_tools: mcp
            .iter()
            .map(|(name, tokens)| item(&format!("mcp__launchdarkly__{name}"), *tokens))
            .collect(),
        mcp_tools_count: 748,
        system_tools: vec![
            item("bash", 4100.0),
            item("edit", 2300.0),
            item("read", 900.0),
        ],
        skills: vec![item("deploy", 1800.0), item("find-skills", 900.0)],
        memory: vec![
            item("~/.claude/CLAUDE.md", 14.0),
            item("~/.claude/RTK.md", 371.0),
            item("~/git/CLAUDE.md", 70.0),
        ],
        agents: vec![item("posthog:error-analyzer", 60.0)],
        deferred_mcp: 649300.0,
        deferred_mcp_count: 748,
        deferred_system: 27500.0,
        deferred_system_count: 12,
    }
}

/// `mcp__server__tool_name` → `server · tool name`.
fn pretty_tool(name: &str) -> String {
    match name.strip_prefix("mcp__").map(|rest| rest.split_once("__")) {
        Some(Some((server, tool))) => format!("{server} · {}", tool.replace('_', " ")),
        Some(None) => name.trim_start_matches("mcp__").replace('_', " "),
        None => name.to_owned(),
    }
}

struct ResourceList {
    key: &'static str,
    label: &'static str,
    count: usize,
    items: Vec<(String, Option<f64>)>,
}

fn named_items(list: &[crate::protocol::ContextItem], pretty: bool) -> Vec<(String, Option<f64>)> {
    list.iter()
        .map(|i| {
            (
                if pretty {
                    pretty_tool(&i.name)
                } else {
                    i.name.clone()
                },
                Some(i.tokens),
            )
        })
        .collect()
}

fn show_loaded_resources(
    ui: &mut egui::Ui,
    state: &State,
    cwd: &std::path::Path,
    detail: Option<&crate::protocol::ContextDetail>,
) {
    let colors = crate::theme::palette(ui.ctx());
    let detail = detail.cloned().unwrap_or_default();
    let mut memory_files: Vec<(String, Option<f64>)> = named_items(&detail.memory, false);
    if memory_files.is_empty() {
        if !cwd.as_os_str().is_empty() {
            for name in ["AGENTS.md", "CLAUDE.md", ".pi/AGENTS.md"] {
                if cwd.join(name).is_file() {
                    memory_files.push((name.into(), None));
                }
            }
        }
        if crate::runtime::agent_dir().is_some_and(|agent| agent.join("AGENTS.md").is_file()) {
            memory_files.push(("Pi AGENTS.md".into(), None));
        }
        if let Some(home) = dirs::home_dir() {
            if home.join(".claude/CLAUDE.md").is_file() {
                memory_files.push(("~/.claude/CLAUDE.md".into(), None));
            }
        }
    }
    let mut skills = named_items(&detail.skills, false);
    if skills.is_empty() {
        skills = state
            .commands
            .iter()
            .filter_map(|c| c.name.strip_prefix("skill:"))
            .map(|name| (format!("skill:{name}"), None))
            .collect();
    }
    let other_cmds: Vec<(String, Option<f64>)> = state
        .commands
        .iter()
        .filter(|c| !c.name.starts_with("skill:"))
        .map(|c| (c.name.clone(), None))
        .collect();
    let lists = [
        ResourceList {
            key: "ctx-mcp-tools",
            label: "MCP tools",
            count: detail.mcp_tools_count.max(detail.mcp_tools.len()),
            items: named_items(&detail.mcp_tools, true),
        },
        ResourceList {
            key: "ctx-system-tools",
            label: "System tools",
            count: detail.system_tools.len(),
            items: named_items(&detail.system_tools, false),
        },
        ResourceList {
            key: "ctx-skills",
            label: "Skills",
            count: skills.len(),
            items: skills,
        },
        ResourceList {
            key: "ctx-memory",
            label: "Memory files",
            count: memory_files.len(),
            items: memory_files,
        },
        ResourceList {
            key: "ctx-agents",
            label: "Custom agents",
            count: detail.agents.len(),
            items: named_items(&detail.agents, false),
        },
        ResourceList {
            key: "ctx-commands",
            label: "Slash commands",
            count: other_cmds.len(),
            items: other_cmds,
        },
    ];
    if lists.iter().all(|l| l.items.is_empty()) {
        return;
    }

    for list in lists.iter().filter(|l| !l.items.is_empty()) {
        let id = ui.make_persistent_id(list.key);
        let mut open = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        // Register the row as focusable once. Upgrading a hover-only child UI
        // response afterward surrenders its focus before every native Tab move.
        let row = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .id_salt(list.key)
                    .max_rect(egui::Rect::from_min_size(
                        ui.next_widget_position(),
                        Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
                    ))
                    .layout(Layout::left_to_right(Align::Center))
                    .sense(Sense::click()),
                |ui| {
                    let (chev_rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    crate::icons::chevron(ui, chev_rect, open, colors.dim);
                    ui.label(RichText::new(list.label).size(11.0).color(colors.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(list.count.to_string())
                                .size(11.0)
                                .color(colors.dim),
                        );
                    });
                },
            )
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if row.clicked() {
            open = !open;
            ui.ctx().data_mut(|d| d.insert_temp(id, open));
        }
        if !open {
            continue;
        }
        ui.indent(list.key, |ui| {
            // Long lists (hundreds of MCP tools) scroll inside the panel instead of stretching it.
            let body = |ui: &mut egui::Ui| {
                for (name, tokens) in &list.items {
                    item_row(ui, name, *tokens);
                }
            };
            if list.items.len() > 12 {
                egui::ScrollArea::vertical()
                    .id_salt((list.key, "scroll"))
                    .max_height(228.0)
                    .auto_shrink([false, true])
                    .show(ui, body);
            } else {
                body(ui);
            }
            if list.count > list.items.len() {
                ui.label(
                    RichText::new(format!("+{} more", list.count - list.items.len()))
                        .size(10.0)
                        .color(colors.dim),
                );
            }
        });
    }
    ui.add_space(5.0);
}

/// A name with an optional right-aligned token estimate, truncated with an ellipsis.
fn item_row(ui: &mut egui::Ui, name: &str, tokens: Option<f64>) {
    let colors = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(40.0), 19.0),
        Sense::hover(),
    );
    let right = if tokens.is_some() { 54.0 } else { 4.0 };
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.into(),
        egui::FontId::proportional(10.5),
        colors.muted,
    );
    job.wrap.max_width = (rect.width() - right - 4.0).max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        rect.left_center() + egui::vec2(2.0, -galley.size().y / 2.0),
        galley,
        colors.muted,
    );
    if let Some(tokens) = tokens {
        ui.painter().text(
            rect.right_center(),
            egui::Align2::RIGHT_CENTER,
            format!("~{}", number(tokens)),
            egui::FontId::proportional(10.0),
            colors.dim,
        );
    }
    response.on_hover_text(name);
}

fn subgroup_header(ui: &mut egui::Ui, label: &str, summary: &str, open: bool) -> bool {
    let colors = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(40.0), 22.0),
        Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hot = response.hovered() || response.has_focus();
    if hot {
        ui.painter()
            .rect_filled(rect, 4, colors.hover.gamma_multiply(0.6));
    }
    crate::icons::chevron(
        ui,
        egui::Rect::from_center_size(rect.left_center() + egui::vec2(6.0, 0.0), Vec2::splat(11.0)),
        open,
        if hot { colors.muted } else { colors.dim },
    );
    let p = ui.painter();
    let mut right_reserved = 0.0_f32;
    let mut summary_galley = None;
    if !summary.is_empty() {
        let g = p.layout_no_wrap(
            summary.to_owned(),
            egui::FontId::proportional(10.0),
            colors.dim,
        );
        if g.size().x + 90.0 <= rect.width() {
            right_reserved = g.size().x + 8.0;
            summary_galley = Some(g);
        }
    }
    let label_color = if open || hot {
        colors.text
    } else {
        colors.muted
    };
    let mut label_job = egui::text::LayoutJob::simple_singleline(
        label.to_owned(),
        egui::FontId::proportional(11.0),
        label_color,
    );
    label_job.wrap.max_width = (rect.width() - 16.0 - right_reserved).max(1.0);
    label_job.wrap.max_rows = 1;
    label_job.wrap.break_anywhere = true;
    label_job.wrap.overflow_character = Some('…');
    let label_galley = p.layout_job(label_job);
    p.galley(
        egui::pos2(
            rect.left() + 15.0,
            rect.center().y - label_galley.size().y / 2.0,
        ),
        label_galley,
        label_color,
    );
    if let Some(g) = summary_galley {
        p.galley(
            egui::pos2(
                rect.right() - g.size().x,
                rect.center().y - g.size().y / 2.0,
            ),
            g,
            colors.dim,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, label)
    });
    let toggled = response.clicked()
        || (response.has_focus()
            && ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
            }));
    if !summary.is_empty() {
        response.on_hover_text(format!("{label} · {summary}"));
    }
    toggled
}

fn session_token_summary(state: &State) -> String {
    session_tokens(state)
        .map(|total| format!("{} · session", number(total)))
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn category(
    ui: &mut egui::Ui,
    label: &str,
    tokens: f64,
    window: f64,
    color: egui::Color32,
    clickable: bool,
    open: bool,
    estimated: bool,
) -> egui::Response {
    let colors = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(40.0), 20.0),
        if clickable {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if clickable && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, 4, colors.hover);
    }
    let p = ui.painter();
    p.rect_filled(
        egui::Rect::from_center_size(rect.left_center() + egui::vec2(4.0, 0.0), Vec2::splat(6.5)),
        2,
        color,
    );
    let label_max_w =
        (rect.width() - 15.0 - NUM_BLOCK_WIDTH - if clickable { 16.0 } else { 4.0 }).max(0.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.into(),
        egui::FontId::proportional(11.0),
        colors.muted,
    );
    job.wrap.max_width = label_max_w;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = p.layout_job(job);
    let label_right = rect.left() + 15.0 + galley.size().x;
    p.galley(
        rect.left_center() + egui::vec2(15.0, -galley.size().y / 2.0),
        galley,
        colors.muted,
    );
    if clickable {
        let chev_x = (label_right + 7.0).min(rect.right() - NUM_BLOCK_WIDTH - 4.0);
        if chev_x > rect.left() + 20.0 {
            crate::icons::chevron(
                ui,
                egui::Rect::from_center_size(
                    egui::pos2(chev_x, rect.center().y),
                    Vec2::splat(10.0),
                ),
                open,
                colors.dim,
            );
        }
    }
    p.text(
        rect.right_center() - egui::vec2(TOK_COL_RIGHT_OFFSET, 0.0),
        egui::Align2::RIGHT_CENTER,
        format!("{}{}", if estimated { "~" } else { "" }, number(tokens)),
        egui::FontId::proportional(10.0),
        colors.muted,
    );
    p.text(
        rect.right_center(),
        egui::Align2::RIGHT_CENTER,
        if window > 0.0 {
            format!("{:.1}%", tokens / window * 100.0)
        } else {
            "—".into()
        },
        egui::FontId::proportional(10.0),
        if window > 0.0 {
            colors.text
        } else {
            colors.dim
        },
    );
    if clickable {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label)
    } else {
        response.on_hover_text(label)
    }
}

#[cfg(test)]
mod tests;
