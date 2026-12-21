//! Quiet Mac UI for Background Tasks: both the compact Inspector card and the
//! dedicated right-side Background tasks pane (list + subagent detail view).
use super::*;
use std::path::Path;

#[derive(Clone)]
struct AgentSnapshot {
    id: String,
    name: String,
    task: String,
    status: String,
    model_label: String,
    cost: f64,
    tokens: u64,
    latest_snippet: Option<String>,
    snippet_is_tool: bool,
    running: bool,
    failed: bool,
    stopped: bool,
    elapsed: Duration,
    created: SystemTime,
    child_total: usize,
    child_running: usize,
    child_failed: usize,
}

#[derive(Clone)]
struct ShellSnapshot {
    id: String,
    title: String,
    command: String,
    status: ShellStatus,
    elapsed: Duration,
    started: SystemTime,
    output: String,
    truncated: bool,
    error: Option<String>,
}

enum PanelAction {
    None,
    OpenAgent(String),
    BackToList,
    ToggleShell(String),
    ToggleChildren(String),
    ToggleBrief(String),
    ToggleTools(String),
    StopAgent(String),
    StopShell(String),
    StopDynamicWorkflow(String),
    DismissWorkflowBudget(String),
    ToggleWorkflowPhase(String, usize),
    OpenWorkflow(String),
    OpenDynamicWorkflow,
    OpenAutomation,
    PauseJob(String),
    ClearFinished,
    ToggleExpand,
    Close,
    CopyText(String),
}

fn shorten_agent_tool_path(raw: &str, node: &agents::Node, workspace_cwd: &Path) -> String {
    let trimmed = raw.trim();
    let candidate = Path::new(trimmed);
    for prefix in [
        node.worktree.as_deref(),
        Some(node.cwd.as_path()),
        Some(workspace_cwd),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(rel) = candidate.strip_prefix(prefix) {
            let s = rel.to_string_lossy();
            if !s.is_empty() {
                return s.into_owned();
            }
            return ".".into();
        }
    }
    if let Some((_, after)) = trimmed.split_once("/Library/Application Support/pui/worktrees/") {
        if let Some((_, rel)) = after.split_once('/') {
            if !rel.is_empty() {
                return rel.to_owned();
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        if let Ok(rel) = candidate.strip_prefix(&home) {
            return format!("~/{}", rel.to_string_lossy());
        }
    }
    trimmed.to_owned()
}

fn format_agent_tool_label(
    tool: &protocol::Tool,
    node: &agents::Node,
    workspace_cwd: &Path,
    shorten: bool,
) -> String {
    if !tool.command.is_empty() {
        let first = tool
            .command
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or(&tool.command)
            .trim();
        if shorten {
            shorten_agent_tool_path(first, node, workspace_cwd)
        } else {
            first.to_owned()
        }
    } else if !tool.path.is_empty() {
        let path = if shorten {
            shorten_agent_tool_path(&tool.path, node, workspace_cwd)
        } else {
            tool.path.clone()
        };
        format!("{} {}", tool.name, path)
    } else {
        tool.name.clone()
    }
}

fn latest_thinking_excerpt(raw: &str) -> String {
    let para = raw
        .rsplit("\n\n")
        .map(str::trim)
        .find(|p| !p.is_empty())
        .unwrap_or_else(|| raw.trim());
    let compact: String = para.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= 480 {
        compact
    } else {
        let tail: Vec<char> = compact.chars().collect();
        let start = tail.len().saturating_sub(480);
        format!("…{}", tail[start..].iter().collect::<String>().trim_start())
    }
}

fn map_workflow_action(action: workflow_ui::WorkflowUiAction) -> PanelAction {
    match action {
        workflow_ui::WorkflowUiAction::None => PanelAction::None,
        workflow_ui::WorkflowUiAction::StopWorkflow(id) => PanelAction::StopDynamicWorkflow(id),
        workflow_ui::WorkflowUiAction::DismissBudget(id) => PanelAction::DismissWorkflowBudget(id),
        workflow_ui::WorkflowUiAction::TogglePhase(wf, idx) => {
            PanelAction::ToggleWorkflowPhase(wf, idx)
        }
        workflow_ui::WorkflowUiAction::OpenAgent(id) => PanelAction::OpenAgent(id),
        workflow_ui::WorkflowUiAction::OpenShell(id) => PanelAction::ToggleShell(id),
    }
}

fn stop_square_button(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let fill = if response.hovered() {
        colors.border
    } else {
        colors.surface
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    ui.painter().rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0_f32, colors.border),
        egui::StrokeKind::Inside,
    );
    let inner = egui::Rect::from_center_size(rect.center(), Vec2::splat(7.5));
    ui.painter().rect_filled(
        inner,
        1.5,
        if response.hovered() {
            colors.text
        } else {
            colors.muted
        },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn compact_stop_dot(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, colors.hover);
    }
    let inner = egui::Rect::from_center_size(rect.center(), Vec2::splat(7.5));
    ui.painter().rect_filled(
        inner,
        1.5,
        if response.hovered() {
            colors.text
        } else {
            colors.muted
        },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn preview_drawer_open(ctx: &egui::Context, kind: &str, id: &str, default_open: bool) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new(("bg-preview-drawer", kind, id))))
        .unwrap_or(default_open)
}

fn set_preview_drawer_open(ctx: &egui::Context, kind: &str, id: &str, open: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("bg-preview-drawer", kind, id)), open));
}

fn card_hover_hot(ctx: &egui::Context, rect_id: egui::Id, focus_id: egui::Id) -> bool {
    let pointer_in = ctx
        .data(|d| d.get_temp::<egui::Rect>(rect_id))
        .is_some_and(|r| ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| r.contains(p))));
    let focused = ctx.data(|d| d.get_temp::<bool>(focus_id)).unwrap_or(false);
    pointer_in || focused
}

fn card_hover_icon_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    let hot = response.hovered() || response.has_focus();
    if hot {
        ui.painter().rect_filled(rect, 5.0, colors.hover);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            5.0,
            Stroke::new(1.0_f32, colors.muted),
            egui::StrokeKind::Inside,
        );
    }
    icons::draw(ui, rect, icon, if hot { colors.text } else { colors.muted });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip));
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn shell_preview_lines(output: &str, max_lines: usize) -> Vec<&str> {
    let mut lines: Vec<&str> = output
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .rev()
        .take(max_lines)
        .collect();
    lines.reverse();
    lines
}

fn format_cost(cost: f64) -> String {
    if !cost.is_finite() || cost <= 0.0 {
        String::new()
    } else if cost < 0.01 {
        format!("${cost:.4}")
    } else if cost < 1.0 {
        format!("${cost:.3}")
    } else {
        format!("${cost:.2}")
    }
}

fn truncate_inline(text: &str, max_chars: usize) -> String {
    let compact: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if compact.chars().count() <= max_chars {
        compact
    } else {
        let cut: String = compact.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    }
}

fn paint_phase_progress_strip(
    ui: &mut egui::Ui,
    segments: &[(String, crate::inline_visual::WorkflowCellState)],
) {
    use crate::inline_visual::WorkflowCellState;
    if segments.is_empty() {
        return;
    }
    let colors = theme::palette(ui.ctx());
    let total_w = ui.available_width().max(40.0);
    let gap = 3.0_f32;
    let n = segments.len();
    let seg_w = ((total_w - gap * (n.saturating_sub(1) as f32)) / n as f32).max(6.0);
    let (strip_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 5.0), Sense::hover());
    for (idx, (label, state)) in segments.iter().enumerate() {
        let x = strip_rect.left() + idx as f32 * (seg_w + gap);
        let seg_rect = egui::Rect::from_min_size(
            egui::pos2(x, strip_rect.top()),
            Vec2::new(seg_w.min((strip_rect.right() - x).max(0.0)), 5.0),
        );
        let fill = match state {
            WorkflowCellState::Done => colors.green,
            WorkflowCellState::Running => colors.accent,
            WorkflowCellState::Error => colors.red,
            WorkflowCellState::Stopped => colors.dim,
            WorkflowCellState::Pending => colors.hover,
        };
        ui.painter().rect_filled(seg_rect, 2.0, fill);
        let state_label = match state {
            WorkflowCellState::Done => "completed",
            WorkflowCellState::Running => "running",
            WorkflowCellState::Error => "failed",
            WorkflowCellState::Stopped => "stopped",
            WorkflowCellState::Pending => "pending",
        };
        ui.interact(seg_rect, ui.id().with(("phase-seg", idx)), Sense::hover())
            .on_hover_text(format!("{label} · {state_label}"));
    }
}

