//! Quiet, compact Git, PR, review-comment and custom status rail above the main composer.
use super::*;
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const STATUS_LINE_TIMEOUT: Duration = Duration::from_secs(2);
const STATUS_LINE_MAX_BYTES: u64 = 4096;
const STATUS_LINE_MAX_CHARS: usize = 120;
const STATUS_LINE_MIN_INTERVAL: Duration = Duration::from_millis(300);

enum ComposerGitDone {
    BranchSwitched,
    WorktreeCreated(PathBuf),
}

#[derive(Default)]
pub(super) struct ComposerRail {
    pub(super) status_line_text: Option<String>,
    status_line_key: Option<(PathBuf, String)>,
    status_line_dirty: bool,
    status_line_last_run: Option<Instant>,
    rx: Option<(PathBuf, String, Receiver<Option<String>>)>,
    pub(super) auto_worktree: bool,
    pub(super) branch_popup_open: bool,
    branch_focus_search: bool,
    pub(super) branch_query: String,
    creating_branch: bool,
    new_branch_name: String,
    focus_new_branch: bool,
    branches_root: Option<PathBuf>,
    branches_rx:
        Option<workspace::read_only::Request<Result<workspace::branches::Snapshot, String>>>,
    pub(super) branches_snapshot: Option<workspace::branches::Snapshot>,
    branches_error: Option<String>,
    git_op_rx: Option<Receiver<Result<ComposerGitDone, String>>>,
    git_op_error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RailAction {
    OpenBranches,
    ToggleChanges,
    OpenReviewComments,
    OpenPrPane,
}

impl ComposerRail {
    pub(super) fn mark_status_line_dirty(&mut self) {
        self.status_line_dirty = true;
    }

    pub(super) fn spawn_status_line(&mut self, cwd: &Path, command: &str, ctx: &egui::Context) {
        let command = command.trim().to_owned();
        if command.is_empty() || !cwd.is_dir() {
            self.status_line_text = None;
            self.status_line_key = None;
            self.status_line_dirty = false;
            self.rx = None;
            return;
        }
        let cwd_buf = cwd.to_path_buf();
        let (tx, rx) = mpsc::channel();
        self.status_line_key = Some((cwd_buf.clone(), command.clone()));
        self.status_line_dirty = false;
        self.status_line_last_run = Some(Instant::now());
        self.rx = Some((cwd_buf.clone(), command.clone(), rx));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let output = run_status_line_command(&cwd_buf, &command, STATUS_LINE_TIMEOUT);
            let _ = tx.send(output);
            ctx.request_repaint();
        });
    }
}

pub(super) fn run_status_line_command(
    cwd: &Path,
    command: &str,
    timeout: Duration,
) -> Option<String> {
    let command = command.trim();
    if command.is_empty() || !cwd.is_dir() {
        return None;
    }
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(command);
        c
    } else {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(command);
        c
    };
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (out_tx, out_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(STATUS_LINE_MAX_BYTES).read_to_end(&mut buf);
        let _ = out_tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let wait_left = deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(100));
    let raw = out_rx.recv_timeout(wait_left).ok()?;
    sanitize_status_line(&String::from_utf8_lossy(&raw))
}

pub(super) fn sanitize_status_line(raw: &str) -> Option<String> {
    let first = raw.lines().next().unwrap_or("");
    let cleaned: String = first
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .to_owned();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.chars().count() <= STATUS_LINE_MAX_CHARS {
        Some(cleaned)
    } else {
        let mut truncated: String = cleaned.chars().take(STATUS_LINE_MAX_CHARS - 1).collect();
        truncated.push('…');
        Some(truncated)
    }
}

fn workspace_diff_totals(files: &[workspace::FileChange]) -> (u64, u64, usize) {
    let mut added = 0_u64;
    let mut removed = 0_u64;
    for file in files {
        if let Ok(a) = file.added.parse::<u64>() {
            added = added.saturating_add(a);
        }
        if let Ok(r) = file.removed.parse::<u64>() {
            removed = removed.saturating_add(r);
        }
    }
    (added, removed, files.len())
}

#[allow(clippy::too_many_arguments)]
fn draw_rail_pill(
    ui: &mut egui::Ui,
    id_salt: &str,
    icon: Option<(Icon, Color32)>,
    segments: &[(&str, Color32)],
    tooltip: &str,
    a11y_label: &str,
    active: bool,
    interactive: bool,
    max_width: f32,
) -> (f32, Option<egui::Response>) {
    if max_width < 36.0 {
        return (0.0, None);
    }
    let colors = theme::palette(ui.ctx());
    let font = FontId::proportional(11.0);
    let icon_space = if icon.is_some() { 16.0 } else { 0.0 };
    let pad_x = 7.0;
    let mut natural_text_width = 0.0_f32;
    for (text, color) in segments {
        let galley = ui
            .painter()
            .layout_no_wrap((*text).to_owned(), font.clone(), *color);
        natural_text_width += galley.size().x;
    }
    let natural_width = (pad_x * 2.0 + icon_space + natural_text_width).ceil();
    let width = natural_width.min(max_width).max(36.0);
    let sense = if interactive {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui
        .push_id(id_salt, |ui| {
            ui.allocate_exact_size(egui::vec2(width, 21.0), sense)
        })
        .inner;
    let hovered = interactive && response.hovered();
    let is_branch = id_salt == "rail-branch";
    let fill = if active {
        colors.accent_bg
    } else if hovered {
        colors.hover
    } else if is_branch {
        Color32::TRANSPARENT
    } else {
        colors.surface
    };
    let stroke_color = if active || (interactive && response.has_focus()) {
        colors.accent
    } else if is_branch {
        Color32::TRANSPARENT
    } else {
        colors.border
    };
    ui.painter().rect(
        rect,
        6,
        fill,
        Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    let mut text_left = rect.left() + pad_x;
    if let Some((ic, ic_color)) = icon {
        icons::draw(
            ui,
            egui::Rect::from_center_size(
                egui::pos2(text_left + 6.0, rect.center().y),
                Vec2::splat(12.0),
            ),
            ic,
            ic_color,
        );
        text_left += icon_space;
    }
    let text_budget = (rect.right() - pad_x - text_left).max(0.0);
    if text_budget > 2.0 {
        let mut job = egui::text::LayoutJob::default();
        for (text, color) in segments {
            job.append(
                text,
                0.0,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: *color,
                    ..Default::default()
                },
            );
        }
        job.wrap.max_width = text_budget;
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
            galley,
            colors.text,
        );
    }
    let a11y = a11y_label.to_owned();
    response.widget_info(move || {
        egui::WidgetInfo::labeled(
            if interactive {
                egui::WidgetType::Button
            } else {
                egui::WidgetType::Label
            },
            true,
            &a11y,
        )
    });
    let response = if interactive {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tooltip)
    } else {
        response.on_hover_text(tooltip)
    };
    (width, Some(response))
}

