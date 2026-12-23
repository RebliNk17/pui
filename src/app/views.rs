use super::*;
mod panels;
pub(super) use panels::DETAILS_MIN_WIDTH;

/// Shared unified titlebar height across the sidebar header and workspace top bar.
pub(super) const TOP_BAR_HEIGHT: f32 = 46.0;
pub(super) const SESSION_DETAILS_PANE: &str = "session-details-sized-v1";

impl Pui {
    pub(super) fn top_bar(&mut self, ctx: &egui::Context) {
        let colors = crate::theme::palette(ctx);
        let mut notifications_button = None;
        egui::TopBottomPanel::top("workspace-bar-v2")
            .exact_height(TOP_BAR_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(colors.bg)
                    .inner_margin(egui::Margin::symmetric(16, 0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // Keep the titlebar on the exact same vertical line when the
                    // sidebar is hidden by offsetting horizontally past macOS traffic lights.
                    #[cfg(target_os = "macos")]
                    if self.prefs.hide_sidebar {
                        ui.add_space((78.0 / ctx.zoom_factor() - 16.0).max(0.0));
                    }
                    let toggle = icons::button(
                        ui,
                        Icon::Sidebar,
                        if self.prefs.hide_sidebar {
                            "Show sessions · ⌘B"
                        } else {
                            "Hide sessions · ⌘B"
                        },
                    );
                    #[cfg(test)]
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::new("workspace-sidebar-toggle"), toggle.rect);
                    });
                    if toggle.clicked() {
                        self.prefs.hide_sidebar = !self.prefs.hide_sidebar;
                    }
                    if self.prefs.hide_sidebar {
                        if icons::button(ui, Icon::Plus, "New chat · ⌘N").clicked() {
                            self.start_chat_in(self.prefs.cwd.clone());
                        }
                        self.attention_button(ui);
                    }
                    let narrow = ui.available_width() < 520.0;
                    let has_pr_chip = self.active_bound_pr().is_some() || self.pr_pane.open;
                    let right_reserve = if narrow {
                        68.0
                    } else if has_pr_chip {
                        270.0
                    } else {
                        216.0
                    };
                    if self.factory.open {
                        // Factory actions live in the workspace titlebar, not in a
                        // second breadcrumb/header. Keep global destinations in Views.
                        let width = (ui.available_width() - 150.).max(24.);
                        self.navigation_header(ui, width);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 3.;
                            ui.spacing_mut().interact_size.y = 26.;
                            notifications_button = Some(self.notifications_button(ui));
                            self.compact_view_menu_icon(ui);
                            ui.add_enabled_ui(self.factory.storage_blocked().is_none(), |ui| {
                                self.factory_toolbar(ui)
                            });
                        });
                        return;
                    }
                    let width = (ui.available_width() - right_reserve).max(40.0);
                    self.navigation_header(ui, width);
                    if narrow {
                        self.compact_view_menu(ui);
                        return;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        if self.loading_chat {
                            ui.label(
                                RichText::new(if self.preview_partial {
                                    "Loading full chat…"
                                } else {
                                    "Connecting…"
                                })
                                .size(10.0)
                                .color(colors.dim),
                            );
                        }
                        notifications_button = Some(self.notifications_button(ui));
                        // Hairline divider between workspace tools and notifications.
                        let (sep, _) = ui.allocate_exact_size(Vec2::new(7.0, 16.0), Sense::hover());
                        ui.painter().vline(
                            sep.center().x,
                            sep.y_range(),
                            Stroke::new(1.0, colors.border.gamma_multiply(0.7)),
                        );
                        let response = icons::toggle_button(
                            ui,
                            Icon::Terminal,
                            "Terminal · current project",
                            self.terminals.is_open(),
                        );
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(
                                egui::Id::new("terminal-toolbar-button"),
                                response.rect,
                            )
                        });
                        if response.clicked() {
                            self.kanban.open = false;
                            self.factory.open = false;
                            self.automation.open = false;
                            self.terminals.toggle(ctx, &self.prefs.cwd, self.demo);
                            self.focus_composer = !self.terminals.is_open();
                        }
                        let response = icons::toggle_button(
                            ui,
                            Icon::Globe,
                            "Browser",
                            self.files.browser_open(),
                        );
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(egui::Id::new("browser-toolbar-button"), response.rect)
                        });
                        if response.clicked() {
                            self.kanban.open = false;
                            self.factory.open = false;
                            self.automation.open = false;
                            self.diff_rx = None; // explicit navigation abandons the pending review open
                            self.files.toggle_browser(ctx, &self.prefs.cwd);
                            self.inspector_panel = false;
                            self.background_tasks.open = false;
                            self.pr_pane.close();
                        }
                        let files_or_changes_open = self.files.files_open() || self.inspector_panel;
                        let response = icons::toggle_button(
                            ui,
                            Icon::Folder,
                            "Files & Changes",
                            files_or_changes_open,
                        );
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(egui::Id::new("files-toolbar-button"), response.rect)
                        });
                        if response.clicked() {
                            self.kanban.open = false;
                            self.factory.open = false;
                            self.automation.open = false;
                            self.diff_rx = None;
                            self.inspector_panel = false;
                            self.files.toggle(ctx, &self.prefs.cwd);
                            self.background_tasks.open = false;
                            self.pr_pane.close();
                            if self.files.files_open() {
                                self.changes.invalidate();
                                self.refresh_workspace();
                            }
                        }
                        let (bg_running, bg_finished) = self.active_background_counts();
                        let bg_tip = if bg_running > 0 {
                            format!("Background tasks · {bg_running} running")
                        } else if bg_finished > 0 {
                            format!("Background tasks · {bg_finished} finished")
                        } else {
                            "Background tasks".into()
                        };
                        let response = icons::toggle_button(
                            ui,
                            Icon::Agents,
                            &bg_tip,
                            self.background_tasks.open,
                        );
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(
                                egui::Id::new("bg-tasks-toolbar-button"),
                                response.rect,
                            )
                        });
                        if !self.background_tasks.open && bg_running > 0 {
                            ui.painter().circle_filled(
                                response.rect.right_top() + egui::vec2(-5.0, 5.0),
                                3.0,
                                colors.accent,
                            );
                        }
                        if response.clicked() {
                            self.toggle_background_tasks_from_toolbar(ctx);
                        }
                        let details_active = self.details_panel_visible(ctx);
                        let response = icons::toggle_button(
                            ui,
                            Icon::Details,
                            "Session details · ⌘I",
                            details_active,
                        );
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(egui::Id::new("details-toolbar-button"), response.rect)
                        });
                        if response.clicked() {
                            self.toggle_details_from_toolbar(ctx);
                        }
                        response.context_menu(|ui| self.prefs.cards.menu(ui));
                        // Pull request tab is hidden completely when the active chat has no PR.
                        if let Some((num, auto_fix)) =
                            self.active_bound_pr().map(|b| (b.number, b.auto_fix))
                        {
                            self.pr_toolbar_chip(ui, num, auto_fix);
                        } else if self.pr_pane.open {
                            let response =
                                icons::toggle_button(ui, Icon::Branch, "Pull request", true);
                            if response.clicked() {
                                self.pr_pane.close();
                            }
                        }
                    });
                });
            });
        if let Some(button) = notifications_button {
            self.notifications_popup(&button);
        }
        self.split_view_picker_popup(ctx);
    }

    pub(super) fn inspector(&mut self, ctx: &egui::Context) {
        let colors = crate::theme::palette(ctx);
        egui::SidePanel::right(SESSION_DETAILS_PANE)
            .default_width(300.0)
            .width_range(220.0..=(ctx.available_rect().width() - 320.0).clamp(220.0, 600.0))
            .resizable(true)
            .constrain_content_width(true)
            .show_separator_line(true)
            .frame(
                egui::Frame::new()
                    .fill(colors.bg)
                    .inner_margin(egui::Margin {
                        left: 14,
                        right: 10,
                        top: 10,
                        bottom: 12,
                    }),
            )
            .show(ctx, |ui| {
                // Only dragging the edge may resize this pane, never its contents.
                let rect = ui.available_rect_before_wrap();
                let mut contents = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(Layout::top_down(Align::Min)),
                );
                self.inspector_contents(&mut contents);
                ui.advance_cursor_after_rect(rect);
            });
    }

    pub(super) fn inspector_contents(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let colors = theme::palette(&ctx);
        egui::ScrollArea::vertical()
                    .id_salt("floating-cards")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Keep floating scrollbar handles clear of section contents.
                        ui.set_width((ui.available_width() - 12.0).max(0.0));
                        let task = self
                            .tasks
                            .open
                            .then(|| self.tasks.current().cloned())
                            .flatten();
                        let status = task
                            .as_ref()
                            .map(|t| t.phase.label())
                            .unwrap_or_else(|| self.run_label().0);
                        let task_outputs = task
                            .as_ref()
                            .and_then(|t| t.latest())
                            .map(|a| a.changes.clone())
                            .unwrap_or_default();
                        let workflow_summary = self
                            .inspector_workflow()
                            .map(|t| t.phase.label())
                            .unwrap_or("")
                            .to_owned();
                        let connectors = load_mcp_connectors(&self.prefs.cwd, &self.state.diagnostics);
                        let (active_bg_count, finished_bg_count) = self.active_background_counts();
                        let bound_pr_summary = self.active_bound_pr().map(|b| {
                            (
                                format!("#{}", b.number),
                                b.repo.clone(),
                                b.auto_fix,
                                b.detail.as_ref().map(|d| d.state.label().to_owned()),
                            )
                        });
                        let jira_summary = if let Some(first) = self.jira.tickets.first() {
                            if self.jira.tickets.len() == 1 {
                                first.key.clone()
                            } else {
                                format!("{} (+{})", first.key, self.jira.tickets.len() - 1)
                            }
                        } else {
                            "—".into()
                        };
                        let summaries = [
                            status.to_owned(),
                            crate::context::usage_summary(&self.state),
                            if task.is_some() {
                                task_outputs.len()
                            } else {
                                self.outputs.len()
                            }
                            .to_string(),
                            if let Some((ref num, _, _, _)) = bound_pr_summary {
                                num.clone()
                            } else if !self.pulls.links.is_empty() {
                                self.pulls.links.len().to_string()
                            } else if self.demo {
                                "4".into()
                            } else {
                                "—".into()
                            },
                            self.workspace.files.len().to_string(),
                            connectors.len().to_string(),
                            if active_bg_count > 0 {
                                format!("{active_bg_count} running")
                            } else if finished_bg_count > 0 {
                                format!("{finished_bg_count} finished")
                            } else {
                                "Idle".into()
                            },
                            jira_summary,
                        ];
                        let mut layout = std::mem::take(&mut self.prefs.cards);
                        let original_hidden = layout.hidden.clone();
                        if task.is_some() {
                            layout.hidden.extend([
                                Card::Context,
                                Card::Connectors,
                                Card::Pulls,
                                Card::Jira,
                                Card::Changes,
                                Card::BackgroundTasks,
                            ]);
                        }
                        let workflow_id = self.inspector_workflow().map(|t| t.id.clone());
                        if workflow_id.is_none() {
                            layout.hidden.insert(Card::Workflow);
                        }
                        let outputs_empty = if task.is_some() {
                            task_outputs.is_empty()
                        } else {
                            self.outputs.is_empty()
                        };
                        let pulls_empty =
                            bound_pr_summary.is_none() && self.pulls.links.is_empty();
                        let jira_empty = self.jira.tickets.is_empty();
                        let has_bg_jobs = !self.agents.active.is_empty()
                            && !self.automation.active_chat_jobs(&self.agents.active).is_empty();
                        let bg_empty = active_bg_count == 0
                            && finished_bg_count == 0
                            && !has_bg_jobs
                            && self
                                .inspector_workflow()
                                .is_none_or(|t| !t.phase.active());
                        if outputs_empty {
                            layout.hidden.insert(Card::Outputs);
                        }
                        if pulls_empty {
                            layout.hidden.insert(Card::Pulls);
                        }
                        if jira_empty {
                            layout.hidden.insert(Card::Jira);
                        }
                        if bg_empty {
                            layout.hidden.insert(Card::BackgroundTasks);
                        }
                        let mut open_pr_from_card = false;
                        let mut refresh_bound_pr = false;
                        let action = inspector::stack_actions(
                            ui,
                            &mut layout,
                            |card| {
                                if card == Card::Workflow {
                                    return workflow_summary.clone();
                                }
                                summaries[match card {
                                    Card::Workflow => unreachable!(),
                                    Card::Environment => 0,
                                    Card::Context => 1,
                                    Card::Outputs => 2,
                                    Card::Pulls => 3,
                                    Card::Changes => 4,
                                    Card::Connectors => 5,
                                    Card::BackgroundTasks => 6,
                                    Card::Jira => 7,
                                }]
                                .clone()
                            },
                            |card| match card {
                                Card::Workflow if workflow_id.is_some() => Some("Open workflow"),
                                Card::BackgroundTasks
                                    if active_bg_count > 0 || finished_bg_count > 0 =>
                                {
                                    Some("Open Background tasks")
                                }
                                Card::Pulls => Some("Open pull request"),
                                _ => None,
                            },
                            crate::context::usage_fraction(&self.state),
                            |ui, card| match card {
                                Card::Workflow => self.task_workflow(ui),
                                Card::Environment => {
                                    if let Some(task) = &task {
                                        ui.label(
                                            RichText::new(if task.isolated {
                                                "Isolated workflow workspace"
                                            } else {
                                                "Workflow workspace"
                                            })
                                            .size(12.0),
                                        );
                                        inspector::detail(ui, "Status", task.phase.label());
                                        inspector::detail(
                                            ui,
                                            "Cost",
                                            &format!("$ {:.3} reported", task.cost()),
                                        );
                                        let cwd = task.workspace.as_ref().unwrap_or(&task.source);
                                        ui.add(
                                            egui::Label::new(theme::small(
                                                ui,
                                                cwd.display().to_string(),
                                            ))
                                            .wrap()
                                            .selectable(true),
                                        );
                                        ui.label(theme::small(
                                            ui,
                                            "Linked to your conversation. Workflow agents use their own permission-controlled sessions.",
                                        ));
                                        return;
                                    }
                                    let active_cloud = self.active_cloud_host();
                                    let cloud_meta = self.active_cloud_meta().cloned();
                                    ui.horizontal(|ui| {
                                        if active_cloud.is_some() {
                                            icons::inline(
                                                ui,
                                                Icon::Cloud,
                                                if self.connected || self.demo {
                                                    colors.accent
                                                } else if self.loading_chat {
                                                    colors.amber
                                                } else {
                                                    colors.dim
                                                },
                                            );
                                        } else {
                                            dot(
                                                ui,
                                                if self.connected || self.demo {
                                                    colors.green
                                                } else {
                                                    colors.dim
                                                },
                                            );
                                        }
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            let env_title = match active_cloud.as_ref() {
                                                Some(cfg) => format!("Cloud · {}", cfg.name),
                                                None => "Local computer".to_owned(),
                                            };
                                            let env_sub = if self.demo {
                                                "Design preview · no agent connected".to_owned()
                                            } else if let Some(cfg) = active_cloud.as_ref() {
                                                if self.connected {
                                                    format!(
                                                        "{}:{} · Cloud RPC connected",
                                                        cfg.host, cfg.port
                                                    )
                                                } else if self.loading_chat {
                                                    format!("Connecting to {}…", cfg.name)
                                                } else {
                                                    format!("{}:{} · Disconnected", cfg.host, cfg.port)
                                                }
                                            } else if self.connected {
                                                "Pi RPC connected".to_owned()
                                            } else {
                                                "Not connected".to_owned()
                                            };
                                            ui.label(
                                                RichText::new(env_title)
                                                    .size(12.0)
                                                    .strong()
                                                    .color(colors.text),
                                            );
                                            ui.label(
                                                RichText::new(env_sub)
                                                    .size(10.0)
                                                    .color(colors.muted),
                                            );
                                        });
                                    });
                                    ui.add_space(4.0);
                                    let repo_label = self
                                        .agents
                                        .nodes
                                        .get(&self.agents.active)
                                        .and_then(|n| n.cloud_repo.as_ref())
                                        .map(|r| r.full_name.clone())
                                        .or_else(|| {
                                            cloud_meta
                                                .as_ref()
                                                .map(|m| m.repo_name.clone())
                                                .filter(|s| !s.is_empty())
                                        })
                                        .unwrap_or_else(|| sessions::project_name(&self.prefs.cwd));
                                    if active_cloud.is_some() {
                                        inspector::detail(ui, "Mode", "Auto · Isolated worktree");
                                    }
                                    inspector::detail(ui, "Repository", &repo_label);
                                    if active_cloud.is_some() {
                                        let cloud_branch = cloud_meta
                                            .as_ref()
                                            .and_then(|m| m.branch.clone())
                                            .or_else(|| {
                                                self.state.session_file.as_deref().and_then(|p| {
                                                    // Fallback: extract `pui_agent/<slug>` from session folder name if metadata not yet polled.
                                                    p.split("pui_agent-").nth(1).and_then(|tail| {
                                                        let slug = tail.split("--").next()?;
                                                        (!slug.is_empty())
                                                            .then(|| format!("pui_agent/{slug}"))
                                                    })
                                                })
                                            });
                                        if let Some(branch) = cloud_branch {
                                            inspector::detail(ui, "Branch", &branch);
                                        }
                                        if let Some(cwd) = cloud_meta
                                            .as_ref()
                                            .map(|m| m.cwd.as_str())
                                            .filter(|s| !s.is_empty())
                                        {
                                            let short_wt =
                                                crate::remote::cloud::compact_cloud_path(cwd);
                                            inspector::detail(ui, "Worktree", &short_wt);
                                        }
                                    } else if let Some(branch) = self.local_branch() {
                                        inspector::detail(ui, "Branch", branch);
                                    }
                                    if let Some(timestamp) = self
                                        .state
                                        .messages
                                        .iter()
                                        .map(|m| m.timestamp)
                                        .find(|t| *t > 0)
                                    {
                                        inspector::detail(
                                            ui,
                                            "Started",
                                            &crate::transcript::time_label(timestamp),
                                        );
                                    }
                                    inspector::detail(ui, "Cost", &session_cost_label(&self.state));
                                    if !self.demo
                                        && self.client.is_none()
                                        && ui.button("Connect to Pi").clicked()
                                        && !self.resume_agent()
                                    {
                                        self.connect(
                                            &ctx,
                                            self.state.session_file.as_ref().map(PathBuf::from),
                                        );
                                    }
                                }
                                Card::Context => {
                                    crate::context::show_with_cwd(
                                        ui,
                                        &self.state,
                                        &self.prefs.cwd,
                                        self.demo,
                                    );
                                    if !self.demo
                                        && ui
                                            .add_enabled(
                                                self.connected && self.state.ready(),
                                                egui::Button::new(theme::small(
                                                    ui,
                                                    "Compact context",
                                                ))
                                                .frame(false),
                                            )
                                            .clicked()
                                    {
                                        self.send(protocol::command("compact"));
                                    }
                                }
                                Card::Connectors => {
                                    self.connectors_card(ui, &connectors);
                                }
                                Card::Outputs => {
                                    let outputs = if task.is_some() {
                                        &task_outputs
                                    } else {
                                        &self.outputs
                                    };
                                    if outputs.is_empty() {
                                        ui.label(theme::small(ui, "No recorded file changes."));
                                    }
                                    let mut selected_diff = None;
                                    let mut selected_preview = None;
                                    for (index, file) in outputs.iter().enumerate() {
                                        let previewable = is_previewable_output(&file.path);
                                        let resp = output_row(
                                            ui,
                                            &file.path,
                                            &file.added.to_string(),
                                            &file.removed.to_string(),
                                        );
                                        if resp.clicked() {
                                            if previewable && task.is_none() {
                                                selected_preview = Some(file.path.clone());
                                            } else {
                                                selected_diff = Some(index);
                                            }
                                        }
                                        if task.is_none() {
                                            resp.context_menu(|ui| {
                                                theme::menu_controls(ui);
                                                if ui.button("Open preview").clicked() {
                                                    selected_preview = Some(file.path.clone());
                                                    ui.close();
                                                }
                                                if ui.button("View diff").clicked() {
                                                    selected_diff = Some(index);
                                                    ui.close();
                                                }
                                            });
                                        }
                                    }
                                    if let Some(path) = selected_preview {
                                        if let Err(err) =
                                            self.files.open_target(&ctx, &self.prefs.cwd, &path)
                                        {
                                            self.state.notice = Some(err);
                                        } else {
                                            self.inspector_panel = false;
                                            self.files.hide_web();
                                        }
                                    } else if let Some(index) = selected_diff {
                                        if let Some(task) = &task {
                                            self.open_work_item_tab(task.id.clone(), tasks::work_item::Tab::Changes);
                                        } else {
                                            let file = &self.outputs[index];
                                            let document = (file.path.clone(), file.diff.clone()).into();
                                            self.open_diff_review(document, true);
                                        }
                                    }
                                }
                                Card::Pulls => {
                                    if let Some((ref num, ref repo, auto_fix, ref state)) =
                                        bound_pr_summary
                                    {
                                        ui.horizontal(|ui| {
                                            let icon_color = match state.as_deref() {
                                                Some("Merged") => colors.accent,
                                                Some("Closed") => colors.red,
                                                Some("Open") => colors.green,
                                                Some("Draft") => colors.muted,
                                                _ if auto_fix => colors.accent,
                                                _ => colors.green,
                                            };
                                            icons::inline(ui, Icon::Branch, icon_color);
                                            let label = match (state.as_deref(), auto_fix) {
                                                (Some(st), true) => {
                                                    format!("{num} · {st} · Auto-fix ON")
                                                }
                                                (Some(st), false) => format!("{num} · {st}"),
                                                (None, true) => format!("{num} · Auto-fix ON"),
                                                (None, false) => format!("{num} · {repo}"),
                                            };
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(label)
                                                            .size(11.5)
                                                            .color(colors.text),
                                                    )
                                                    .truncate()
                                                    .frame(false),
                                                )
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                open_pr_from_card = true;
                                            }
                                        });
                                        ui.add_space(4.0);
                                    }
                                    if self.pulls.show(ui) {
                                        refresh_bound_pr = true;
                                    }
                                }
                                Card::Jira => {
                                    let _ = self.jira.show(&mut ctx.clone(), ui);
                                }
                                Card::Changes => self.working_tree(ui),
                                Card::BackgroundTasks => self.background_tasks_card(ui),
                            },
                        );
                        if task.is_some() {
                            for card in [
                                Card::Context,
                                Card::Connectors,
                                Card::Pulls,
                                Card::Jira,
                                Card::Changes,
                                Card::BackgroundTasks,
                            ] {
                                if !original_hidden.contains(&card) {
                                    layout.hidden.remove(&card);
                                }
                            }
                        }
                        if workflow_id.is_none() && !original_hidden.contains(&Card::Workflow) {
                            layout.hidden.remove(&Card::Workflow);
                        }
                        for (empty, card) in [
                            (outputs_empty, Card::Outputs),
                            (pulls_empty, Card::Pulls),
                            (jira_empty, Card::Jira),
                            (bg_empty, Card::BackgroundTasks),
                        ] {
                            if empty && !original_hidden.contains(&card) {
                                layout.hidden.remove(&card);
                            }
                        }
                        self.prefs.cards = layout;
                        if action == Some(Card::Workflow) {
                            if let Some(id) = workflow_id {
                                self.open_task_from_board(id, None);
                            }
                        } else if action == Some(Card::BackgroundTasks) {
                            self.open_background_tasks_panel(None, None);
                        } else if action == Some(Card::Pulls) || open_pr_from_card {
                            self.open_pr_pane();
                        } else if action == Some(Card::Connectors) {
                            self.settings_view.select("Resources");
                            self.settings_open = true;
                        }
                        if refresh_bound_pr {
                            self.refresh_active_bound_pr();
                        }
                    });
    }

    fn working_tree(&mut self, ui: &mut egui::Ui) {
        let colors = crate::theme::palette(ui.ctx());
        let (total_added, total_removed) =
            self.workspace
                .files
                .iter()
                .fold((0usize, 0usize), |acc, f| {
                    (
                        acc.0 + f.added.parse::<usize>().unwrap_or(0),
                        acc.1 + f.removed.parse::<usize>().unwrap_or(0),
                    )
                });
        if self.workspace.is_git {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if total_added > 0 || total_removed > 0 {
                    ui.label(
                        RichText::new(format!("+{total_added}"))
                            .size(11.0)
                            .strong()
                            .color(colors.green),
                    );
                    ui.label(
                        RichText::new(format!("-{total_removed}"))
                            .size(11.0)
                            .strong()
                            .color(colors.red),
                    );
                } else {
                    ui.label(RichText::new("Clean").size(11.0).color(colors.dim));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button("Create PR")
                        .on_hover_text("Open GitHub PR creation in browser (`gh pr create --web`)")
                        .clicked()
                    {
                        let cwd = self.prefs.cwd.clone();
                        std::thread::spawn(move || {
                            let _ = std::process::Command::new("gh")
                                .args(["pr", "create", "--web"])
                                .current_dir(&cwd)
                                .status();
                        });
                        self.state.notice = Some("Opening PR creation in browser…".into());
                    }
                    if ui
                        .small_button("Commit")
                        .on_hover_text("Open Changes panel to stage and commit")
                        .clicked()
                    {
                        self.changes.set_expanded(true);
                    }
                });
            });
            ui.add_space(4.0);
        }
        ui.label(
            RichText::new("Working tree vs HEAD, not recorded session outputs.")
                .size(10.0)
                .color(colors.dim),
        );
        let mut selected = None;
        for (index, file) in self.workspace.files.iter().enumerate() {
            if output_row(ui, &file.path, &file.added, &file.removed).clicked() {
                selected = Some(index);
            }
        }
        if self.workspace.files.is_empty() {
            ui.label(theme::small(
                ui,
                if let Some(error) = &self.workspace.error {
                    error
                } else if self.workspace.is_git {
                    "Working tree is clean."
                } else {
                    "Not a Git repository."
                },
            ));
        }
        if let Some(index) = selected {
            let file = self.workspace.files[index].clone();
            self.diff_rx = Some(changes::git_files::start(&self.ctx, &self.workspace, file));
        }
    }

    fn connectors_card(&mut self, ui: &mut egui::Ui, connectors: &[McpConnector]) {
        let colors = crate::theme::palette(ui.ctx());
        if let Some(cfg) = self.active_cloud_host() {
            ui.horizontal(|ui| {
                icons::inline(ui, Icon::Cloud, colors.accent);
                ui.label(
                    RichText::new(format!("Managed on {}", cfg.name))
                        .size(11.5)
                        .color(colors.text),
                );
            });
            ui.add_space(3.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Cloud agents use synced MCP servers (such as playwright-research) instead of local Mac connectors.",
                    )
                    .size(10.5)
                    .color(colors.muted),
                )
                .wrap(),
            );
            return;
        }
        if connectors.is_empty() {
            ui.label(theme::small(ui, "No MCP connectors configured."));
        } else {
            let blocked = self.connector_reconnect_blocked();
            let mut connector_action: Option<(String, bool)> = None;
            for conn in connectors {
                ui.push_id(&conn.name, |ui| {
                    // Allocate the action first, from the shared right edge. A
                    // long connector name may elide but can never move Reconnect.
                    let width = ui.available_width();
                    let height = ui.spacing().interact_size.y.max(24.0);
                    let (row, row_resp) =
                        ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
                    let reconnected = self.resource_reload.connector_reconnected(&conn.name);
                    let pending = self.resource_reload.connector_connecting(&conn.name);
                    let needs_login = !reconnected
                        && conn
                            .error
                            .as_deref()
                            .is_some_and(resource_reload::connector_needs_login);
                    let action_width = if pending {
                        72.0_f32.min(width * 0.45)
                    } else if needs_login {
                        52.0_f32.min(width * 0.45)
                    } else {
                        22.0
                    };
                    let action_rect = egui::Rect::from_min_max(
                        egui::pos2(row.right() - action_width, row.top()),
                        row.max,
                    );
                    let row_hovered = row_resp.hovered()
                        || ui.ctx().input(|i| {
                            i.pointer
                                .hover_pos()
                                .is_some_and(|p| row.contains(p))
                        });
                    if row_hovered {
                        ui.painter()
                            .rect_filled(row.expand2(egui::vec2(4.0, 0.0)), 4, colors.hover);
                    }
                    let tip = if needs_login {
                        "Sign in to this OAuth MCP connector in your browser (/mcp login) without restarting the chat."
                    } else {
                        "Reconnect only this connector without restarting the chat. Active requests using it may fail; configuration is not reloaded."
                    };
                    let action = ui
                        .scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(action_rect)
                                .layout(Layout::right_to_left(Align::Center)),
                            |ui| {
                                if pending {
                                    ui.add_enabled(
                                        false,
                                        egui::Button::new(
                                            RichText::new("Connecting…")
                                                .size(10.5)
                                                .color(colors.amber),
                                        )
                                        .frame(false),
                                    )
                                } else if needs_login {
                                    ui.add_enabled(
                                        blocked.is_none(),
                                        egui::Button::new(
                                            RichText::new("Sign in")
                                                .size(10.5)
                                                .color(colors.amber),
                                        )
                                        .frame(false),
                                    )
                                } else {
                                    let (btn_rect, btn_resp) = ui.allocate_exact_size(
                                        Vec2::new(22.0, height),
                                        if blocked.is_none() {
                                            Sense::click()
                                        } else {
                                            Sense::hover()
                                        },
                                    );
                                    let show_icon = row_hovered || btn_resp.has_focus();
                                    if show_icon {
                                        let icon_col = if blocked.is_some() {
                                            colors.dim.gamma_multiply(0.5)
                                        } else if btn_resp.hovered() || btn_resp.has_focus() {
                                            colors.text
                                        } else {
                                            colors.muted
                                        };
                                        icons::draw(
                                            ui,
                                            egui::Rect::from_center_size(
                                                btn_rect.center(),
                                                Vec2::splat(13.0),
                                            ),
                                            Icon::Refresh,
                                            icon_col,
                                        );
                                    }
                                    btn_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                }
                            },
                        )
                        .inner
                        .on_hover_text(blocked.unwrap_or(tip))
                        .on_disabled_hover_text(blocked.unwrap_or("Reconnect unavailable."));
                    if action.clicked() {
                        connector_action = Some((conn.name.clone(), needs_login));
                    }
                    let dot_center = row.left_center() + egui::vec2(4.0, 0.0);
                    ui.painter().circle_filled(
                        dot_center,
                        3.0,
                        if pending || (conn.error.is_some() && !reconnected) {
                            colors.amber
                        } else if self.connected {
                            colors.green
                        } else {
                            colors.dim
                        },
                    );
                    let name_rect = egui::Rect::from_min_max(
                        egui::pos2(row.left() + 16.0, row.top()),
                        egui::pos2((action_rect.left() - 8.0).max(row.left() + 16.0), row.bottom()),
                    );
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        conn.name.clone(),
                        FontId::proportional(11.5),
                        colors.text,
                    );
                    job.wrap.max_width = name_rect.width();
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    let galley = ui.painter().layout_job(job);
                    let elided = galley.elided;
                    ui.painter().with_clip_rect(name_rect).galley(
                        name_rect.left_center() - egui::vec2(0.0, galley.size().y / 2.0),
                        galley,
                        colors.text,
                    );
                    let label =
                        ui.interact(name_rect, ui.id().with("connector-name"), Sense::hover());
                    if let Some(error) = &conn.error
                        && !reconnected
                    {
                        label.on_hover_text(error);
                    } else if elided {
                        label.on_hover_text(&conn.name);
                    }
                    #[cfg(test)]
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(
                            egui::Id::new(("connector-row", conn.name.as_str())),
                            (row, name_rect, action.rect, elided),
                        );
                    });
                });
            }
            if let Some((name, login)) = connector_action {
                if login {
                    self.request_connector_login(&name);
                } else {
                    self.request_connector_reconnect(&name);
                }
            }
        }
    }

    pub(super) fn conversation(&mut self, ctx: &egui::Context) {
        let colors = crate::theme::palette(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(colors.bg))
            .show(ctx, |ui| {
                if let Some(cloud_cfg) = self.active_cloud_host() {
                    let cloud_meta = self.active_cloud_meta().cloned();
                    let repo_label = self
                        .agents
                        .nodes
                        .get(&self.agents.active)
                        .and_then(|n| n.cloud_repo.as_ref())
                        .map(|r| r.full_name.clone())
                        .or_else(|| {
                            cloud_meta
                                .as_ref()
                                .map(|m| m.repo_name.clone())
                                .filter(|s| !s.is_empty())
                        })
                        .unwrap_or_else(|| "workspace".to_owned());
                    let branch_label =
                        cloud_meta
                            .as_ref()
                            .and_then(|m| m.branch.clone())
                            .or_else(|| {
                                self.state.session_file.as_deref().and_then(|p| {
                                    p.split("pui_agent-").nth(1).and_then(|tail| {
                                        let slug = tail.split("--").next()?;
                                        (!slug.is_empty()).then(|| format!("pui_agent/{slug}"))
                                    })
                                })
                            });
                    egui::TopBottomPanel::top("cloud-chat-banner")
                        .show_separator_line(false)
                        .frame(
                            egui::Frame::new()
                                .fill(colors.surface)
                                .stroke(Stroke::new(1.0_f32, colors.border.gamma_multiply(0.6)))
                                .inner_margin(egui::Margin::symmetric(16, 6)),
                        )
                        .show_inside(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                icons::inline(ui, Icon::Cloud, colors.accent);
                                ui.label(
                                    RichText::new(format!("Cloud · {}", cloud_cfg.name))
                                        .size(11.5)
                                        .strong()
                                        .color(colors.text),
                                );
                                ui.label(RichText::new("·").size(11.5).color(colors.dim));
                                ui.label(RichText::new(&repo_label).size(11.5).color(colors.muted));
                                if let Some(ref br) = branch_label {
                                    ui.label(RichText::new("·").size(11.5).color(colors.dim));
                                    icons::inline(ui, Icon::Branch, colors.muted);
                                    let br_resp = ui.label(
                                        RichText::new(br).size(11.0).monospace().color(colors.text),
                                    );
                                    if let Some(wt) = cloud_meta
                                        .as_ref()
                                        .map(|m| m.cwd.as_str())
                                        .filter(|s| !s.is_empty())
                                    {
                                        br_resp.on_hover_text(format!(
                                            "Isolated cloud worktree: {}",
                                            crate::remote::cloud::compact_cloud_path(wt)
                                        ));
                                    }
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let _ = theme::badge(ui, "Auto · Worktree", colors.accent);
                                });
                            });
                        });
                }
                self.prepare_turn_ux(ui, egui::Id::new("composer-v2"));
                egui::TopBottomPanel::bottom("composer-v2")
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(colors.bg)
                            .inner_margin(egui::Margin {
                                left: 24,
                                right: 24,
                                top: 8,
                                bottom: 3,
                            }),
                    )
                    .show_inside(ui, |ui| {
                        let width = (ui.available_width() - 24.0).min(760.0);
                        let padding = ((ui.available_width() - width) / 2.0).max(0.0);
                        ui.horizontal(|ui| {
                            ui.add_space(padding);
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                if !self.state.messages.is_empty()
                                    || !self.state.pending_messages.is_empty()
                                {
                                    self.parallel_attempts_card(ui, ctx);
                                    if self.has_active_parallel_group() {
                                        ui.add_space(6.0);
                                    }
                                }
                                self.turn_ux_strip(ui, ctx);
                                self.composer(ui, ctx);
                                self.finish_composer_review_comments();
                            });
                        });
                    });
                let pane_rect = ui.max_rect();
                if let Some(idx) = self
                    .chat_find
                    .sync(&self.state.messages, self.prefs.transcript_view)
                {
                    self.transcript.jump_to_message(idx);
                }
                if let Some(idx) = self.take_quote_jump(ctx) {
                    self.transcript.jump_to_message(idx);
                }
                self.transcript.find = self.chat_find.target();
                self.transcript.task_output = matches!(
                    self.task_session(&self.state),
                    Some(crate::tasks::Role::Proposal | crate::tasks::Role::Verifier)
                );
                self.transcript.view = self.prefs.transcript_view;
                self.transcript.pending_messages = self.state.pending_messages.clone();
                self.transcript.message_actions_enabled = self.history_ready();
                self.transcript.continue_enabled = self.can_continue_after_error();
                self.transcript.progress = self.transcript_progress();
                self.transcript.cwd =
                    (!self.prefs.cwd.as_os_str().is_empty()).then(|| self.prefs.cwd.clone());
                self.files
                    .set_page_snapshots(self.transcript.visuals.page_snapshots.clone());
                let has_tasks = self.tasks.records.iter().any(|t| self.task_in_chat(t));
                if has_tasks {
                    let cards = self.chat_task_cards();
                    let mut selected = None;
                    self.transcript.show_with_footer(
                        ui,
                        &self.state.messages,
                        &self.state.model,
                        &self.state.thinking,
                        !self.state.ready(),
                        self.state.session_file.as_deref().unwrap_or("new"),
                        |ui| selected = tasks::chat::task_chat_cards(ui, &cards),
                    );
                    if let Some(id) = selected {
                        self.open_task_from_board(id, None);
                    }
                } else if self.state.messages.is_empty()
                    && (!self.new_chat || !self.state.pending_messages.is_empty())
                    && self.transcript.progress.is_some()
                {
                    self.transcript.show(
                        ui,
                        &[],
                        &self.state.model,
                        &self.state.thinking,
                        !self.state.ready(),
                        self.state.session_file.as_deref().unwrap_or("new"),
                    );
                } else if self.state.messages.is_empty()
                    && self.state.pending_messages.is_empty()
                    && !self.new_chat
                    && (self.loading_chat
                        || self.preview_rx.is_some()
                        || self.pending_session.is_some())
                {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() * 0.35).max(40.0));
                        ui.spinner();
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("Loading conversation…")
                                .size(13.0)
                                .color(colors.muted),
                        );
                    });
                } else if self.state.messages.is_empty() && self.state.pending_messages.is_empty() {
                    let width = ui.available_width();
                    let pad = ((width - 720.0) / 2.0).max(30.0);
                    egui::ScrollArea::vertical()
                        .id_salt("new-conversation-welcome")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(pad);
                                ui.vertical(|ui| {
                                    ui.set_width((width - pad * 2.0).max(180.0));
                                    if self.has_active_parallel_group() {
                                        ui.add_space(20.0);
                                        self.parallel_attempts_card(ui, ctx);
                                    } else {
                                        self.welcome(ui);
                                    }
                                });
                            });
                        });
                } else {
                    self.transcript.show(
                        ui,
                        &self.state.messages,
                        &self.state.model,
                        &self.state.thinking,
                        !self.state.ready(),
                        self.state.session_file.as_deref().unwrap_or(if self.demo {
                            "preview"
                        } else {
                            "new"
                        }),
                    );
                }
                self.attention_rendered(ui);
                if let Some(action) = self.transcript.action.take() {
                    match action {
                        crate::transcript::TranscriptAction::Continue(index) => {
                            self.continue_after_error(index);
                        }
                        crate::transcript::TranscriptAction::Open(target) => {
                            if let Err(error) =
                                self.files.open_target(ctx, &self.prefs.cwd, &target)
                            {
                                self.state.notice = Some(error);
                            } else {
                                self.settings_open = false;
                                self.inspector_panel = false;
                            }
                        }
                        crate::transcript::TranscriptAction::ViewSource(target) => {
                            let candidate = std::path::Path::new(&target);
                            let resolved = if candidate.is_absolute() {
                                candidate.to_path_buf()
                            } else {
                                self.prefs
                                    .cwd
                                    .join(target.strip_prefix("./").unwrap_or(&target))
                            };
                            let result = self
                                .files
                                .open_workspace_source(ctx, &self.prefs.cwd, &resolved, None)
                                .or_else(|_| self.files.open_target(ctx, &self.prefs.cwd, &target));
                            if let Err(error) = result {
                                self.state.notice = Some(error);
                            } else {
                                self.settings_open = false;
                                self.inspector_panel = false;
                            }
                        }
                        crate::transcript::TranscriptAction::OpenVisual { id, title, html } => {
                            self.files
                                .open_visual_html(ctx, &self.prefs.cwd, &id, &title, &html);
                            self.settings_open = false;
                            self.inspector_panel = false;
                            self.background_tasks.open = false;
                            self.pr_pane.close();
                        }
                        crate::transcript::TranscriptAction::OpenWorkflow(id) => {
                            self.settings_open = false;
                            if self.background_tasks.workflows.iter().any(|w| w.id == id)
                                || id.starts_with("wf-")
                            {
                                self.open_background_tasks_panel(None, None);
                            } else {
                                self.open_task_from_board(id, None);
                            }
                        }
                        crate::transcript::TranscriptAction::OpenAgent(id) => {
                            self.settings_open = false;
                            self.view_agent(&id);
                        }
                        crate::transcript::TranscriptAction::RunInTerminal(command) => {
                            self.run_in_terminal(ctx, &command);
                        }
                    }
                    ctx.request_repaint();
                }
                if self
                    .transcript
                    .find
                    .as_ref()
                    .is_some_and(|f| !f.scroll_to_active)
                {
                    self.chat_find.scroll_to_active = false;
                }
                self.show_chat_find_bar(ctx, pane_rect);
            });
        self.history_action();
    }
}