impl Pui {
    fn snapshot_agent(&self, node: &agents::Node) -> AgentSnapshot {
        let created = node.created.unwrap_or_else(SystemTime::now);
        let end = node.finished_at.unwrap_or_else(SystemTime::now);
        let elapsed = end.duration_since(created).unwrap_or_default();
        let (child_total, child_running, child_failed) = self.background_child_counts(&node.id);
        let parked = self.agents.parked.get(&node.id);
        let model_label = parked
            .map(|c| {
                if !c.state.model_name.is_empty() {
                    c.state.model_name.clone()
                } else {
                    c.state.model.clone()
                }
            })
            .filter(|s| !s.is_empty())
            .or_else(|| node.model.clone())
            .unwrap_or_default();
        let cost = parked.map_or(0.0, |c| c.state.cost);
        let tokens = self.agent_tokens_for(&node.id);

        let mut snippet_is_tool = false;
        let mut latest_snippet: Option<String> = None;
        if let Some(chat) = parked {
            if let Some(active_tool) = chat
                .state
                .messages
                .iter()
                .flat_map(|m| &m.tools)
                .rev()
                .find(|t| !t.finished)
            {
                snippet_is_tool = true;
                latest_snippet = Some(format_agent_tool_label(
                    active_tool,
                    node,
                    &self.prefs.cwd,
                    true,
                ));
            } else if let Some(text) = chat
                .state
                .messages
                .iter()
                .rev()
                .filter(|m| m.role == "assistant")
                .map(|m| m.text.trim())
                .find(|t| !t.is_empty())
            {
                latest_snippet = Some(truncate_inline(text, 160));
            } else if let Some(last_tool) = chat
                .state
                .messages
                .iter()
                .flat_map(|m| &m.tools)
                .next_back()
            {
                snippet_is_tool = true;
                latest_snippet = Some(format_agent_tool_label(
                    last_tool,
                    node,
                    &self.prefs.cwd,
                    true,
                ));
            } else if let Some(thinking) = chat
                .state
                .messages
                .iter()
                .rev()
                .filter(|m| m.role == "assistant")
                .map(|m| m.thinking.trim())
                .find(|t| !t.is_empty())
            {
                latest_snippet = Some(truncate_inline(&latest_thinking_excerpt(thinking), 160));
            }
        }
        if latest_snippet.is_none() {
            latest_snippet = node
                .failure
                .as_deref()
                .or(node.result.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| truncate_inline(s, 160))
                .or_else(|| {
                    let st = node.status.trim();
                    (!st.is_empty() && st != "Idle").then(|| truncate_inline(st, 160))
                });
        }

        AgentSnapshot {
            id: node.id.clone(),
            name: node.name.clone(),
            task: node.task.clone(),
            status: node.status.clone(),
            model_label,
            cost,
            tokens,
            latest_snippet,
            snippet_is_tool,
            running: is_node_running(node),
            failed: is_node_failed(node),
            stopped: node.stopped,
            elapsed,
            created,
            child_total,
            child_running,
            child_failed,
        }
    }

    fn snapshot_shell(shell: &ShellTask) -> ShellSnapshot {
        ShellSnapshot {
            id: shell.id.clone(),
            title: shell.title.clone(),
            command: shell.command.clone(),
            status: shell.status,
            elapsed: shell.elapsed(),
            started: shell.started,
            output: shell.output.clone(),
            truncated: shell.truncated,
            error: shell.error.clone(),
        }
    }