impl Pui {
    pub(super) fn mark_status_line_dirty(&mut self) {
        self.composer_rail.mark_status_line_dirty();
    }

    pub(super) fn poll_composer_rail(&mut self) {
        if let Some(rx) = &self.composer_rail.branches_rx {
            match rx.try_recv() {
                Ok(Ok(snapshot)) => {
                    self.composer_rail.branches_snapshot = Some(snapshot);
                    self.composer_rail.branches_error = None;
                    self.composer_rail.branches_rx = None;
                }
                Ok(Err(err)) => {
                    self.composer_rail.branches_error = Some(err);
                    self.composer_rail.branches_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.composer_rail.branches_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let git_done = self
            .composer_rail
            .git_op_rx
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(res) => Some(res),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Git operation interrupted.".into()))
                }
            });
        if let Some(done) = git_done {
            self.composer_rail.git_op_rx = None;
            match done {
                Ok(ComposerGitDone::BranchSwitched) => {
                    self.composer_rail.git_op_error = None;
                    self.composer_rail.branch_popup_open = false;
                    self.composer_rail.creating_branch = false;
                    self.composer_rail.new_branch_name.clear();
                    self.composer_rail.branch_query.clear();
                    egui::Popup::close_id(&self.ctx, egui::Id::new("composer-rail-branch-popup"));
                    self.changes.invalidate();
                    self.refresh_workspace();
                }
                Ok(ComposerGitDone::WorktreeCreated(wt_path)) => {
                    self.composer_rail.git_op_error = None;
                    self.composer_rail.branch_popup_open = false;
                    self.composer_rail.auto_worktree = false;
                    egui::Popup::close_id(&self.ctx, egui::Id::new("composer-rail-branch-popup"));
                    let chips = std::mem::take(&mut self.context_chips);
                    let draft = std::mem::take(&mut self.draft);
                    let images = std::mem::take(&mut self.draft_images);
                    self.start_chat_in(wt_path);
                    self.draft = draft;
                    self.context_chips = chips;
                    self.draft_images = images;
                }
                Err(err) => {
                    self.composer_rail.git_op_error = Some(err);
                }
            }
        }

        let cmd = self.prefs.settings.normalized_status_line_command();
        if let Some((ref cwd, ref key_cmd, ref rx)) = self.composer_rail.rx {
            match rx.try_recv() {
                Ok(output) => {
                    if *cwd == self.prefs.cwd && *key_cmd == cmd {
                        self.composer_rail.status_line_text = output;
                    }
                    self.composer_rail.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.composer_rail.rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if cmd.is_empty() {
            self.composer_rail.status_line_text = None;
            self.composer_rail.status_line_key = None;
            self.composer_rail.status_line_dirty = false;
            self.composer_rail.rx = None;
            return;
        }
        if self.demo || cfg!(test) || self.composer_rail.rx.is_some() {
            return;
        }
        let target_key = (self.prefs.cwd.clone(), cmd.clone());
        if self.composer_rail.status_line_key.as_ref() != Some(&target_key) {
            self.composer_rail.status_line_text = None;
            self.composer_rail.status_line_dirty = true;
        }
        if !self.composer_rail.status_line_dirty {
            return;
        }
        if let Some(last) = self.composer_rail.status_line_last_run {
            let elapsed = last.elapsed();
            if elapsed < STATUS_LINE_MIN_INTERVAL {
                self.ctx
                    .request_repaint_after(STATUS_LINE_MIN_INTERVAL.saturating_sub(elapsed));
                return;
            }
        }
        let cwd = self.prefs.cwd.clone();
        let ctx = self.ctx.clone();
        self.composer_rail.spawn_status_line(&cwd, &cmd, &ctx);
    }

    fn review_comment_owner_peek(&self) -> Option<String> {
        self.state.session_file.clone().or_else(|| {
            (!self.agents.active.is_empty()).then(|| format!("agent:{}", self.agents.active))
        })
    }

    pub(super) fn unresolved_review_comment_count(&self) -> usize {
        let Some(owner) = self.review_comment_owner_peek() else {
            return 0;
        };
        self.changes
            .review_comments
            .unresolved_count_for(&self.prefs.cwd, &owner)
    }

    /// Renders the Git branch pill cleanly inside the composer bottom toolbar.
    pub(super) fn composer_branch_pill(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.side_chat.rendering {
            return;
        }
        let branch = if self.workspace.is_git && !self.workspace.branch.is_empty() {
            Some(self.workspace.branch.clone())
        } else {
            self.active_cloud_meta()
                .and_then(|meta| meta.branch.clone())
                .filter(|b| !b.is_empty())
        };
        let Some(branch_name) = branch else {
            return;
        };
        let colors = theme::palette(ctx);
        let tip = if self.composer_rail.auto_worktree {
            format!(
                "Branch {branch_name} · Worktree mode armed (agent will call enter_worktree on send) · Click to switch branch or configure worktree"
            )
        } else {
            format!(
                "Branch {branch_name} · Click to switch branch, create branch, or enable worktree isolation"
            )
        };
        let a11y = format!("Branch {branch_name}");
        let (icon_color, segments): (Color32, Vec<(&str, Color32)>) =
            if self.composer_rail.auto_worktree {
                (
                    colors.accent,
                    vec![
                        (branch_name.as_str(), colors.text),
                        (" · Worktree", colors.accent),
                    ],
                )
            } else {
                (colors.muted, vec![(branch_name.as_str(), colors.muted)])
            };
        let max_w = ui.available_width().min(130.0);
        if max_w < 44.0 {
            return;
        }
        let (_, resp) = draw_rail_pill(
            ui,
            "rail-branch",
            Some((Icon::Branch, icon_color)),
            &segments,
            &tip,
            &a11y,
            self.composer_rail.branch_popup_open || self.composer_rail.auto_worktree,
            true,
            max_w,
        );
        let mut open_branches = false;
        if let Some(ref r) = resp {
            if r.clicked() {
                if self.workspace.is_git {
                    let popup_id = egui::Id::new("composer-rail-branch-popup");
                    if self.composer_rail.branch_popup_open {
                        self.composer_rail.branch_popup_open = false;
                        egui::Popup::close_id(ctx, popup_id);
                    } else {
                        self.composer_rail.branch_popup_open = true;
                        self.composer_rail.branch_focus_search = true;
                        self.composer_rail.git_op_error = None;
                        self.start_composer_branch_load(ctx);
                        egui::Popup::open_id(ctx, popup_id);
                    }
                } else {
                    open_branches = true;
                }
            }
            if self.composer_rail.branch_popup_open
                && self.workspace.is_git
                && matches!(
                    self.show_composer_branch_popup(ctx, r),
                    Some(RailAction::OpenBranches)
                )
            {
                open_branches = true;
            }
        }
        if open_branches {
            self.kanban.open = false;
            self.automation.open = false;
            self.settings_open = false;
            self.files.close();
            self.background_tasks.open = false;
            self.pr_pane.close();
            self.inspector_panel = true;
            self.prefs.hide_inspector = false;
            self.changes.open_git_branches();
            self.changes.invalidate();
            self.refresh_workspace();
        }
    }

    pub(super) fn composer_rail(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.side_chat.rendering {
            return;
        }
        let colors = theme::palette(ctx);
        // Diff line stats (+N -M) live in the top-right Files & Changes tab, never as an
        // orphan floating pill above the composer. Keep the rail strictly for explicit PR,
        // unresolved review comments, or user-configured custom status line.
        let diff_stats: Option<(u64, u64, usize)> = if cfg!(test) {
            (self.workspace.is_git && !self.workspace.files.is_empty())
                .then(|| workspace_diff_totals(&self.workspace.files))
        } else {
            None
        };
        let unresolved_comments = self.unresolved_review_comment_count();
        let pr_capsule = self.active_bound_pr().map(|bound| {
            let (status_part, dot_color) = if let Some(detail) = &bound.detail {
                match detail.state {
                    pr_pane::PrState::Merged => ("Merged".to_owned(), colors.accent),
                    pr_pane::PrState::Closed => ("Closed".to_owned(), colors.red),
                    _ => {
                        let (passed, failed, running) = detail.check_counts();
                        let state_color = match detail.state {
                            pr_pane::PrState::Open => colors.green,
                            _ => colors.muted,
                        };
                        if failed > 0 {
                            (format!("{} · CI failed", detail.state.label()), colors.red)
                        } else if running > 0 {
                            (
                                format!("{} · CI running", detail.state.label()),
                                colors.amber,
                            )
                        } else if passed > 0 {
                            (
                                format!("{} · CI passed", detail.state.label()),
                                colors.green,
                            )
                        } else {
                            (detail.state.label().to_owned(), state_color)
                        }
                    }
                }
            } else if let Some(status) = self.pulls.results.get(&bound.url) {
                match status.state.as_str() {
                    "Merged" => ("Merged".to_owned(), colors.accent),
                    "Closed" => ("Closed".to_owned(), colors.red),
                    "Open" => ("Open".to_owned(), colors.green),
                    other if !other.is_empty() => (other.to_owned(), colors.muted),
                    _ => ("Bound".to_owned(), colors.muted),
                }
            } else if bound.loading {
                ("Loading…".to_owned(), colors.muted)
            } else {
                ("Bound".to_owned(), colors.muted)
            };
            let auto_suffix = if bound.auto_fix { " · Auto-fix" } else { "" };
            let text = format!("PR #{} · {status_part}{auto_suffix}", bound.number);
            let tip = if bound.repo.is_empty() {
                format!(
                    "Pull request #{} · Click to open Pull Request pane",
                    bound.number
                )
            } else {
                format!(
                    "{} #{} · Click to open Pull Request pane",
                    bound.repo, bound.number
                )
            };
            (text, tip, dot_color)
        });
        let status_cmd = self.prefs.settings.normalized_status_line_command();
        let status_line = (!status_cmd.is_empty())
            .then(|| self.composer_rail.status_line_text.clone())
            .flatten()
            .filter(|s| !s.is_empty());

        if diff_stats.is_none()
            && unresolved_comments == 0
            && pr_capsule.is_none()
            && status_line.is_none()
        {
            return;
        }

        let mut action = None;
        let gap = 6.0_f32;
        ui.horizontal(|ui| {
            ui.set_height(22.0);
            ui.spacing_mut().item_spacing.x = gap;
            let mut remaining = ui.available_width();

            if let Some((added, removed, count)) = diff_stats
                && remaining >= 56.0
            {
                let tip = format!(
                    "{count} modified file{} (+{added} -{removed}) · Click to toggle Changes",
                    if count == 1 { "" } else { "s" }
                );
                let (used, resp) = if added > 0 || removed > 0 {
                    let plus = format!("+{added}");
                    let minus = format!(" -{removed}");
                    let a11y = format!("Changes +{added} -{removed}");
                    draw_rail_pill(
                        ui,
                        "rail-diff",
                        None,
                        &[(&plus, colors.green), (&minus, colors.red)],
                        &tip,
                        &a11y,
                        self.inspector_panel,
                        true,
                        remaining.min(130.0),
                    )
                } else {
                    let files_label = if count == 1 {
                        "1 modified".to_owned()
                    } else {
                        format!("{count} modified")
                    };
                    draw_rail_pill(
                        ui,
                        "rail-diff",
                        Some((Icon::File, colors.muted)),
                        &[(&files_label, colors.text)],
                        &tip,
                        &files_label,
                        self.inspector_panel,
                        true,
                        remaining.min(130.0),
                    )
                };
                if resp.is_some_and(|r| r.clicked()) {
                    action = Some(RailAction::ToggleChanges);
                }
                if used > 0.0 {
                    remaining = (remaining - used - gap).max(0.0);
                }
            }

            if let Some((ref pr_text, ref pr_tip, pr_color)) = pr_capsule
                && remaining >= 84.0
            {
                let (used, resp) = draw_rail_pill(
                    ui,
                    "rail-pr",
                    Some((Icon::Branch, pr_color)),
                    &[(pr_text, colors.text)],
                    pr_tip,
                    pr_text,
                    self.pr_pane.open,
                    true,
                    remaining.min(240.0),
                );
                if resp.is_some_and(|r| r.clicked()) {
                    action = Some(RailAction::OpenPrPane);
                }
                if used > 0.0 {
                    remaining = (remaining - used - gap).max(0.0);
                }
            }

            if unresolved_comments > 0 && remaining >= 68.0 {
                let label = if unresolved_comments == 1 {
                    "1 comment".to_owned()
                } else {
                    format!("{unresolved_comments} comments")
                };
                let (used, resp) = draw_rail_pill(
                    ui,
                    "rail-comments",
                    Some((Icon::Quote, colors.amber)),
                    &[(&label, colors.text)],
                    "Unresolved review comments · Click to open Changes",
                    &label,
                    false,
                    true,
                    remaining.min(130.0),
                );
                if resp.is_some_and(|r| r.clicked()) {
                    action = Some(RailAction::OpenReviewComments);
                }
                if used > 0.0 {
                    remaining = (remaining - used - gap).max(0.0);
                }
            }

            if let Some(ref line) = status_line
                && remaining >= 64.0
            {
                let tip = format!("Status line ({status_cmd})\n{line}");
                let a11y = format!("Status line: {line}");
                let _ = draw_rail_pill(
                    ui,
                    "rail-status-line",
                    Some((Icon::Terminal, colors.dim)),
                    &[(line, colors.muted)],
                    &tip,
                    &a11y,
                    false,
                    false,
                    remaining,
                );
            }
        });
        ui.add_space(5.0);

        if let Some(action) = action {
            self.kanban.open = false;
            self.automation.open = false;
            self.settings_open = false;
            match action {
                RailAction::OpenBranches => {
                    self.files.close();
                    self.background_tasks.open = false;
                    self.pr_pane.close();
                    self.inspector_panel = true;
                    self.prefs.hide_inspector = false;
                    self.changes.open_git_branches();
                    self.changes.invalidate();
                    self.refresh_workspace();
                }
                RailAction::ToggleChanges => {
                    self.files.close();
                    self.background_tasks.open = false;
                    self.pr_pane.close();
                    self.inspector_panel = !self.inspector_panel;
                    self.prefs.hide_inspector = false;
                    if self.inspector_panel {
                        self.changes.open_git_source();
                        self.changes.invalidate();
                        self.refresh_workspace();
                    }
                }
                RailAction::OpenReviewComments => {
                    self.files.close();
                    self.background_tasks.open = false;
                    self.pr_pane.close();
                    self.inspector_panel = true;
                    self.prefs.hide_inspector = false;
                    self.changes.review_comments.expand_panel();
                    self.changes.invalidate();
                    self.refresh_workspace();
                }
                RailAction::OpenPrPane => {
                    self.files.close();
                    self.inspector_panel = false;
                    self.background_tasks.open = false;
                    self.background_tasks.expanded = false;
                    self.pr_pane.open = !self.pr_pane.open;
                    if !self.pr_pane.open {
                        self.pr_pane.expanded = false;
                    }
                    self.prefs.hide_inspector = false;
                }
            }
        }
    }

    pub(super) fn start_composer_branch_load(&mut self, ctx: &egui::Context) {
        if self.demo || !self.workspace.is_git {
            return;
        }
        let root = self.workspace.root.clone();
        if root.as_os_str().is_empty() {
            return;
        }
        if self.composer_rail.branches_root.as_ref() != Some(&root) {
            self.composer_rail.branches_snapshot = None;
        }
        self.composer_rail.branches_root = Some(root.clone());
        self.composer_rail.branches_error = None;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.composer_rail.branches_rx =
            Some(workspace::read_only::Request::new(rx, cancel.clone()));
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("pui-composer-branches".into())
            .spawn(move || {
                let res = workspace::branches::read(&root, &cancel);
                if !cancel.load(Ordering::Acquire) {
                    let _ = tx.send(res);
                    ctx.request_repaint();
                }
            });
    }

    fn run_composer_git_op(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(&AtomicBool) -> Result<ComposerGitDone, String> + Send + 'static,
    ) {
        if self.composer_rail.git_op_rx.is_some() {
            return;
        }
        self.composer_rail.git_op_error = None;
        let (tx, rx) = mpsc::channel();
        self.composer_rail.git_op_rx = Some(rx);
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("pui-composer-git-op".into())
            .spawn(move || {
                let cancel = AtomicBool::new(false);
                let _ = tx.send(work(&cancel));
                ctx.request_repaint();
            });
    }

    fn show_composer_branch_popup(
        &mut self,
        ctx: &egui::Context,
        anchor: &egui::Response,
    ) -> Option<RailAction> {
        let popup_id = egui::Id::new("composer-rail-branch-popup");
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.composer_rail.branch_popup_open = false;
            egui::Popup::close_id(ctx, popup_id);
            return None;
        }

        let colors = theme::palette(ctx);
        let width = (ctx.screen_rect().width() - 32.0).clamp(240.0, 304.0);
        let busy = self.composer_rail.git_op_rx.is_some();
        let mut open_git_tab = false;
        let mut switch_target: Option<String> = None;
        let mut create_target: Option<String> = None;
        let mut create_worktree_now = false;

        egui::Popup::from_response(anchor)
            .id(popup_id)
            .open_memory(None)
            .width(width)
            .layout(Layout::top_down_justified(Align::Min))
            .frame(prompt_ui::popup(ctx))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let inner_w = (width - 20.0).max(160.0);
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                prompt_ui::style(ui);
                ui.spacing_mut().item_spacing.y = 6.0;

                // Header row: title + quick link to full Git tab.
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Switch branch")
                            .size(12.0)
                            .strong()
                            .color(colors.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Open Git tab ↗")
                                        .size(11.0)
                                        .color(colors.muted),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            open_git_tab = true;
                        }
                    });
                });

                // Searchable branch input (`34px` tall, properly padded).
                let search_resp = egui::Frame::new()
                    .fill(prompt_ui::background(ctx))
                    .stroke(Stroke::new(1.0, prompt_ui::border(ctx)))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            icons::inline(ui, Icon::Search, colors.dim);
                            let field_w = (ui.available_width() - 2.0).max(40.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut self.composer_rail.branch_query)
                                    .id_salt("composer-branch-search")
                                    .font(FontId::proportional(12.5))
                                    .frame(false)
                                    .margin(egui::Margin::ZERO)
                                    .desired_width(field_w)
                                    .char_limit(120)
                                    .hint_text(
                                        RichText::new("Search or type new branch…")
                                            .size(12.0)
                                            .color(colors.dim),
                                    ),
                            )
                        })
                        .inner
                    })
                    .inner;
                if std::mem::take(&mut self.composer_rail.branch_focus_search) {
                    search_resp.request_focus();
                }

                if let Some(err) = self
                    .composer_rail
                    .git_op_error
                    .as_deref()
                    .or(self.composer_rail.branches_error.as_deref())
                {
                    egui::Frame::new()
                        .fill(colors.red.gamma_multiply(0.10))
                        .stroke(Stroke::new(1.0, colors.red.gamma_multiply(0.32)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width((inner_w - 18.0).max(80.0));
                            ui.add(
                                egui::Label::new(RichText::new(err).size(11.0).color(colors.red))
                                    .wrap(),
                            );
                        });
                }

                // Local branches list.
                let query = self.composer_rail.branch_query.trim().to_owned();
                let q_lower = query.to_lowercase();
                if self.composer_rail.branches_rx.is_some()
                    && self.composer_rail.branches_snapshot.is_none()
                {
                    ui.label(theme::small(ui, "Loading local branches…"));
                } else if let Some(snapshot) = &self.composer_rail.branches_snapshot {
                    let current_name = match &snapshot.current {
                        workspace::branches::Current::Local(n) => Some(n.as_str()),
                        workspace::branches::Current::Detached => None,
                    };
                    let filtered: Vec<&String> = snapshot
                        .local
                        .iter()
                        .filter(|b| q_lower.is_empty() || b.to_lowercase().contains(&q_lower))
                        .collect();
                    let exact_exists = snapshot.local.iter().any(|b| b == &query);

                    if search_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !busy
                        && !query.is_empty()
                    {
                        if let Some(first) = filtered.first()
                            && (exact_exists || filtered.len() == 1)
                        {
                            if current_name != Some(first.as_str()) {
                                switch_target = Some((*first).clone());
                            }
                        } else if workspace::branches::create::valid_name(&query) {
                            create_target = Some(query.clone());
                        }
                    }

                    egui::ScrollArea::vertical()
                        .id_salt("composer-branch-scroll")
                        .max_height(196.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if filtered.is_empty() && query.is_empty() {
                                ui.label(theme::small(ui, "No local branches."));
                            }
                            for name in &filtered {
                                let is_current = current_name == Some(name.as_str());
                                let (row_rect, row_resp) = ui.allocate_exact_size(
                                    egui::vec2(inner_w, 28.0),
                                    if busy || is_current {
                                        Sense::hover()
                                    } else {
                                        Sense::click()
                                    },
                                );
                                if !busy && !is_current && row_resp.hovered() {
                                    ui.painter().rect_filled(row_rect, 6, colors.hover);
                                } else if is_current {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        6,
                                        colors.accent_bg.gamma_multiply(0.55),
                                    );
                                }
                                icons::draw(
                                    ui,
                                    egui::Rect::from_center_size(
                                        row_rect.left_center() + egui::vec2(12.0, 0.0),
                                        Vec2::splat(13.0),
                                    ),
                                    Icon::Branch,
                                    if is_current {
                                        colors.accent
                                    } else {
                                        colors.muted
                                    },
                                );
                                let right_pad = if is_current { 28.0 } else { 8.0 };
                                let mut job = egui::text::LayoutJob::single_section(
                                    (*name).clone(),
                                    egui::TextFormat {
                                        font_id: FontId::proportional(12.0),
                                        color: colors.text,
                                        ..Default::default()
                                    },
                                );
                                job.wrap = egui::text::TextWrapping {
                                    max_width: (inner_w - 26.0 - right_pad).max(30.0),
                                    max_rows: 1,
                                    break_anywhere: true,
                                    overflow_character: Some('…'),
                                };
                                let galley = ui.fonts(|f| f.layout_job(job));
                                ui.painter().galley(
                                    egui::pos2(
                                        row_rect.left() + 25.0,
                                        row_rect.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    colors.text,
                                );
                                if is_current {
                                    icons::draw(
                                        ui,
                                        egui::Rect::from_center_size(
                                            row_rect.right_center() - egui::vec2(12.0, 0.0),
                                            Vec2::splat(13.0),
                                        ),
                                        Icon::Check,
                                        colors.accent,
                                    );
                                }
                                if !busy
                                    && !is_current
                                    && row_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                {
                                    switch_target = Some((*name).clone());
                                }
                            }

                            // 1-click create from query when typed branch does not exist yet.
                            if !query.is_empty()
                                && !exact_exists
                                && workspace::branches::create::valid_name(&query)
                            {
                                let (c_rect, c_resp) = ui.allocate_exact_size(
                                    egui::vec2(inner_w, 28.0),
                                    if busy { Sense::hover() } else { Sense::click() },
                                );
                                if !busy && c_resp.hovered() {
                                    ui.painter().rect_filled(c_rect, 6, colors.hover);
                                }
                                icons::draw(
                                    ui,
                                    egui::Rect::from_center_size(
                                        c_rect.left_center() + egui::vec2(12.0, 0.0),
                                        Vec2::splat(13.0),
                                    ),
                                    Icon::Plus,
                                    colors.accent,
                                );
                                let label = format!("Create & switch to \"{query}\"");
                                let mut job = egui::text::LayoutJob::single_section(
                                    label,
                                    egui::TextFormat {
                                        font_id: FontId::proportional(12.0),
                                        color: colors.accent,
                                        ..Default::default()
                                    },
                                );
                                job.wrap = egui::text::TextWrapping {
                                    max_width: (inner_w - 32.0).max(30.0),
                                    max_rows: 1,
                                    break_anywhere: true,
                                    overflow_character: Some('…'),
                                };
                                let galley = ui.fonts(|f| f.layout_job(job));
                                ui.painter().galley(
                                    egui::pos2(
                                        c_rect.left() + 25.0,
                                        c_rect.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    colors.accent,
                                );
                                if !busy
                                    && c_resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                {
                                    create_target = Some(query.clone());
                                }
                            }
                        });
                }

                // Divider + Create new branch inline drawer.
                let (sep1, _) =
                    ui.allocate_exact_size(egui::vec2(inner_w, 1.0), Sense::hover());
                ui.painter().rect_filled(sep1, 0, colors.border);

                if !self.composer_rail.creating_branch {
                    let (btn_rect, btn_resp) = ui.allocate_exact_size(
                        egui::vec2(inner_w, 28.0),
                        if busy { Sense::hover() } else { Sense::click() },
                    );
                    if !busy && btn_resp.hovered() {
                        ui.painter().rect_filled(btn_rect, 6, colors.hover);
                    }
                    icons::draw(
                        ui,
                        egui::Rect::from_center_size(
                            btn_rect.left_center() + egui::vec2(12.0, 0.0),
                            Vec2::splat(13.0),
                        ),
                        Icon::Plus,
                        colors.text,
                    );
                    ui.painter().text(
                        btn_rect.left_center() + egui::vec2(25.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        "Create new branch…",
                        FontId::proportional(12.0),
                        colors.text,
                    );
                    if !busy
                        && btn_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        self.composer_rail.creating_branch = true;
                        self.composer_rail.focus_new_branch = true;
                        if self.composer_rail.new_branch_name.is_empty() && !query.is_empty() {
                            self.composer_rail.new_branch_name = query;
                        }
                    }
                } else {
                    ui.label(theme::small(ui, "New branch name"));
                    let name_resp = egui::Frame::new()
                        .fill(prompt_ui::background(ctx))
                        .stroke(Stroke::new(1.0, prompt_ui::border(ctx)))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut self.composer_rail.new_branch_name,
                                )
                                .id_salt("composer-new-branch-input")
                                .font(FontId::proportional(12.5))
                                .frame(false)
                                .margin(egui::Margin::ZERO)
                                .desired_width(ui.available_width())
                                .char_limit(120)
                                .hint_text("feat/my-branch"),
                            )
                        })
                        .inner;
                    if std::mem::take(&mut self.composer_rail.focus_new_branch) {
                        name_resp.request_focus();
                    }
                    let trimmed = self.composer_rail.new_branch_name.trim().to_owned();
                    let can_create =
                        !busy && workspace::branches::create::valid_name(&trimmed);
                    if name_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && can_create
                    {
                        create_target = Some(trimmed.clone());
                    }
                    ui.horizontal(|ui| {
                        if prompt_ui::button(
                            ui,
                            "Create & switch",
                            prompt_ui::Button::Primary,
                            can_create,
                        )
                        .clicked()
                        {
                            create_target = Some(trimmed);
                        }
                        if prompt_ui::button(
                            ui,
                            "Cancel",
                            prompt_ui::Button::Secondary,
                            !busy,
                        )
                        .clicked()
                        {
                            self.composer_rail.creating_branch = false;
                        }
                    });
                }

                // Divider + Worktree Isolation toggle + 1-click worktree creation.
                let (sep2, _) =
                    ui.allocate_exact_size(egui::vec2(inner_w, 1.0), Sense::hover());
                ui.painter().rect_filled(sep2, 0, colors.border);

                prompt_ui::compact_toggle_row(
                    ui,
                    &mut self.composer_rail.auto_worktree,
                    "Auto-create worktree on send",
                );
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Isolates agent edits on a fresh worktree branch.")
                            .size(10.5)
                            .color(colors.dim),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new("Enter now")
                                        .size(11.0)
                                        .color(colors.accent),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(
                                "Create a fresh isolated Git worktree right now and switch this chat into it",
                            )
                            .clicked()
                        {
                            create_worktree_now = true;
                        }
                    });
                });
            });

        if !egui::Popup::is_id_open(ctx, popup_id) {
            self.composer_rail.branch_popup_open = false;
        }
        if open_git_tab {
            self.composer_rail.branch_popup_open = false;
            egui::Popup::close_id(ctx, popup_id);
            return Some(RailAction::OpenBranches);
        }
        if let Some(branch_name) = switch_target {
            let root = self.workspace.root.clone();
            self.run_composer_git_op(ctx, move |cancel| {
                workspace::branches::create::quick_switch(&root, &branch_name, cancel)
                    .map(|()| ComposerGitDone::BranchSwitched)
            });
        } else if let Some(new_name) = create_target {
            let root = self.workspace.root.clone();
            self.run_composer_git_op(ctx, move |cancel| {
                workspace::branches::create::create_and_switch(&root, &new_name, cancel)
                    .map(|()| ComposerGitDone::BranchSwitched)
            });
        } else if create_worktree_now {
            let root = self.workspace.root.clone();
            self.run_composer_git_op(ctx, move |_cancel| {
                create_named_user_worktree(&root).map(ComposerGitDone::WorktreeCreated)
            });
        }
        None
    }
}