struct McpConnector {
    name: String,
    error: Option<String>,
}

fn session_cost_label(state: &protocol::State) -> String {
    if state.cost.is_finite() && state.cost > 0.0 {
        if state.cost < 0.01 {
            "< $ 0.01".into()
        } else {
            format!("$ {:.2}", state.cost)
        }
    } else {
        match state.tokens["total"].as_f64() {
            Some(total) if total > 0.0 => "Unavailable".into(),
            Some(0.0) => "$ 0.00".into(),
            _ => "—".into(),
        }
    }
}

fn load_mcp_connectors(cwd: &std::path::Path, diagnostics: &[String]) -> Vec<McpConnector> {
    let mut names = std::collections::BTreeSet::new();
    let mut candidates = Vec::new();
    if let Some(agent) = crate::runtime::agent_dir() {
        candidates.push(agent.join("mcp.json"));
    }
    if !cwd.as_os_str().is_empty() {
        candidates.push(cwd.join(".pi/mcp.json"));
        candidates.push(cwd.join(".mcp.json"));
    }
    for path in candidates {
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
            && let Some(servers) = val.get("mcpServers").and_then(Value::as_object)
        {
            for key in servers.keys() {
                names.insert(key.clone());
            }
        }
    }
    names
        .into_iter()
        .map(|name| {
            let lower = name.to_ascii_lowercase();
            let error = diagnostics
                .iter()
                .find(|d| d.to_ascii_lowercase().contains(&lower))
                .cloned();
            McpConnector { name, error }
        })
        .collect()
}