    /// Compact Inspector card matching Claude Desktop's right-rail Background tasks card:
    /// ONLY running background tasks for the active chat (shells, background subagents,
    /// active monitors/crons, active workflow). Clicking any item opens the full pane.
    pub(in crate::app) fn background_tasks_card(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let active = self.agents.active.clone();

        let running_shells: Vec<ShellSnapshot> = self
            .background_tasks
            .shells
            .iter()
            .filter(|s| {
                !active.is_empty()
                    && s.owner == active
                    && s.workflow_id.is_none()
                    && s.status.is_running()
            })
            .map(Self::snapshot_shell)
            .collect();
        let running_agents: Vec<AgentSnapshot> = self
            .agents
            .nodes
            .values()
            .filter(|n| {
                !active.is_empty()
                    && n.background
                    && n.workflow_id.is_none()
                    && n.factory_owner.is_none()
                    && n.parent.as_deref() == Some(active.as_str())
                    && is_node_running(n)
            })
            .map(|n| self.snapshot_agent(n))
            .collect();
        let running_workflows: Vec<(String, String, Duration, usize, usize)> = self
            .background_tasks
            .workflows
            .iter()
            .filter(|w| !active.is_empty() && w.owner == active && w.status.is_running())
            .map(|w| {
                let (total, done, _, _) = w.counts();
                (w.id.clone(), w.name.clone(), w.elapsed(), done, total)
            })
            .collect();
        let active_jobs: Vec<(String, String)> = if active.is_empty() {
            Vec::new()
        } else {
            self.automation
                .active_chat_jobs(&active)
                .into_iter()
                .map(|(id, name, _)| (id, name))
                .collect()
        };
        let active_workflow = self
            .inspector_workflow()
            .filter(|t| t.phase.active())
            .map(|t| {
                (
                    t.id.clone(),
                    t.objective.clone(),
                    t.phase.label().to_owned(),
                )
            });

        let (_, finished_count) = self.active_background_counts();
        let mut action = PanelAction::None;

        if running_shells.is_empty()
            && running_agents.is_empty()
            && running_workflows.is_empty()
            && active_jobs.is_empty()
            && active_workflow.is_none()
        {
            ui.label(theme::small(ui, "No active background tasks."));
        } else {
            let row_w = (ui.available_width() - 4.0).max(40.0);
            for (wf_id, wf_name, elapsed, done, total) in &running_workflows {
                ui.push_id(wf_id, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            if compact_stop_dot(ui, "Stop dynamic workflow").clicked() {
                                action = PanelAction::StopDynamicWorkflow(wf_id.clone());
                            }
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "{done}/{total} · {}",
                                    format_task_duration(*elapsed)
                                ))
                                .size(10.5)
                                .color(colors.muted),
                            );
                            ui.add_space(6.0);
                            let left_w = ui.available_width().max(20.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    icons::inline(ui, Icon::Agents, colors.accent);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(wf_name)
                                                    .size(11.5)
                                                    .color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(wf_name)
                                        .clicked()
                                    {
                                        action = PanelAction::OpenDynamicWorkflow;
                                    }
                                },
                            );
                        },
                    );
                });
            }
            for shell in &running_shells {
                ui.push_id(&shell.id, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            if compact_stop_dot(ui, "Stop background command").clicked() {
                                action = PanelAction::StopShell(shell.id.clone());
                            }
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format_task_duration(shell.elapsed))
                                    .size(10.5)
                                    .color(colors.muted),
                            );
                            ui.add_space(6.0);
                            let left_w = ui.available_width().max(20.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    icons::inline(ui, Icon::Terminal, colors.muted);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&shell.title)
                                                    .size(11.5)
                                                    .color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(&shell.title)
                                        .clicked()
                                    {
                                        action = PanelAction::ToggleShell(shell.id.clone());
                                    }
                                },
                            );
                        },
                    );
                });
            }
            for agent in &running_agents {
                ui.push_id(&agent.id, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            if compact_stop_dot(ui, "Stop background subagent").clicked() {
                                action = PanelAction::StopAgent(agent.id.clone());
                            }
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format_task_duration(agent.elapsed))
                                    .size(10.5)
                                    .color(colors.muted),
                            );
                            ui.add_space(6.0);
                            let left_w = ui.available_width().max(20.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    icons::inline(ui, Icon::Agents, colors.muted);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&agent.name)
                                                    .size(11.5)
                                                    .color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(&agent.name)
                                        .clicked()
                                    {
                                        action = PanelAction::OpenAgent(agent.id.clone());
                                    }
                                },
                            );
                        },
                    );
                });
            }
            for (job_id, job_name) in &active_jobs {
                ui.push_id(job_id, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            if compact_stop_dot(ui, "Pause job").clicked() {
                                action = PanelAction::PauseJob(job_id.clone());
                            }
                            ui.add_space(6.0);
                            let left_w = ui.available_width().max(20.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    icons::inline(ui, Icon::Clock, colors.muted);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(job_name)
                                                    .size(11.5)
                                                    .color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(job_name)
                                        .clicked()
                                    {
                                        action = PanelAction::OpenAutomation;
                                    }
                                },
                            );
                        },
                    );
                });
            }
            if let Some((wf_id, objective, phase)) = &active_workflow {
                let label = if objective.trim().is_empty() {
                    format!("Workflow · {phase}")
                } else {
                    objective.clone()
                };
                ui.horizontal(|ui| {
                    icons::inline(ui, Icon::Agents, colors.accent);
                    if ui
                        .add(
                            egui::Button::new(RichText::new(&label).size(11.5).color(colors.text))
                                .truncate()
                                .frame(false),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        action = PanelAction::OpenWorkflow(wf_id.clone());
                    }
                });
            }
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }

        if finished_count > 0 {
            ui.add_space(4.0);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(format!("{finished_count} finished ›"))
                            .size(11.0)
                            .color(colors.muted),
                    )
                    .frame(false),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.open_background_tasks_panel(None, None);
            }
        }

        match action {
            PanelAction::OpenAgent(id) => self.open_background_tasks_panel(Some(id), None),
            PanelAction::ToggleShell(id) => self.open_background_tasks_panel(None, Some(id)),
            PanelAction::StopShell(id) => {
                self.background_tasks.stop_shell(&id);
            }
            PanelAction::StopAgent(id) => self.stop_agent_tree(&id),
            PanelAction::StopDynamicWorkflow(id) => self.stop_dynamic_workflow(&id),
            PanelAction::OpenDynamicWorkflow => self.open_background_tasks_panel(None, None),
            PanelAction::PauseJob(id) => {
                let _ = self.change_job(&id, "pause");
            }
            PanelAction::OpenAutomation => self.open_automation(),
            PanelAction::OpenWorkflow(id) => self.open_task_from_board(id, None),
            _ => {}
        }
    }

    pub(in crate::app) fn open_background_tasks_panel(
        &mut self,
        agent: Option<String>,
        shell: Option<String>,
    ) {
        self.kanban.open = false;
        self.automation.open = false;
        self.files.close();
        self.inspector_panel = false;
        self.pr_pane.close();
        self.factory.open = false;
        if let Some(id) = agent {
            self.background_tasks.open_agent(id);
        } else if let Some(id) = shell {
            self.background_tasks.open_shell(id);
        } else {
            self.background_tasks.open_list();
        }
    }

    /// Dedicated right-side Background tasks pane (Claude Desktop parity):
    /// returns `true` when expanded to occupy the central area.
    pub(in crate::app) fn background_tasks_panel(&mut self, ctx: &egui::Context) -> bool {
        let colors = theme::palette(ctx);
        let expanded = self.background_tasks.expanded;
        let mut action = PanelAction::None;
        if expanded {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(colors.bg))
                .show(ctx, |ui| {
                    action = self.background_tasks_contents(ui);
                });
        } else {
            let available = ctx.available_rect();
            if available.width() < 700.0 {
                egui::TopBottomPanel::bottom("workspace-background-tasks-stack")
                    .default_height((available.height() * 0.45).clamp(160.0, 340.0))
                    .height_range(140.0..=(available.height() - 240.0).max(140.0))
                    .resizable(true)
                    .frame(egui::Frame::new().fill(colors.bg))
                    .show(ctx, |ui| {
                        ui.set_min_height(ui.available_height());
                        action = self.background_tasks_contents(ui);
                    });
            } else {
                egui::SidePanel::right("workspace-background-tasks-dock")
                    .default_width((available.width() * 0.44).clamp(320.0, 680.0))
                    .width_range(280.0..=(available.width() - 320.0).max(280.0))
                    .resizable(true)
                    .show_separator_line(true)
                    .frame(egui::Frame::new().fill(colors.bg))
                    .show(ctx, |ui| {
                        action = self.background_tasks_contents(ui);
                    });
            }
        }
        self.apply_panel_action(ctx, action);
        expanded
    }

    fn apply_panel_action(&mut self, ctx: &egui::Context, action: PanelAction) {
        match action {
            PanelAction::None => {}
            PanelAction::OpenAgent(id) => {
                self.background_tasks.selected_agent = Some(id);
            }
            PanelAction::BackToList => {
                self.background_tasks.selected_agent = None;
            }
            PanelAction::ToggleShell(id) => {
                if !self.background_tasks.expanded_shells.remove(&id) {
                    self.background_tasks.expanded_shells.insert(id);
                }
            }
            PanelAction::ToggleChildren(id) => {
                if !self.background_tasks.expanded_children.remove(&id) {
                    self.background_tasks.expanded_children.insert(id);
                }
            }
            PanelAction::ToggleBrief(id) => {
                if !self.background_tasks.expanded_brief.remove(&id) {
                    self.background_tasks.expanded_brief.insert(id);
                }
            }
            PanelAction::ToggleTools(id) => {
                if !self.background_tasks.expanded_tools.remove(&id) {
                    self.background_tasks.expanded_tools.insert(id);
                }
            }
            PanelAction::StopAgent(id) => self.stop_agent_tree(&id),
            PanelAction::StopShell(id) => {
                self.background_tasks.stop_shell(&id);
            }
            PanelAction::StopDynamicWorkflow(id) => self.stop_dynamic_workflow(&id),
            PanelAction::DismissWorkflowBudget(id) => {
                if let Some(wf) = self
                    .background_tasks
                    .workflows
                    .iter_mut()
                    .find(|w| w.id == id)
                {
                    wf.budget_dismissed = true;
                }
            }
            PanelAction::ToggleWorkflowPhase(wf_id, phase_idx) => {
                let key = (wf_id, phase_idx);
                if !self.background_tasks.expanded_workflow_phases.remove(&key) {
                    self.background_tasks.expanded_workflow_phases.insert(key);
                }
            }
            PanelAction::OpenWorkflow(id) => {
                self.background_tasks.open = false;
                self.open_task_from_board(id, None);
            }
            PanelAction::OpenDynamicWorkflow => {
                self.background_tasks.open_list();
            }
            PanelAction::OpenAutomation => {
                self.background_tasks.open = false;
                self.open_automation();
            }
            PanelAction::PauseJob(id) => {
                let _ = self.change_job(&id, "pause");
            }
            PanelAction::ClearFinished => self.clear_finished_background_tasks(),
            PanelAction::ToggleExpand => {
                self.background_tasks.expanded = !self.background_tasks.expanded;
            }
            PanelAction::Close => {
                self.background_tasks.open = false;
                self.background_tasks.expanded = false;
                self.background_tasks.selected_agent = None;
            }
            PanelAction::CopyText(text) => {
                ctx.copy_text(text);
                self.state.notice = Some("Copied background output.".into());
            }
        }
    }

    fn background_tasks_contents(&mut self, ui: &mut egui::Ui) -> PanelAction {
        let colors = theme::palette(ui.ctx());
        let mut action = PanelAction::None;
        let active = self.agents.active.clone();

        // Validate selected_agent still belongs to the active chat.
        if let Some(selected) = self.background_tasks.selected_agent.as_deref()
            && !self.is_background_agent_of(&active, selected)
        {
            self.background_tasks.selected_agent = None;
        }
        let (running_total, finished_total) = self.active_background_counts();
        if running_total > 0 {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }

        // Top pane header bar matching Pui's Changes/Files quiet pane chrome (42px exact height).
        egui::TopBottomPanel::top("bg-tasks-heading")
            .exact_height(42.0)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 0)))
            .show_inside(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    if icons::button(ui, Icon::Close, "Close Background tasks").clicked() {
                        action = PanelAction::Close;
                    }
                    let (exp_icon, exp_tip) = if self.background_tasks.expanded {
                        (Icon::Collapse, "Restore split view")
                    } else {
                        (Icon::Expand, "Expand Background tasks")
                    };
                    if icons::button(ui, exp_icon, exp_tip).clicked() {
                        action = PanelAction::ToggleExpand;
                    }
                    if finished_total > 0
                        && self.background_tasks.selected_agent.is_none()
                        && icons::button(ui, Icon::Trash, "Clear finished background tasks")
                            .clicked()
                    {
                        action = PanelAction::ClearFinished;
                    }
                    ui.add_space(5.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                        ui.spacing_mut().item_spacing.x = 7.0;
                        icons::inline(ui, Icon::Agents, colors.muted);
                        ui.add(
                            egui::Label::new(
                                RichText::new("Background tasks")
                                    .size(12.5)
                                    .strong()
                                    .color(colors.text),
                            )
                            .truncate(),
                        );
                    });
                });
            });

        let body_action = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(colors.bg))
            .show_inside(ui, |ui| self.background_tasks_body(ui, &active))
            .inner;
        if matches!(action, PanelAction::None) {
            action = body_action;
        }
        action
    }

    fn background_tasks_body(&mut self, ui: &mut egui::Ui, active: &str) -> PanelAction {
        let colors = theme::palette(ui.ctx());
        let mut action = PanelAction::None;

        if let Some(selected_id) = self.background_tasks.selected_agent.clone() {
            return self.background_agent_detail(ui, &selected_id);
        }

        // Gather top-level background tasks for `active`.
        let mut running_workflows = Vec::new();
        let mut finished_workflows = Vec::new();
        for wf in &self.background_tasks.workflows {
            if !active.is_empty() && wf.owner == active {
                if wf.status.is_running() {
                    running_workflows.push(wf.clone());
                } else {
                    finished_workflows.push(wf.clone());
                }
            }
        }
        running_workflows.sort_by_key(|w| std::cmp::Reverse(w.started));
        finished_workflows.sort_by_key(|w| std::cmp::Reverse(w.started));

        let mut running_agents = Vec::new();
        let mut finished_agents = Vec::new();
        for node in self.agents.nodes.values() {
            if !active.is_empty()
                && node.background
                && node.workflow_id.is_none()
                && node.factory_owner.is_none()
                && node.parent.as_deref() == Some(active)
            {
                let snap = self.snapshot_agent(node);
                if snap.running {
                    running_agents.push(snap);
                } else {
                    finished_agents.push(snap);
                }
            }
        }
        running_agents.sort_by_key(|a| std::cmp::Reverse(a.created));
        finished_agents.sort_by_key(|a| std::cmp::Reverse(a.created));

        let mut running_shells = Vec::new();
        let mut finished_shells = Vec::new();
        for shell in &self.background_tasks.shells {
            if !active.is_empty() && shell.owner == active && shell.workflow_id.is_none() {
                let snap = Self::snapshot_shell(shell);
                if snap.status.is_running() {
                    running_shells.push(snap);
                } else {
                    finished_shells.push(snap);
                }
            }
        }
        running_shells.sort_by_key(|s| std::cmp::Reverse(s.started));
        finished_shells.sort_by_key(|s| std::cmp::Reverse(s.started));

        let active_jobs: Vec<(String, String, String)> = if active.is_empty() {
            Vec::new()
        } else {
            self.automation.active_chat_jobs(active)
        };
        let active_workflow = self
            .inspector_workflow()
            .filter(|t| t.phase.active())
            .cloned();

        let has_any = !running_workflows.is_empty()
            || !finished_workflows.is_empty()
            || !running_agents.is_empty()
            || !finished_agents.is_empty()
            || !running_shells.is_empty()
            || !finished_shells.is_empty()
            || !active_jobs.is_empty()
            || active_workflow.is_some();

        egui::ScrollArea::vertical()
            .id_salt("bg-tasks-pane-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 4.0).max(80.0));
                        if !has_any {
                            ui.add_space(48.0);
                            ui.vertical_centered(|ui| {
                                icons::inline(ui, Icon::Agents, colors.dim);
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new("No background tasks yet")
                                        .size(13.0)
                                        .color(colors.text),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        "Workers, commands, and monitors started by this chat appear here.",
                                    )
                                    .size(11.0)
                                    .color(colors.dim),
                                );
                            });
                            return;
                        }

                        let running_count = running_workflows.len()
                            + running_agents.len()
                            + running_shells.len()
                            + active_jobs.len()
                            + usize::from(active_workflow.is_some());
                        if running_count > 0 {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Running")
                                        .size(11.5)
                                        .color(colors.muted),
                                );
                                ui.label(
                                    RichText::new(running_count.to_string())
                                        .size(11.0)
                                        .color(colors.dim),
                                );
                            });
                            ui.add_space(6.0);
                            for wf in &running_workflows {
                                let a = self.render_dynamic_workflow_card(ui, wf);
                                if matches!(action, PanelAction::None) {
                                    action = a;
                                }
                                ui.add_space(8.0);
                            }
                            for agent in &running_agents {
                                let a = self.render_agent_card(ui, agent, false);
                                if matches!(action, PanelAction::None) {
                                    action = a;
                                }
                                ui.add_space(8.0);
                            }
                            for shell in &running_shells {
                                let a = self.render_shell_card(ui, shell, false);
                                if matches!(action, PanelAction::None) {
                                    action = a;
                                }
                                ui.add_space(8.0);
                            }
                            for (job_id, name, sched) in &active_jobs {
                                let a = self.render_job_card(ui, job_id, name, sched);
                                if matches!(action, PanelAction::None) {
                                    action = a;
                                }
                                ui.add_space(8.0);
                            }
                            if let Some(task) = &active_workflow {
                                let a = self.render_verified_workflow_card(ui, task);
                                if matches!(action, PanelAction::None) {
                                    action = a;
                                }
                                ui.add_space(8.0);
                            }
                            ui.add_space(4.0);
                        }

                        let finished_count = finished_workflows.len()
                            + finished_agents.len()
                            + finished_shells.len();
                        if finished_count > 0 {
                            let header = ui
                                .horizontal(|ui| {
                                    let (chev, _) = ui.allocate_exact_size(
                                        Vec2::splat(12.0),
                                        Sense::hover(),
                                    );
                                    icons::chevron(
                                        ui,
                                        chev,
                                        self.background_tasks.finished_open,
                                        colors.dim,
                                    );
                                    ui.label(
                                        RichText::new("Finished")
                                            .size(11.5)
                                            .color(colors.muted),
                                    );
                                    ui.label(
                                        RichText::new(finished_count.to_string())
                                            .size(11.0)
                                            .color(colors.dim),
                                    );
                                })
                                .response
                                .interact(Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if header.clicked() {
                                self.background_tasks.finished_open =
                                    !self.background_tasks.finished_open;
                            }
                            if self.background_tasks.finished_open {
                                ui.add_space(6.0);
                                // Merge workflows, agents & shells by start time descending.
                                enum FinItem {
                                    Workflow(workflow::DynamicWorkflow),
                                    Agent(AgentSnapshot),
                                    Shell(ShellSnapshot),
                                }
                                let mut items: Vec<(SystemTime, FinItem)> = Vec::new();
                                for w in finished_workflows {
                                    items.push((w.started, FinItem::Workflow(w)));
                                }
                                for a in finished_agents {
                                    items.push((a.created, FinItem::Agent(a)));
                                }
                                for s in finished_shells {
                                    items.push((s.started, FinItem::Shell(s)));
                                }
                                items.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
                                for (_, item) in &items {
                                    let a = match item {
                                        FinItem::Workflow(wf) => {
                                            self.render_dynamic_workflow_card(ui, wf)
                                        }
                                        FinItem::Agent(agent) => {
                                            self.render_agent_card(ui, agent, false)
                                        }
                                        FinItem::Shell(shell) => {
                                            self.render_shell_card(ui, shell, false)
                                        }
                                    };
                                    if matches!(action, PanelAction::None) {
                                        action = a;
                                    }
                                    ui.add_space(8.0);
                                }
                            }
                        }
                    });
            });

        action
    }

    fn render_job_card(
        &self,
        ui: &mut egui::Ui,
        job_id: &str,
        name: &str,
        sched: &str,
    ) -> PanelAction {
        let colors = theme::palette(ui.ctx());
        let mut action = PanelAction::None;
        let rect_id = ui.make_persistent_id(("bg-card-rect", "job", job_id));
        let focus_id = ui.make_persistent_id(("bg-card-focus", "job", job_id));
        let show_actions = card_hover_hot(ui.ctx(), rect_id, focus_id);
        let mut any_focused = false;
        let frame_resp = egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(
                1.0_f32,
                if show_actions {
                    colors.muted.gamma_multiply(0.55)
                } else {
                    colors.border
                },
            ))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(job_id, |ui| {
                    let row_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if show_actions {
                                let stop_resp = card_hover_icon_button(ui, Icon::Stop, "Pause job");
                                any_focused |= stop_resp.has_focus();
                                if stop_resp.clicked() {
                                    action = PanelAction::PauseJob(job_id.to_owned());
                                }
                                let open_resp = card_hover_icon_button(
                                    ui,
                                    Icon::Expand,
                                    "Open full detail in Automations",
                                );
                                any_focused |= open_resp.has_focus();
                                if open_resp.clicked() {
                                    action = PanelAction::OpenAutomation;
                                }
                                ui.add_space(4.0);
                            }
                            ui.label(RichText::new(sched).size(11.0).color(colors.muted));
                            ui.add_space(8.0);
                            let left_w = ui.available_width().max(40.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    icons::inline(ui, Icon::Clock, colors.muted);
                                    let btn = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(name).size(12.5).color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(name);
                                    if btn.clicked() {
                                        action = PanelAction::OpenAutomation;
                                    }
                                },
                            );
                        },
                    );
                });
            });
        ui.ctx().data_mut(|d| {
            d.insert_temp(rect_id, frame_resp.response.rect);
            d.insert_temp(focus_id, any_focused);
        });
        action
    }

    fn render_dynamic_workflow_card(
        &self,
        ui: &mut egui::Ui,
        wf: &workflow::DynamicWorkflow,
    ) -> PanelAction {
        use crate::inline_visual::{WorkflowCellState, format_token_count};
        let colors = theme::palette(ui.ctx());
        let full_id = egui::Id::new(("bg-wf-full-detail", &wf.id));
        let full_detail = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(full_id))
            .unwrap_or(false);
        if full_detail {
            let mut action = PanelAction::None;
            ui.push_id(("wf-full", &wf.id), |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if card_hover_icon_button(ui, Icon::Collapse, "Switch to compact preview")
                            .clicked()
                        {
                            ui.ctx().data_mut(|d| d.insert_temp(full_id, false));
                        }
                    });
                });
                let wa = workflow_ui::render_dynamic_workflow_card(
                    ui,
                    wf,
                    &self.background_tasks.expanded_workflow_phases,
                );
                action = map_workflow_action(wa);
            });
            return action;
        }

        let mut action = PanelAction::None;
        let drawer_open = preview_drawer_open(ui.ctx(), "workflow", &wf.id, wf.status.is_running());
        let rect_id = ui.make_persistent_id(("bg-card-rect", "workflow", &wf.id));
        let focus_id = ui.make_persistent_id(("bg-card-focus", "workflow", &wf.id));
        let show_actions = card_hover_hot(ui.ctx(), rect_id, focus_id);
        let mut any_focused = false;
        let (total, done, running, failed) = wf.counts();
        let total_tokens = wf.total_tokens();

        let frame_resp = egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(
                1.0_f32,
                if show_actions {
                    colors.muted.gamma_multiply(0.55)
                } else {
                    colors.border
                },
            ))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(&wf.id, |ui| {
                    let row_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 24.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if show_actions {
                                if wf.status.is_running() {
                                    let stop_resp = card_hover_icon_button(
                                        ui,
                                        Icon::Stop,
                                        "Stop dynamic workflow",
                                    );
                                    any_focused |= stop_resp.has_focus();
                                    if stop_resp.clicked() {
                                        action = PanelAction::StopDynamicWorkflow(wf.id.clone());
                                    }
                                }
                                let open_resp = card_hover_icon_button(
                                    ui,
                                    Icon::Expand,
                                    "Open full workflow detail",
                                );
                                any_focused |= open_resp.has_focus();
                                if open_resp.clicked() {
                                    ui.ctx().data_mut(|d| d.insert_temp(full_id, true));
                                }
                                ui.add_space(4.0);
                            }
                            if wf.status == workflow::WorkflowStatus::Failed {
                                ui.label(RichText::new("Failed").size(11.0).color(colors.red));
                            } else if wf.status == workflow::WorkflowStatus::Stopped {
                                ui.label(RichText::new("Stopped").size(11.0).color(colors.dim));
                            } else {
                                ui.label(
                                    RichText::new(format_task_duration(wf.elapsed()))
                                        .size(11.0)
                                        .color(colors.muted),
                                );
                            }
                            ui.add_space(8.0);
                            let left_w = ui.available_width().max(40.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 24.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.spacing_mut().interact_size.y = 22.0;
                                    ui.spacing_mut().button_padding = egui::vec2(0.0, 0.0);
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (chev, chev_resp) =
                                        ui.allocate_exact_size(Vec2::splat(11.0), Sense::click());
                                    icons::chevron(ui, chev, drawer_open, colors.dim);
                                    let icon_color = if wf.status.is_running() {
                                        colors.accent
                                    } else if wf.status == workflow::WorkflowStatus::Failed {
                                        colors.red
                                    } else {
                                        colors.muted
                                    };
                                    icons::inline(ui, Icon::Board, icon_color);
                                    let title_resp = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&wf.name)
                                                    .size(12.5)
                                                    .color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(&wf.objective);
                                    if title_resp.double_clicked() {
                                        ui.ctx().data_mut(|d| d.insert_temp(full_id, true));
                                    } else if chev_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                        || title_resp.clicked()
                                    {
                                        set_preview_drawer_open(
                                            ui.ctx(),
                                            "workflow",
                                            &wf.id,
                                            !drawer_open,
                                        );
                                    }
                                },
                            );
                        },
                    );

                    if drawer_open {
                        ui.add_space(6.0);
                        let segments: Vec<(String, WorkflowCellState)> = wf
                            .phases
                            .iter()
                            .map(|phase| {
                                let (pt, pd, pr, pf) = phase.counts();
                                let st = if pr > 0 {
                                    WorkflowCellState::Running
                                } else if !phase.launched {
                                    WorkflowCellState::Pending
                                } else if pf > 0 && pd == 0 {
                                    WorkflowCellState::Error
                                } else if pd + pf >= pt && pt > 0 {
                                    if pf > 0 {
                                        WorkflowCellState::Error
                                    } else {
                                        WorkflowCellState::Done
                                    }
                                } else if wf.status == workflow::WorkflowStatus::Stopped {
                                    WorkflowCellState::Stopped
                                } else {
                                    WorkflowCellState::Done
                                };
                                (phase.title.clone(), st)
                            })
                            .collect();
                        paint_phase_progress_strip(ui, &segments);

                        // Compact phase label strip directly under the progress segments.
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            for (idx, (phase_title, st)) in segments.iter().enumerate() {
                                if idx > 0 {
                                    ui.label(RichText::new("·").size(10.0).color(colors.dim));
                                }
                                let tint = match st {
                                    WorkflowCellState::Running => colors.accent,
                                    WorkflowCellState::Error => colors.red,
                                    WorkflowCellState::Done => colors.muted,
                                    WorkflowCellState::Pending | WorkflowCellState::Stopped => {
                                        colors.dim
                                    }
                                };
                                ui.label(RichText::new(phase_title).size(10.5).color(tint));
                            }
                        });

                        // Active phase summary row (left: phase summary, right: counts + tokens).
                        ui.add_space(4.0);
                        let active_phase = wf
                            .phases
                            .get(wf.current_phase)
                            .or_else(|| wf.phases.last());
                        let left_summary = match active_phase {
                            Some(p) => format!(
                                "Phase {}/{} · {}",
                                p.index + 1,
                                wf.phases.len(),
                                p.title
                            ),
                            None => format!("{total} agents"),
                        };
                        let mut right_parts = Vec::new();
                        if running > 0 {
                            right_parts.push(format!("{running} running"));
                        }
                        right_parts.push(format!("{done}/{total} done"));
                        if failed > 0 {
                            right_parts.push(format!("{failed} failed"));
                        }
                        if total_tokens > 0 {
                            right_parts.push(format!("{} tok", format_token_count(total_tokens)));
                        }
                        let right_summary = right_parts.join(" · ");
                        let sum_w = ui.available_width();
                        ui.allocate_ui_with_layout(
                            Vec2::new(sum_w, 16.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.set_max_width(sum_w);
                                ui.label(
                                    RichText::new(&right_summary).size(10.5).color(colors.dim),
                                );
                                ui.add_space(6.0);
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&left_summary)
                                                .size(10.5)
                                                .color(colors.muted),
                                        )
                                        .truncate(),
                                    );
                                });
                            },
                        );

                        // Surface any failed agent errors inline so failures stay immediately visible.
                        for phase in &wf.phases {
                            for spec in &phase.agents {
                                if spec.state == WorkflowCellState::Error {
                                    let detail = spec
                                        .error
                                        .as_deref()
                                        .filter(|s| !s.trim().is_empty())
                                        .unwrap_or("failed");
                                    ui.add_space(3.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("{}: {}", spec.label, detail))
                                                .size(10.5)
                                                .color(colors.red),
                                        )
                                        .truncate(),
                                    );
                                }
                            }
                        }

                        if wf.show_budget_warning() {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(colors.amber.gamma_multiply(0.10))
                                .stroke(Stroke::new(1.0_f32, colors.amber.gamma_multiply(0.35)))
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let msg = if total_tokens > 0 {
                                            format!(
                                                "{total} agents scheduled ({} tokens used). Dynamic workflows can use your usage limit quickly — stop anytime.",
                                                format_token_count(total_tokens)
                                            )
                                        } else {
                                            format!(
                                                "{total} agents scheduled. Dynamic workflows can use your usage limit quickly — stop anytime."
                                            )
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(msg).size(10.5).color(colors.text),
                                            )
                                            .wrap(),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                            if icons::button(
                                                ui,
                                                Icon::Close,
                                                "Dismiss usage notice",
                                            )
                                            .clicked()
                                            {
                                                action =
                                                    PanelAction::DismissWorkflowBudget(wf.id.clone());
                                            }
                                        });
                                    });
                                });
                        }
                    }
                });
            });
        ui.ctx().data_mut(|d| {
            d.insert_temp(rect_id, frame_resp.response.rect);
            d.insert_temp(focus_id, any_focused);
        });
        action
    }

    fn render_verified_workflow_card(
        &self,
        ui: &mut egui::Ui,
        task: &crate::tasks::Task,
    ) -> PanelAction {
        use crate::inline_visual::WorkflowCellState;
        use crate::tasks::Phase;
        let colors = theme::palette(ui.ctx());
        let mut action = PanelAction::None;
        let drawer_open =
            preview_drawer_open(ui.ctx(), "verified-wf", &task.id, task.phase.active());
        let rect_id = ui.make_persistent_id(("bg-card-rect", "verified-wf", &task.id));
        let focus_id = ui.make_persistent_id(("bg-card-focus", "verified-wf", &task.id));
        let show_actions = card_hover_hot(ui.ctx(), rect_id, focus_id);
        let mut any_focused = false;
        let title = if task.objective.trim().is_empty() {
            "Verified workflow".to_owned()
        } else {
            task.objective.clone()
        };

        let frame_resp = egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(
                1.0_f32,
                if show_actions {
                    colors.muted.gamma_multiply(0.55)
                } else {
                    colors.border
                },
            ))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(("verified-wf", &task.id), |ui| {
                    let row_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 24.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if show_actions {
                                let open_resp = card_hover_icon_button(
                                    ui,
                                    Icon::Expand,
                                    "Open full workflow detail",
                                );
                                any_focused |= open_resp.has_focus();
                                if open_resp.clicked() {
                                    action = PanelAction::OpenWorkflow(task.id.clone());
                                }
                                ui.add_space(4.0);
                            }
                            ui.label(
                                RichText::new(task.phase.label())
                                    .size(11.0)
                                    .color(colors.muted),
                            );
                            ui.add_space(8.0);
                            let left_w = ui.available_width().max(40.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 24.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.spacing_mut().interact_size.y = 22.0;
                                    ui.spacing_mut().button_padding = egui::vec2(0.0, 0.0);
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (chev, chev_resp) =
                                        ui.allocate_exact_size(Vec2::splat(11.0), Sense::click());
                                    icons::chevron(ui, chev, drawer_open, colors.dim);
                                    icons::inline(
                                        ui,
                                        Icon::Branch,
                                        if task.phase.active() {
                                            colors.accent
                                        } else {
                                            colors.muted
                                        },
                                    );
                                    let title_resp = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&title).size(12.5).color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(&title);
                                    if title_resp.double_clicked() {
                                        action = PanelAction::OpenWorkflow(task.id.clone());
                                    } else if chev_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                        || title_resp.clicked()
                                    {
                                        set_preview_drawer_open(
                                            ui.ctx(),
                                            "verified-wf",
                                            &task.id,
                                            !drawer_open,
                                        );
                                    }
                                },
                            );
                        },
                    );

                    if drawer_open {
                        ui.add_space(6.0);
                        let active_idx = match task.phase {
                            Phase::Draft
                            | Phase::Proposing
                            | Phase::AwaitingApproval
                            | Phase::Preparing => 0,
                            Phase::Building | Phase::Capturing => 1,
                            Phase::Checking => 2,
                            Phase::Verifying => 3,
                            Phase::Ready | Phase::Accepted => 4,
                            Phase::Failed
                            | Phase::Blocked
                            | Phase::Interrupted
                            | Phase::Cancelled
                            | Phase::Stale => 2,
                        };
                        let is_failed = matches!(task.phase, Phase::Failed | Phase::Blocked);
                        let is_stopped =
                            matches!(task.phase, Phase::Cancelled | Phase::Interrupted);
                        let stage_names = ["Prepare", "Build", "Check", "Verify"];
                        let segments: Vec<(String, WorkflowCellState)> = stage_names
                            .iter()
                            .enumerate()
                            .map(|(i, label)| {
                                let st = if i < active_idx {
                                    WorkflowCellState::Done
                                } else if i == active_idx && active_idx < stage_names.len() {
                                    if is_failed {
                                        WorkflowCellState::Error
                                    } else if is_stopped {
                                        WorkflowCellState::Stopped
                                    } else {
                                        WorkflowCellState::Running
                                    }
                                } else {
                                    WorkflowCellState::Pending
                                };
                                ((*label).to_owned(), st)
                            })
                            .collect();
                        paint_phase_progress_strip(ui, &segments);
                        ui.add_space(4.0);
                        let cost = task.cost();
                        let cost_label = format_cost(cost);
                        let sum_w = ui.available_width();
                        ui.allocate_ui_with_layout(
                            Vec2::new(sum_w, 16.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.set_max_width(sum_w);
                                if !cost_label.is_empty() {
                                    ui.label(
                                        RichText::new(&cost_label).size(10.5).color(colors.dim),
                                    );
                                    ui.add_space(6.0);
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(task.phase.label())
                                                .size(10.5)
                                                .color(colors.muted),
                                        )
                                        .truncate(),
                                    );
                                });
                            },
                        );
                    }
                });
            });
        ui.ctx().data_mut(|d| {
            d.insert_temp(rect_id, frame_resp.response.rect);
            d.insert_temp(focus_id, any_focused);
        });
        action
    }

    fn render_agent_card(
        &self,
        ui: &mut egui::Ui,
        agent: &AgentSnapshot,
        nested: bool,
    ) -> PanelAction {
        let colors = theme::palette(ui.ctx());
        let mut action = PanelAction::None;
        let drawer_open = preview_drawer_open(ui.ctx(), "agent", &agent.id, agent.running);
        let rect_id = ui.make_persistent_id(("bg-card-rect", "agent", &agent.id));
        let focus_id = ui.make_persistent_id(("bg-card-focus", "agent", &agent.id));
        let show_actions = card_hover_hot(ui.ctx(), rect_id, focus_id);
        let mut any_focused = false;
        let fill = if nested { colors.bg } else { colors.surface };
        let frame_resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(
                1.0_f32,
                if show_actions {
                    colors.muted.gamma_multiply(0.55)
                } else {
                    colors.border
                },
            ))
            .corner_radius(if nested { 8.0 } else { 10.0 })
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(&agent.id, |ui| {
                    let row_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 24.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if show_actions {
                                if agent.running {
                                    let stop_resp = card_hover_icon_button(
                                        ui,
                                        Icon::Stop,
                                        "Stop background subagent",
                                    );
                                    any_focused |= stop_resp.has_focus();
                                    if stop_resp.clicked() {
                                        action = PanelAction::StopAgent(agent.id.clone());
                                    }
                                }
                                let open_resp = card_hover_icon_button(
                                    ui,
                                    Icon::Expand,
                                    "Open full detail",
                                );
                                any_focused |= open_resp.has_focus();
                                if open_resp.clicked() {
                                    action = PanelAction::OpenAgent(agent.id.clone());
                                }
                                ui.add_space(4.0);
                            }
                            if agent.running {
                                ui.label(
                                    RichText::new(format_task_duration(agent.elapsed))
                                        .size(11.0)
                                        .color(colors.muted),
                                );
                            } else if agent.failed {
                                ui.label(RichText::new("Failed").size(11.0).color(colors.red));
                            } else if agent.stopped {
                                ui.label(RichText::new("Stopped").size(11.0).color(colors.dim));
                            } else {
                                ui.label(
                                    RichText::new(format_task_duration(agent.elapsed))
                                        .size(11.0)
                                        .color(colors.muted),
                                );
                            }
                            ui.add_space(8.0);
                            let left_w = ui.available_width().max(40.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 24.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.spacing_mut().interact_size.y = 22.0;
                                    ui.spacing_mut().button_padding = egui::vec2(0.0, 0.0);
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (chev, chev_resp) =
                                        ui.allocate_exact_size(Vec2::splat(11.0), Sense::click());
                                    icons::chevron(ui, chev, drawer_open, colors.dim);
                                    let icon_color = if agent.running {
                                        colors.accent
                                    } else if agent.failed {
                                        colors.red
                                    } else {
                                        colors.muted
                                    };
                                    icons::inline(ui, Icon::Agents, icon_color);
                                    let title_resp = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&agent.name)
                                                    .size(12.5)
                                                    .color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "{} · Click to toggle preview · Double-click to open full detail",
                                            agent.name
                                        ));
                                    if title_resp.double_clicked() {
                                        action = PanelAction::OpenAgent(agent.id.clone());
                                    } else if chev_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                        || title_resp.clicked()
                                    {
                                        set_preview_drawer_open(
                                            ui.ctx(),
                                            "agent",
                                            &agent.id,
                                            !drawer_open,
                                        );
                                    }
                                },
                            );
                        },
                    );

                    // Inline expandable live preview drawer: latest assistant/tool snippet + model & cost.
                    if drawer_open {
                        let has_meta = !agent.model_label.is_empty()
                            || agent.cost > 0.0
                            || agent.tokens > 0;
                        if agent.latest_snippet.is_some() || has_meta {
                            ui.add_space(5.0);
                            egui::Frame::new()
                                .fill(if nested { colors.surface } else { colors.bg })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    colors.border.gamma_multiply(0.7),
                                ))
                                .corner_radius(6.0)
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if let Some(snippet) = &agent.latest_snippet {
                                        let mut rt = RichText::new(snippet).size(11.0).color(
                                            if agent.failed {
                                                colors.red
                                            } else if agent.snippet_is_tool && agent.running {
                                                colors.accent
                                            } else {
                                                colors.muted
                                            },
                                        );
                                        if agent.snippet_is_tool {
                                            rt = rt.monospace();
                                        }
                                        ui.add(egui::Label::new(rt).wrap());
                                    }
                                    if has_meta {
                                        if agent.latest_snippet.is_some() {
                                            ui.add_space(4.0);
                                        }
                                        let mut right_meta = Vec::new();
                                        let cost_str = format_cost(agent.cost);
                                        if !cost_str.is_empty() {
                                            right_meta.push(cost_str);
                                        }
                                        if agent.tokens > 0 {
                                            right_meta.push(format!(
                                                "{} tok",
                                                crate::inline_visual::format_token_count(
                                                    agent.tokens
                                                )
                                            ));
                                        }
                                        let right_text = right_meta.join(" · ");
                                        let meta_w = ui.available_width();
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(meta_w, 15.0),
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.set_max_width(meta_w);
                                                if !right_text.is_empty() {
                                                    ui.label(
                                                        RichText::new(&right_text)
                                                            .size(10.0)
                                                            .color(colors.dim),
                                                    );
                                                    ui.add_space(6.0);
                                                }
                                                ui.with_layout(
                                                    Layout::left_to_right(Align::Center),
                                                    |ui| {
                                                        if !agent.model_label.is_empty() {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(
                                                                        &agent.model_label,
                                                                    )
                                                                    .size(10.0)
                                                                    .color(colors.dim),
                                                                )
                                                                .truncate(),
                                                            );
                                                        }
                                                    },
                                                );
                                            },
                                        );
                                    }
                                });
                        }
                    }

                    // Nested child-tasks summary row (`> 4 tasks, 1 failed` / `> 5 tasks, 1 running`).
                    if agent.child_total > 0 {
                        ui.add_space(5.0);
                        ui.separator();
                        ui.add_space(3.0);
                        let expanded = self.background_tasks.expanded_children.contains(&agent.id);
                        let toggle = ui
                            .horizontal(|ui| {
                                let (chev, _) =
                                    ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                                icons::chevron(ui, chev, expanded, colors.dim);
                                let total_label = if agent.child_total == 1 {
                                    "1 task".to_owned()
                                } else {
                                    format!("{} tasks", agent.child_total)
                                };
                                ui.label(RichText::new(total_label).size(11.0).color(colors.muted));
                                if agent.child_running > 0 {
                                    ui.label(
                                        RichText::new(format!(", {} running", agent.child_running))
                                            .size(11.0)
                                            .color(colors.accent),
                                    );
                                }
                                if agent.child_failed > 0 {
                                    ui.label(
                                        RichText::new(format!(", {} failed", agent.child_failed))
                                            .size(11.0)
                                            .color(colors.red),
                                    );
                                }
                            })
                            .response
                            .interact(Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if toggle.clicked() {
                            action = PanelAction::ToggleChildren(agent.id.clone());
                        }
                        if expanded {
                            ui.add_space(6.0);
                            let child_action = self.render_nested_children(ui, &agent.id);
                            if matches!(action, PanelAction::None) {
                                action = child_action;
                            }
                        }
                    }
                });
            });
        ui.ctx().data_mut(|d| {
            d.insert_temp(rect_id, frame_resp.response.rect);
            d.insert_temp(focus_id, any_focused);
        });
        action
    }

    fn render_nested_children(&self, ui: &mut egui::Ui, parent_id: &str) -> PanelAction {
        let mut action = PanelAction::None;
        let mut child_agents: Vec<AgentSnapshot> = self
            .agents
            .nodes
            .values()
            .filter(|n| {
                n.background && n.factory_owner.is_none() && n.parent.as_deref() == Some(parent_id)
            })
            .map(|n| self.snapshot_agent(n))
            .collect();
        child_agents.sort_by_key(|a| std::cmp::Reverse(a.created));
        let mut child_shells: Vec<ShellSnapshot> = self
            .background_tasks
            .shells
            .iter()
            .filter(|s| s.owner == parent_id)
            .map(Self::snapshot_shell)
            .collect();
        child_shells.sort_by_key(|s| std::cmp::Reverse(s.started));

        ui.indent(("bg-children", parent_id), |ui| {
            for agent in &child_agents {
                let a = self.render_agent_card(ui, agent, true);
                if matches!(action, PanelAction::None) {
                    action = a;
                }
                ui.add_space(6.0);
            }
            for shell in &child_shells {
                let a = self.render_shell_card(ui, shell, true);
                if matches!(action, PanelAction::None) {
                    action = a;
                }
                ui.add_space(6.0);
            }
        });
        action
    }

    fn render_shell_card(
        &self,
        ui: &mut egui::Ui,
        shell: &ShellSnapshot,
        nested: bool,
    ) -> PanelAction {
        let colors = theme::palette(ui.ctx());
        let mut action = PanelAction::None;
        let full_expanded = self.background_tasks.expanded_shells.contains(&shell.id);
        let drawer_open =
            preview_drawer_open(ui.ctx(), "shell", &shell.id, shell.status.is_running());
        let rect_id = ui.make_persistent_id(("bg-card-rect", "shell", &shell.id));
        let focus_id = ui.make_persistent_id(("bg-card-focus", "shell", &shell.id));
        let show_actions = card_hover_hot(ui.ctx(), rect_id, focus_id);
        let mut any_focused = false;
        let fill = if nested { colors.bg } else { colors.surface };
        let frame_resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(
                1.0_f32,
                if show_actions {
                    colors.muted.gamma_multiply(0.55)
                } else {
                    colors.border
                },
            ))
            .corner_radius(if nested { 8.0 } else { 10.0 })
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(&shell.id, |ui| {
                    let row_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_max_width(row_w);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if show_actions {
                                if shell.status.is_running() {
                                    let stop_resp = card_hover_icon_button(
                                        ui,
                                        Icon::Stop,
                                        "Stop background command",
                                    );
                                    any_focused |= stop_resp.has_focus();
                                    if stop_resp.clicked() {
                                        action = PanelAction::StopShell(shell.id.clone());
                                    }
                                }
                                let (open_icon, open_tip) = if full_expanded {
                                    (Icon::Collapse, "Collapse full detail")
                                } else {
                                    (Icon::Expand, "Open full detail")
                                };
                                let open_resp = card_hover_icon_button(ui, open_icon, open_tip);
                                any_focused |= open_resp.has_focus();
                                if open_resp.clicked() {
                                    action = PanelAction::ToggleShell(shell.id.clone());
                                }
                                ui.add_space(4.0);
                            }
                            match shell.status {
                                ShellStatus::Running | ShellStatus::Completed => {
                                    ui.label(
                                        RichText::new(format_task_duration(shell.elapsed))
                                            .size(11.0)
                                            .color(colors.muted),
                                    );
                                }
                                ShellStatus::Failed(_) => {
                                    ui.label(RichText::new("Failed").size(11.0).color(colors.red));
                                }
                                ShellStatus::Stopped => {
                                    ui.label(RichText::new("Stopped").size(11.0).color(colors.dim));
                                }
                            }
                            ui.add_space(8.0);
                            let left_w = ui.available_width().max(40.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.spacing_mut().interact_size.y = 22.0;
                                    ui.spacing_mut().button_padding = egui::vec2(0.0, 0.0);
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let is_open = full_expanded || drawer_open;
                                    let (chev, chev_resp) =
                                        ui.allocate_exact_size(Vec2::splat(11.0), Sense::click());
                                    icons::chevron(ui, chev, is_open, colors.dim);
                                    let icon_color = match shell.status {
                                        ShellStatus::Running => colors.accent,
                                        ShellStatus::Failed(_) => colors.red,
                                        ShellStatus::Completed | ShellStatus::Stopped => {
                                            colors.muted
                                        }
                                    };
                                    icons::inline(ui, Icon::Terminal, icon_color);
                                    let title_resp = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&shell.title)
                                                    .size(12.5)
                                                    .color(colors.text),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "{} · Click to toggle preview · Double-click for full output",
                                            shell.command
                                        ));
                                    if title_resp.double_clicked() {
                                        action = PanelAction::ToggleShell(shell.id.clone());
                                    } else if chev_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                        || title_resp.clicked()
                                    {
                                        if full_expanded {
                                            action = PanelAction::ToggleShell(shell.id.clone());
                                        } else {
                                            set_preview_drawer_open(
                                                ui.ctx(),
                                                "shell",
                                                &shell.id,
                                                !drawer_open,
                                            );
                                        }
                                    }
                                },
                            );
                        },
                    );
                    if full_expanded {
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&shell.command)
                                        .monospace()
                                        .size(10.5)
                                        .color(colors.muted),
                                )
                                .wrap(),
                            );
                            if !shell.output.is_empty() {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icons::button(ui, Icon::Copy, "Copy output").clicked() {
                                        action = PanelAction::CopyText(shell.output.clone());
                                    }
                                });
                            }
                        });
                        if let Some(error) = &shell.error {
                            ui.add_space(4.0);
                            ui.label(RichText::new(error).size(11.0).color(colors.red));
                        }
                        if shell.truncated {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new("(Earlier output truncated)")
                                    .size(10.0)
                                    .color(colors.dim),
                            );
                        }
                        ui.add_space(4.0);
                        egui::Frame::new()
                            .fill(colors.bg)
                            .stroke(Stroke::new(1.0_f32, colors.border))
                            .corner_radius(6.0)
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .id_salt(("bg-shell-out", &shell.id))
                                    .max_height(220.0)
                                    .stick_to_bottom(shell.status.is_running())
                                    .show(ui, |ui| {
                                        let body = if shell.output.is_empty() {
                                            if shell.status.is_running() {
                                                "Running… (no output yet)"
                                            } else {
                                                "(No output)"
                                            }
                                        } else {
                                            shell.output.as_str()
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(body).monospace().size(10.5).color(
                                                    if shell.output.is_empty() {
                                                        colors.dim
                                                    } else {
                                                        colors.text
                                                    },
                                                ),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                    });
                            });
                    } else if drawer_open {
                        // Inline expandable live preview drawer: last 4 non-empty lines in monospace.
                        let tail = shell_preview_lines(&shell.output, 4);
                        ui.add_space(5.0);
                        egui::Frame::new()
                            .fill(if nested { colors.surface } else { colors.bg })
                            .stroke(Stroke::new(
                                1.0_f32,
                                colors.border.gamma_multiply(0.7),
                            ))
                            .corner_radius(6.0)
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 1.5;
                                if let Some(error) = &shell.error {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(error)
                                                .monospace()
                                                .size(10.0)
                                                .color(colors.red),
                                        )
                                        .truncate(),
                                    );
                                }
                                if tail.is_empty() {
                                    let placeholder = if shell.status.is_running() {
                                        "Running… (waiting for output)"
                                    } else {
                                        "(No output)"
                                    };
                                    ui.label(
                                        RichText::new(placeholder)
                                            .monospace()
                                            .size(10.0)
                                            .color(colors.dim),
                                    );
                                } else {
                                    for line in tail {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line)
                                                    .monospace()
                                                    .size(10.0)
                                                    .color(colors.muted),
                                            )
                                            .truncate(),
                                        );
                                    }
                                }
                            });
                    }
                });
            });
        ui.ctx().data_mut(|d| {
            d.insert_temp(rect_id, frame_resp.response.rect);
            d.insert_temp(focus_id, any_focused);
        });
        action
    }

    /// Detail view for a single background subagent (matches Claude Desktop screenshot 3):
    /// `< Title`, collapsible prompt brief card, `Model ...`, expandable tool summary,
    /// latest status/assistant response, and nested child background tasks.
    fn background_agent_detail(&self, ui: &mut egui::Ui, id: &str) -> PanelAction {
        let colors = theme::palette(ui.ctx());
        let Some(node) = self.agents.nodes.get(id) else {
            return PanelAction::BackToList;
        };
        let agent = self.snapshot_agent(node);
        let mut action = PanelAction::None;

        let outer_width = ui.available_width().max(120.0);
        egui::ScrollArea::vertical()
            .id_salt(("bg-agent-detail", id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(outer_width);
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        let inner_width = (outer_width - 36.0).max(80.0);
                        ui.set_width(inner_width);
                        ui.set_max_width(inner_width);

                        // Back navigation header (`<  Title` + right-aligned elapsed / Stop).
                        ui.horizontal(|ui| {
                            ui.set_max_width(inner_width);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("‹").size(16.0).color(colors.muted),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Back to Background tasks")
                                .clicked()
                            {
                                action = PanelAction::BackToList;
                            }
                            let title_max = (ui.available_width() - 84.0).max(40.0);
                            ui.scope(|ui| {
                                ui.set_max_width(title_max);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&agent.name).size(13.0).color(colors.text),
                                    )
                                    .truncate(),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if agent.running {
                                    if stop_square_button(ui, "Stop background subagent").clicked()
                                    {
                                        action = PanelAction::StopAgent(agent.id.clone());
                                    }
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(format_task_duration(agent.elapsed))
                                            .size(11.5)
                                            .color(colors.muted),
                                    );
                                } else if agent.failed {
                                    ui.label(RichText::new("Failed").size(11.5).color(colors.red));
                                } else if agent.stopped {
                                    ui.label(RichText::new("Stopped").size(11.5).color(colors.dim));
                                } else {
                                    ui.label(
                                        RichText::new(format_task_duration(agent.elapsed))
                                            .size(11.5)
                                            .color(colors.muted),
                                    );
                                }
                            });
                        });
                        ui.add_space(10.0);

                        // Prompt brief card with Show more / Show less.
                        let brief_expanded =
                            self.background_tasks.expanded_brief.contains(&agent.id);
                        let long_brief =
                            agent.task.chars().count() > 420 || agent.task.lines().count() > 7;
                        let brief_text: String = if brief_expanded || !long_brief {
                            agent.task.clone()
                        } else {
                            let cut: String = agent.task.chars().take(420).collect();
                            format!("{cut}…")
                        };
                        egui::Frame::new()
                            .fill(colors.surface)
                            .stroke(Stroke::new(1.0_f32, colors.border))
                            .corner_radius(10.0)
                            .inner_margin(egui::Margin::symmetric(14, 12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&brief_text).size(12.0).color(colors.text),
                                    )
                                    .selectable(true)
                                    .wrap(),
                                );
                                if long_brief {
                                    ui.add_space(6.0);
                                    let toggle_label = if brief_expanded {
                                        "Show less"
                                    } else {
                                        "Show more"
                                    };
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(toggle_label)
                                                    .size(11.5)
                                                    .color(colors.muted),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        action = PanelAction::ToggleBrief(agent.id.clone());
                                    }
                                }
                            });
                        ui.add_space(12.0);

                        // Model line.
                        if !agent.model_label.is_empty() {
                            ui.label(
                                RichText::new(format!("Model {}", agent.model_label))
                                    .size(11.5)
                                    .color(colors.dim),
                            );
                            ui.add_space(8.0);
                        }

                        // Expandable tool-call activity summary (`Ran 24 commands, read 11 files… >`).
                        let mut tool_total = 0usize;
                        let mut failed_tools = 0usize;
                        let mut latest_text: Option<String> = None;
                        let mut latest_thinking: Option<String> = None;
                        let mut active_tool_desc: Option<String> = None;
                        let mut state_error: Option<String> = None;
                        if let Some(chat) = self.agents.parked.get(id) {
                            let summary = summarize_agent_tools(&chat.state);
                            tool_total = summary.total;
                            failed_tools = summary.failed;
                            let tools_expanded =
                                self.background_tasks.expanded_tools.contains(&agent.id);
                            let suffix = if summary.total > 0 {
                                if tools_expanded { " ⌄" } else { " ›" }
                            } else {
                                ""
                            };
                            let resp = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("{}{}", summary.line, suffix))
                                            .size(12.0)
                                            .color(colors.muted),
                                    )
                                    .wrap()
                                    .frame(false),
                                )
                                .on_hover_cursor(if summary.total > 0 {
                                    egui::CursorIcon::PointingHand
                                } else {
                                    egui::CursorIcon::Default
                                });
                            if summary.total > 0 && resp.clicked() {
                                action = PanelAction::ToggleTools(agent.id.clone());
                            }
                            if tools_expanded && summary.total > 0 {
                                ui.add_space(6.0);
                                egui::Frame::new()
                                    .fill(colors.surface)
                                    .stroke(Stroke::new(1.0_f32, colors.border))
                                    .corner_radius(8.0)
                                    .inner_margin(egui::Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        let row_w = (inner_width - 22.0).max(60.0);
                                        ui.set_width(row_w);
                                        ui.set_max_width(row_w);
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        for tool in
                                            chat.state.messages.iter().flat_map(|m| &m.tools)
                                        {
                                            let full_label = format_agent_tool_label(
                                                tool,
                                                node,
                                                &self.prefs.cwd,
                                                false,
                                            );
                                            let short_label = format_agent_tool_label(
                                                tool,
                                                node,
                                                &self.prefs.cwd,
                                                true,
                                            );
                                            let text_color = if tool.failed {
                                                colors.red
                                            } else if !tool.finished {
                                                colors.accent
                                            } else {
                                                colors.muted
                                            };
                                            let right_status = if let Some(ms) = tool.duration_ms {
                                                Some((
                                                    format_task_duration(Duration::from_millis(ms)),
                                                    colors.dim,
                                                ))
                                            } else if !tool.finished {
                                                Some(("running".to_owned(), colors.accent))
                                            } else {
                                                None
                                            };
                                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                                egui::vec2(row_w, 18.0),
                                                Sense::hover(),
                                            );
                                            if !ui.is_rect_visible(row_rect) {
                                                continue;
                                            }
                                            let mut right_reserved = 0.0_f32;
                                            if let Some((status_str, status_color)) = right_status {
                                                let galley = ui.painter().layout_no_wrap(
                                                    status_str,
                                                    FontId::proportional(10.0),
                                                    status_color,
                                                );
                                                right_reserved = galley.size().x + 8.0;
                                                let pos = egui::pos2(
                                                    row_rect.right() - galley.size().x,
                                                    row_rect.center().y - galley.size().y * 0.5,
                                                );
                                                ui.painter().galley(pos, galley, status_color);
                                            }
                                            let label_max_w = (row_w - right_reserved).max(24.0);
                                            let mut job = egui::text::LayoutJob::single_section(
                                                short_label,
                                                egui::TextFormat {
                                                    font_id: FontId::monospace(10.5),
                                                    color: text_color,
                                                    ..Default::default()
                                                },
                                            );
                                            job.wrap = egui::text::TextWrapping {
                                                max_width: label_max_w,
                                                max_rows: 1,
                                                break_anywhere: true,
                                                overflow_character: Some('…'),
                                            };
                                            let galley = ui.fonts(|f| f.layout_job(job));
                                            let pos = egui::pos2(
                                                row_rect.left(),
                                                row_rect.center().y - galley.size().y * 0.5,
                                            );
                                            ui.painter().galley(pos, galley, text_color);
                                            row_resp.on_hover_text(full_label);
                                        }
                                    });
                            }
                            ui.add_space(10.0);

                            let prose_parts: Vec<&str> = chat
                                .state
                                .messages
                                .iter()
                                .filter(|m| m.role == "assistant")
                                .map(|m| m.text.trim())
                                .filter(|t| !t.is_empty())
                                .collect();
                            if !prose_parts.is_empty() {
                                latest_text = Some(prose_parts.join("\n\n"));
                            }
                            latest_thinking = chat
                                .state
                                .messages
                                .iter()
                                .rev()
                                .filter(|m| m.role == "assistant")
                                .map(|m| m.thinking.trim())
                                .find(|t| !t.is_empty())
                                .map(latest_thinking_excerpt);
                            active_tool_desc = chat
                                .state
                                .messages
                                .iter()
                                .flat_map(|m| &m.tools)
                                .rev()
                                .find(|t| !t.finished)
                                .map(|t| format_agent_tool_label(t, node, &self.prefs.cwd, true));
                            state_error = chat
                                .state
                                .error
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned);
                        }

                        let reply_text = latest_text.or_else(|| {
                            node.result
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                        });
                        let error_notice = node
                            .failure
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .or(state_error);

                        // Subtle tinted warning/error callout above the result when tool calls
                        // failed or the agent reported an error notice.
                        if failed_tools > 0 || error_notice.is_some() {
                            let is_error = error_notice.is_some();
                            let tint = if is_error { colors.red } else { colors.amber };
                            egui::Frame::new()
                                .fill(tint.gamma_multiply(0.10))
                                .stroke(Stroke::new(1.0_f32, tint.gamma_multiply(0.35)))
                                .corner_radius(7.0)
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    let banner_w = (inner_width - 22.0).max(60.0);
                                    ui.set_width(banner_w);
                                    ui.set_max_width(banner_w);
                                    if let Some(err) = error_notice.as_deref() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(err).size(11.5).color(colors.red),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                    }
                                    if failed_tools > 0 {
                                        if error_notice.is_some() {
                                            ui.add_space(3.0);
                                        }
                                        let notice = if failed_tools == 1 {
                                            "1 tool call failed during this run.".to_owned()
                                        } else {
                                            format!(
                                                "{failed_tools} tool calls failed during this run."
                                            )
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(notice).size(11.0).color(
                                                    if is_error {
                                                        colors.muted
                                                    } else {
                                                        colors.amber
                                                    },
                                                ),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                            ui.add_space(10.0);
                        }

                        // Live reasoning / active-step card while running so the user always sees
                        // what the subagent is investigating even before its final prose turn.
                        if agent.running
                            && (latest_thinking.is_some() || active_tool_desc.is_some())
                        {
                            egui::Frame::new()
                                .fill(colors.surface)
                                .stroke(Stroke::new(1.0_f32, colors.border))
                                .corner_radius(8.0)
                                .inner_margin(egui::Margin::symmetric(12, 9))
                                .show(ui, |ui| {
                                    let card_w = (inner_width - 26.0).max(60.0);
                                    ui.set_width(card_w);
                                    ui.set_max_width(card_w);
                                    let header = if let Some(active) = active_tool_desc.as_deref() {
                                        format!("Running · {active}")
                                    } else {
                                        "Thinking…".to_owned()
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(header).size(11.0).color(colors.accent),
                                        )
                                        .truncate(),
                                    );
                                    if let Some(thinking) = latest_thinking.as_deref() {
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(thinking)
                                                    .size(11.5)
                                                    .color(colors.muted),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                    }
                                });
                            if reply_text.is_some() {
                                ui.add_space(10.0);
                            }
                        }

                        // Assistant response rendered with Pui's Markdown renderer, or clean
                        // Claude-style empty/terminal fallback.
                        if let Some(text) = reply_text.as_deref() {
                            crate::markdown::show_reply_with_media(
                                ui,
                                text,
                                ("bg-agent-detail-reply", &agent.id),
                                None,
                            );
                        } else if agent.failed {
                            ui.label(
                                RichText::new("No result. The agent failed.")
                                    .size(12.0)
                                    .color(colors.muted),
                            );
                        } else if agent.stopped {
                            ui.label(
                                RichText::new("No result. The agent was stopped.")
                                    .size(12.0)
                                    .color(colors.muted),
                            );
                        } else if agent.running {
                            if latest_thinking.is_none() && active_tool_desc.is_none() {
                                if tool_total > 0 && !agent.status.trim().is_empty() {
                                    ui.label(
                                        RichText::new(&agent.status).size(12.0).color(colors.muted),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("No activity yet")
                                            .size(12.0)
                                            .color(colors.dim),
                                    );
                                }
                            }
                        } else {
                            ui.label(
                                RichText::new("No activity yet")
                                    .size(12.0)
                                    .color(colors.dim),
                            );
                        }

                        // Claude-style stats footer when finished/settled.
                        if !agent.running {
                            let tokens = self.agent_tokens_for(&agent.id);
                            let mut stats = Vec::new();
                            if tool_total > 0 {
                                stats.push(if tool_total == 1 {
                                    "1 tool use".to_owned()
                                } else {
                                    format!("{tool_total} tool uses")
                                });
                            }
                            if tokens > 0 {
                                stats.push(format!(
                                    "{} tokens",
                                    crate::inline_visual::format_token_count(tokens)
                                ));
                            }
                            stats.push(format_task_duration(agent.elapsed));
                            ui.add_space(12.0);
                            ui.separator();
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(stats.join(" · "))
                                    .size(11.0)
                                    .color(colors.dim),
                            );
                        }

                        // Nested child background tasks launched by this subagent.
                        if agent.child_total > 0 {
                            ui.add_space(14.0);
                            ui.separator();
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!("Child tasks ({})", agent.child_total))
                                    .size(11.5)
                                    .color(colors.muted),
                            );
                            ui.add_space(6.0);
                            let child_action = self.render_nested_children(ui, &agent.id);
                            if matches!(action, PanelAction::None) {
                                action = child_action;
                            }
                        }
                    });
            });

        action
    }
}