fn create_named_user_worktree(root: &Path) -> Result<PathBuf, String> {
    let repo_slug: String = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(24)
        .collect::<String>()
        .trim_matches('-')
        .to_owned();
    let slug = if repo_slug.is_empty() {
        "repo".to_owned()
    } else {
        repo_slug
    };
    let short_id = &uuid::Uuid::new_v4().simple().to_string()[..6];
    let branch_name = format!("worktree/{slug}-{short_id}");
    let home = dirs::data_local_dir()
        .ok_or("Cannot locate local app data directory.")?
        .join("pui/worktrees");
    std::fs::create_dir_all(&home).map_err(|_| "Cannot create worktree directory.")?;
    let path = home.join(format!("{slug}-{short_id}"));
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "worktree",
            "add",
            "-b",
            &branch_name,
        ])
        .arg(&path)
        .arg("HEAD")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::git_env::apply_to_command(&mut cmd, root);
    let status = cmd
        .status()
        .map_err(|_| "Could not start Git to create worktree.")?;
    if status.success() {
        Ok(path)
    } else {
        Err("Git could not create an isolated worktree (ensure repository has at least one commit).".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(ctx: &egui::Context) -> Pui {
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.connected = true;
        app.ultracode_ready = true;
        app.client = Some(rpc::Client::stub());
        app
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.job.text.clone(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_text(s, out);
                }
            }
            _ => {}
        }
    }

    fn render_composer(
        ctx: &egui::Context,
        app: &mut Pui,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.composer(ui, ctx);
                });
            },
        )
    }

    #[test]
    fn rail_renders_branch_diff_comments_pr_and_status_line_and_handles_clicks() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let agent_id = app.ensure_agent();
        app.workspace = Workspace {
            root: app.prefs.cwd.clone(),
            branch: "feat/composer-rail".into(),
            is_git: true,
            files: vec![
                workspace::FileChange {
                    path: "src/main.rs".into(),
                    status: " M".into(),
                    added: "14".into(),
                    removed: "3".into(),
                },
                workspace::FileChange {
                    path: "src/lib.rs".into(),
                    status: " M".into(),
                    added: "6".into(),
                    removed: "2".into(),
                },
            ],
            error: None,
        };
        let owner = app.review_comment_owner();
        app.changes
            .review_comments
            .test_seed(&app.prefs.cwd, &owner);
        app.pr_pane.bindings.insert(
            agent_id,
            pr_pane::BoundPr {
                url: "https://github.com/example/pui/pull/88".into(),
                repo: "example/pui".into(),
                number: 88,
                cwd: app.prefs.cwd.clone(),
                auto_fix: true,
                auto_merge_requested: false,
                auto_archive_on_close: false,
                auto_archived_at: None,
                auto_archive_note: None,
                auto_merge_updating: false,
                detail: Some(pr_pane::PrDetail {
                    number: 88,
                    state: pr_pane::PrState::Open,
                    checks: vec![pr_pane::PrCheck {
                        name: "test".into(),
                        status: "COMPLETED".into(),
                        conclusion: "SUCCESS".into(),
                        details_url: None,
                    }],
                    ..Default::default()
                }),
                loading: false,
                last_poll: None,
                last_notified_fingerprint: None,
                last_event_summary: None,
                last_event_at: None,
                active_autofix_agent: None,
            },
        );
        app.prefs.settings.status_line_command = "echo ready".into();
        app.composer_rail.status_line_text = Some("env: staging · clean".into());

        let output = render_composer(&ctx, &mut app, egui::vec2(1000.0, 500.0), vec![]);
        let mut texts = Vec::new();
        for s in &output.shapes {
            collect_text(&s.shape, &mut texts);
        }

        assert!(texts.iter().any(|(t, _)| t == "feat/composer-rail"));
        assert!(texts.iter().any(|(t, _)| t == "+20 -5"));
        assert!(texts.iter().any(|(t, _)| t == "1 comment"));
        assert!(
            texts
                .iter()
                .any(|(t, _)| t == "PR #88 · Open · CI passed · Auto-fix")
        );
        assert!(texts.iter().any(|(t, _)| t == "env: staging · clean"));

        // Clicking diff stats toggles Changes pane.
        let diff_center = texts
            .iter()
            .find(|(t, _)| t == "+20 -5")
            .unwrap()
            .1
            .center();
        for pressed in [true, false] {
            render_composer(
                &ctx,
                &mut app,
                egui::vec2(1000.0, 500.0),
                vec![
                    egui::Event::PointerMoved(diff_center),
                    egui::Event::PointerButton {
                        pos: diff_center,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.inspector_panel);
        assert!(!app.pr_pane.open);

        // Clicking PR capsule opens Pull Request pane and closes Changes pane.
        let output = render_composer(&ctx, &mut app, egui::vec2(1000.0, 500.0), vec![]);
        texts.clear();
        for s in &output.shapes {
            collect_text(&s.shape, &mut texts);
        }
        let pr_center = texts
            .iter()
            .find(|(t, _)| t.starts_with("PR #88"))
            .unwrap()
            .1
            .center();
        for pressed in [true, false] {
            render_composer(
                &ctx,
                &mut app,
                egui::vec2(1000.0, 500.0),
                vec![
                    egui::Event::PointerMoved(pr_center),
                    egui::Event::PointerButton {
                        pos: pr_center,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.pr_pane.open);
        assert!(!app.inspector_panel);
    }

    #[test]
    fn rail_collapses_gracefully_on_narrow_widths_in_both_themes() {
        for mode in [theme::Theme::Dark, theme::Theme::Light] {
            for width in [260.0, 360.0, 520.0] {
                let ctx = egui::Context::default();
                let mut app = app(&ctx);
                mode.apply(&ctx);
                let agent_id = app.ensure_agent();
                app.workspace = Workspace {
                    root: app.prefs.cwd.clone(),
                    branch: "feature/very-long-branch-name-for-narrow-layout".into(),
                    is_git: true,
                    files: vec![workspace::FileChange {
                        path: "a.rs".into(),
                        status: " M".into(),
                        added: "9".into(),
                        removed: "4".into(),
                    }],
                    error: None,
                };
                let owner = app.review_comment_owner();
                app.changes
                    .review_comments
                    .test_seed(&app.prefs.cwd, &owner);
                app.pr_pane.bindings.insert(
                    agent_id,
                    pr_pane::BoundPr {
                        url: "https://github.com/example/pui/pull/12".into(),
                        repo: "example/pui".into(),
                        number: 12,
                        cwd: app.prefs.cwd.clone(),
                        auto_fix: false,
                        auto_merge_requested: false,
                        auto_archive_on_close: false,
                        auto_archived_at: None,
                        auto_archive_note: None,
                        auto_merge_updating: false,
                        detail: None,
                        loading: false,
                        last_poll: None,
                        last_notified_fingerprint: None,
                        last_event_summary: None,
                        last_event_at: None,
                        active_autofix_agent: None,
                    },
                );
                app.prefs.settings.status_line_command = "echo hi".into();
                app.composer_rail.status_line_text = Some("custom status line output".into());

                let output = render_composer(&ctx, &mut app, egui::vec2(width, 480.0), vec![]);
                let screen = ctx.screen_rect().expand(2.0);
                let mut texts = Vec::new();
                for s in &output.shapes {
                    collect_text(&s.shape, &mut texts);
                }
                for (label, rect) in &texts {
                    assert!(
                        rect.right() <= screen.right(),
                        "Rail text overflowed narrow viewport ({width}): {label:?} {rect:?} vs {screen:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn custom_status_line_command_takes_trimmed_first_line_and_enforces_timeout() {
        let dir = std::env::temp_dir().join(format!("pui-rail-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = run_status_line_command(
            &dir,
            "printf '  first line ok \\r\\nsecond line ignored\\n'",
            Duration::from_secs(2),
        );
        assert_eq!(out.as_deref(), Some("first line ok"));

        let failed = run_status_line_command(&dir, "exit 1", Duration::from_secs(2));
        assert!(failed.is_none());

        let start = Instant::now();
        let timed_out = run_status_line_command(&dir, "sleep 5", Duration::from_millis(120));
        assert!(timed_out.is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