fn is_previewable_output(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "md" | "markdown" | "csv"
            )
        })
}

fn output_row(ui: &mut egui::Ui, path: &str, added: &str, removed: &str) -> egui::Response {
    let colors = crate::theme::palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 4, colors.hover);
    }
    let (file_icon, file_tint) = files::file_icon(std::path::Path::new(path), colors);
    icons::draw(
        ui,
        egui::Rect::from_center_size(rect.left_center() + egui::vec2(8.0, 0.0), Vec2::splat(14.0)),
        file_icon,
        file_tint,
    );
    let name = std::path::Path::new(path)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let added_galley = (!added.is_empty() && added != "0").then(|| {
        ui.painter().layout_no_wrap(
            format!("+{added}"),
            FontId::proportional(10.0),
            colors.green,
        )
    });
    let removed_galley = (!removed.is_empty() && removed != "0").then(|| {
        ui.painter().layout_no_wrap(
            format!("−{removed}"),
            FontId::proportional(10.0),
            colors.red,
        )
    });
    let counts_width: f32 = [&added_galley, &removed_galley]
        .into_iter()
        .flatten()
        .map(|galley| galley.size().x + 8.0)
        .sum();
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.into_owned(),
        FontId::proportional(11.0),
        colors.text,
    );
    job.wrap.max_width = (rect.width() - 26.0 - 15.0 - counts_width).max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    ui.painter().galley(
        rect.left_center() + egui::vec2(26.0, -galley.size().y / 2.0),
        galley,
        colors.text,
    );
    let mut x = rect.right() - 15.0;
    for (galley, color) in [(removed_galley, colors.red), (added_galley, colors.green)] {
        if let Some(galley) = galley {
            ui.painter().galley(
                egui::pos2(x - galley.size().x, rect.center().y - galley.size().y / 2.0),
                galley.clone(),
                color,
            );
            x -= galley.size().x + 8.0;
        }
    }
    icons::chevron(
        ui,
        egui::Rect::from_center_size(
            rect.right_center() - egui::vec2(3.0, 0.0),
            Vec2::splat(10.0),
        ),
        false,
        colors.dim,
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if elided {
        response.on_hover_text(path)
    } else {
        response
    }
}

#[cfg(test)]
#[path = "inspector_layout_tests.rs"]
mod inspector_layout_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_is_below_output_and_stop_is_next_to_send_not_model() {
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.connected = true;
        app.client = Some(rpc::Client::stub());
        app.state = State {
            busy: true,
            session_file: Some("/fixture/progress.jsonl".into()),
            model_name: "Fixture model".into(),
            messages: vec![Message {
                role: "assistant".into(),
                text: "Latest output text".into(),
                images: vec![
                    crate::media::Attachment::from_bytes(include_bytes!("../../assets/icon.png"))
                        .unwrap(),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let render = |app: &mut Pui, time: f64| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1000.0, 800.0),
                    )),
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| app.conversation(ctx),
            )
        };
        render(&mut app, 0.0);
        let out = render(&mut app, 0.1);
        fn inspect(
            shape: &egui::Shape,
            text: &mut Vec<(String, egui::Pos2)>,
            stops: &mut Vec<egui::Rect>,
            sends: &mut Vec<egui::Rect>,
            images: &mut Vec<egui::Rect>,
        ) {
            match shape {
                egui::Shape::Text(t) => text.push((t.galley.job.text.clone(), t.pos)),
                egui::Shape::Rect(r) if r.rect.size() == Vec2::splat(8.0) => stops.push(r.rect),
                egui::Shape::Rect(r) if r.rect.size() == Vec2::splat(28.0) => sends.push(r.rect),
                egui::Shape::Rect(r) if r.rect.size() == Vec2::new(112.0, 76.0) => {
                    images.push(r.rect)
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        inspect(s, text, stops, sends, images);
                    }
                }
                _ => {}
            }
        }
        let mut text = vec![];
        let mut stops = vec![];
        let mut sends = vec![];
        let mut images = vec![];
        for shape in out.shapes {
            inspect(&shape.shape, &mut text, &mut stops, &mut sends, &mut images);
        }
        let progress = text
            .iter()
            .find(|(t, _)| t == "Thinking…")
            .expect("working verb rendered")
            .1;
        let output = text
            .iter()
            .find(|(t, _)| t == "Latest output text")
            .unwrap()
            .1;
        let composer = text
            .iter()
            .find(|(t, _)| t == "Ask a follow-up…")
            .unwrap()
            .1;
        assert!(
            progress.y > output.y + 76.0 && progress.y < composer.y,
            "status belongs after image outputs and before composer: {progress:?}"
        );
        if let Some(image) = images.first() {
            assert!(progress.y > image.bottom());
        }
        assert!(!text.iter().any(|(t, _)| t == "Working…" || t == "Idle"));
        let stop = stops
            .iter()
            .find(|r| r.center().x > 800.0)
            .expect("stop occupies the right action slot while busy with empty draft");
        let slot = sends
            .iter()
            .find(|r| r.center().x > 800.0 && (r.center().y - stop.center().y).abs() < 1.0)
            .expect("single 28x28 action pill");
        assert!(
            (slot.center() - stop.center()).length() < 1.0,
            "stop icon must sit centered inside the single right-side action slot"
        );
        let total = app.transcript.total;
        render(&mut app, 4.1);
        assert!(
            (app.transcript.total - total).abs() < 0.1,
            "changing verbs must not move the transcript"
        );
        app.state.busy = false;
        render(&mut app, 5.0);
        assert!(app.transcript.progress.is_none());
    }
    #[test]
    fn cost_label_distinguishes_missing_prices_from_no_usage_and_subcent_usage() {
        let mut state = protocol::State::default();
        assert_eq!(session_cost_label(&state), "—");
        for (cost, tokens, label) in [
            (0.0, 0, "$ 0.00"),
            (0.0, 18_000, "Unavailable"),
            (0.0018, 12, "< $ 0.01"),
            (0.25, 18_000, "$ 0.25"),
        ] {
            state.apply(json!({
                "type": "response", "command": "get_session_stats", "success": true,
                "data": {"cost": cost, "tokens": {"total": tokens}}
            }));
            assert_eq!(session_cost_label(&state), label);
        }
    }

    #[test]
    fn session_details_divider_spans_the_pane_even_with_collapsed_content() {
        fn has_divider(shape: &egui::Shape, bounds: egui::Rect) -> bool {
            match shape {
                egui::Shape::LineSegment { points, stroke } => {
                    stroke.width > 0.0
                        && (points[0].x - bounds.right()).abs() < 1.0
                        && (points[1].x - points[0].x).abs() < 0.01
                        && (points[0].y - bounds.top()).abs() < 1.0
                        && (points[1].y - bounds.bottom()).abs() < 1.0
                }
                egui::Shape::Vec(v) => v.iter().any(|s| has_divider(s, bounds)),
                _ => false,
            }
        }
        for theme in [theme::Theme::Dark, theme::Theme::Light] {
            let ctx = egui::Context::default();
            let mut app = Pui::new(
                &eframe::CreationContext::_new_kittest(ctx.clone()),
                Options {
                    demo: true,
                    ..Default::default()
                },
            );
            theme.apply(&ctx);
            app.prefs.cards.collapsed.extend(Card::ALL);
            for zoom in [1.0, 1.5] {
                ctx.set_zoom_factor(zoom);
                let mut remaining = egui::Rect::NOTHING;
                for _ in 0..2 {
                    let out = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1000.0, 800.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::TopBottomPanel::top("divider-test-toolbar")
                                .exact_height(40.0)
                                .show(ctx, |_| {});
                            app.inspector(ctx);
                            remaining = ctx.available_rect();
                        },
                    );
                    assert!(
                        out.shapes.iter().any(|s| has_divider(&s.shape, remaining)),
                        "Divider must span the full available pane height"
                    );
                }
            }
        }
    }

    #[test]
    fn mcp_warning_does_not_change_conversation_viewport() {
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        let mut frame = eframe::Frame::_new_kittest();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1480.0, 960.0),
            )),
            ..Default::default()
        };
        for _ in 0..3 {
            let _ = ctx.run(input(), |ctx| {
                eframe::App::update(&mut app, ctx, &mut frame)
            });
        }
        let height = app.transcript.viewport;
        app.state.apply(json!({"type":"extension_ui_request","method":"notify","message":"MCP servers need attention:\nLaunchDarkly: HTTP 503 Service Unavailable\nConnection closed\nRun /mcp to fix."}));
        let _ = ctx.run(input(), |ctx| {
            eframe::App::update(&mut app, ctx, &mut frame)
        });
        assert_eq!(app.transcript.viewport, height);
        assert_eq!(app.state.diagnostics.len(), 1);
        assert!(app.state.notice.is_none());
    }

    #[test]
    fn background_tasks_card_excludes_foreground_tools_and_shows_only_true_background_work() {
        fn collect_texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => out.push((
                    t.galley.job.text.clone(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                egui::Shape::Vec(shapes) => {
                    for s in shapes {
                        collect_texts(s, out);
                    }
                }
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.prefs.cards.collapsed.extend(Card::ALL);
        app.prefs.cards.collapsed.remove(&Card::BackgroundTasks);
        // Ordinary foreground tool calls must never appear in Background tasks.
        app.state.messages = vec![protocol::Message {
            role: "assistant".into(),
            tools: vec![
                protocol::Tool {
                    id: "t1".into(),
                    name: "bash".into(),
                    command: "git status -s".into(),
                    finished: true,
                    duration_ms: Some(120),
                    ..Default::default()
                },
                protocol::Tool {
                    id: "t2".into(),
                    name: "read".into(),
                    path: "src/app.rs".into(),
                    finished: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];

        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 800.0),
                )),
                ..Default::default()
            },
            |ctx| {
                app.inspector(ctx);
            },
        );
        let mut texts = Vec::new();
        for clipped in &out.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        assert!(
            !texts
                .iter()
                .any(|(t, _)| t == "Background tasks" || t == "No active background tasks."),
            "empty Background tasks card must stay hidden when only foreground tools ran: {texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|(t, _)| t == "Pull requests" || t == "No pull request links in this chat."),
            "empty Pull requests card must stay hidden: {texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|(t, _)| t.contains("git status") || t.contains("src/app.rs")),
            "foreground tool labels must never leak into Background tasks: {texts:?}"
        );
    }
}
