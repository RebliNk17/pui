//! Project-local terminals dock below the chat; hiding never kills the shell.
use super::*;
use crate::terminal::Session;
use std::{collections::BTreeMap, path::Path};
mod agent_api;
mod blocks;
mod capture;
mod chrome;
mod find;
mod persistence;
mod tabs;
pub(super) use persistence::SavedTabs;

type Selection = Option<((u16, u16), (u16, u16))>;

#[derive(Default)]
pub(super) struct Terminals {
    open: bool,
    expanded: bool,
    root: PathBuf,
    projects: BTreeMap<PathBuf, Project>,
    focus: bool,
    confirm_stop: Option<(PathBuf, u64)>,
    controls: Vec<egui::Id>,
    restored_roots: std::collections::BTreeSet<PathBuf>,
    restore_guard: bool,
    demo_context: bool,
    next_short_id: u64,
    find: find::TerminalFind,
    show_blocks: bool,
}
#[derive(Default)]
struct Tab {
    id: u64,
    tab_id: String,
    label: u64,
    session: Option<Session>,
    starting: Option<Receiver<Result<Session, String>>>,
    error: Option<String>,
    selection: Selection,
    scroll: f32,
    demo: Option<vt100::Parser>,
    restored: bool,
    /// Input queued while the shell is still starting (e.g. Run in terminal).
    pending: Vec<u8>,
    blocks: Vec<blocks::CommandBlock>,
    input_line_buf: String,
    agent_driving: bool,
    agent_paused: bool,
    demo_seq: u64,
}

#[derive(Default)]
struct Project {
    tabs: Vec<Tab>,
    selected: usize,
    next_label: u64,
}
impl Project {
    fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.selected)
    }
    fn active_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.selected)
    }
}
impl Tab {
    fn input_id(&self) -> egui::Id {
        egui::Id::new(("project-terminal-input", self.id))
    }
    fn focus(&self, ctx: &egui::Context) {
        ctx.memory_mut(|memory| {
            memory.request_focus_with_filter(
                self.input_id(),
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
    }
    fn running(&self) -> bool {
        self.starting.is_some() || self.session.as_ref().is_some_and(Session::running)
    }
}

impl Terminals {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
    pub(super) fn context_inputs(&mut self, ctx: &egui::Context, visible: bool) {
        for tab in self
            .projects
            .values_mut()
            .flat_map(|project| project.tabs.iter_mut())
        {
            tabs::poll_tab(tab);
        }
        if visible && self.open {
            capture::inputs(ctx);
            self.tab_inputs(ctx);
        } else {
            capture::clear(ctx);
        }
    }
    pub(super) fn demo_tabs(&mut self, ctx: &egui::Context) {
        self.start(ctx, true);
        self.start(ctx, true);
        if let Some(group) = self.projects.get_mut(&self.root) {
            for tab in &mut group.tabs {
                if let Some(parser) = &mut tab.demo {
                    parser.process(
                        format!(
                            "\r\nShell {} · independent demo screen\r\nNo process or provider was started.\r\n",
                            tab.label
                        )
                        .as_bytes(),
                    );
                    tab.demo_seq = tab.demo_seq.wrapping_add(1);
                }
            }
        }
    }
    pub(super) fn demo_context(&mut self) {
        if let Some(project) = self
            .projects
            .get_mut(&self.root)
            .and_then(Project::active_mut)
            && let Some(parser) = project.demo.as_mut()
        {
            parser.process(b"\x1b[2J\x1b[HBuild complete: 42 tests passed.\r\nNo commands are sent by adding context.\r\n");
            project.demo_seq = project.demo_seq.wrapping_add(1);
            project.selection = Some(((0, 0), (0, 31)));
            self.demo_context = true;
        }
    }
    pub(super) fn restore_saved_layout(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        layout: (bool, bool),
    ) {
        self.set_layout(ctx, layout);
        self.restore_guard = true;
        self.root = root.into();
        if layout.0
            && !self.projects.contains_key(root)
            && self.projects.len() + self.restored_roots.len() < tabs::MAX_TOTAL_TABS
            && self.total_tabs() < tabs::MAX_TOTAL_TABS
        {
            self.restored_roots.insert(root.into());
        }
    }
    pub(super) fn layout(&self) -> (bool, bool) {
        (self.open, self.expanded)
    }
    pub(super) fn set_layout(&mut self, ctx: &egui::Context, (open, expanded): (bool, bool)) {
        self.close(ctx);
        self.open = open;
        self.expanded = expanded;
        self.confirm_stop = None;
    }
    pub(super) fn navigation_state(&self) -> Option<bool> {
        self.open.then_some(self.expanded)
    }
    pub(super) fn restore_navigation(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        demo: bool,
        state: Option<bool>,
    ) {
        if let Some(expanded) = state {
            if !self.open {
                self.toggle(ctx, root, demo);
            }
            self.expanded = expanded;
        }
    }
    pub(super) fn close(&mut self, ctx: &egui::Context) {
        capture::clear(ctx);
        self.find.close();
        self.open = false;
        self.focus = false;
        self.surrender_focus(ctx);
    }
    pub(super) fn confirming_stop(&self) -> bool {
        self.confirm_stop.is_some()
    }
    pub(super) fn focused(&self, ctx: &egui::Context) -> bool {
        self.open && self.owns_focus(ctx)
    }
    pub(super) fn running(&self) -> bool {
        self.projects
            .values()
            .any(|project| project.tabs.iter().any(Tab::running))
    }
    pub(super) fn shutdown(&mut self) {
        self.projects.clear();
        self.restored_roots.clear();
    }
    pub(super) fn toggle(&mut self, ctx: &egui::Context, root: &Path, demo: bool) {
        self.open = !self.open;
        if self.open {
            self.workspace(ctx, root, demo);
            self.open_shell(ctx, demo);
            self.focus = true;
        } else {
            capture::clear(ctx);
            self.find.close();
            self.surrender_focus(ctx);
        }
    }
    pub(super) fn next_short_tab_id(&mut self) -> String {
        self.next_short_id = self.next_short_id.saturating_add(1);
        format!("term-{}", self.next_short_id)
    }
    /// Open the Terminal pane for this project and ensure an active shell tab exists.
    pub(super) fn open_for_run(&mut self, ctx: &egui::Context, root: &Path, demo: bool) {
        if !self.open {
            self.toggle(ctx, root, demo);
        } else {
            self.workspace(ctx, root, demo);
            self.open_shell(ctx, demo);
        }
        let usable = |tab: &Tab| {
            tab.starting.is_some()
                || tab.session.as_ref().is_some_and(Session::running)
                || tab.demo.is_some()
        };
        if !self
            .projects
            .get(&self.root)
            .and_then(Project::active)
            .is_some_and(usable)
        {
            self.start(ctx, demo);
        }
    }
    /// Run a command from a chat reply in this project's active shell,
    /// opening the terminal (and a shell) when needed.
    pub(super) fn run_command(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        demo: bool,
        command: &str,
    ) {
        self.open_for_run(ctx, root, demo);
        self.send_user_command(ctx, command);
    }
    fn send_user_command(&mut self, ctx: &egui::Context, command: &str) {
        let Some(tab) = self
            .projects
            .get_mut(&self.root)
            .and_then(Project::active_mut)
        else {
            return;
        };
        blocks::record_block(tab, command, blocks::BlockSource::User);
        let mut input = command
            .replace("\r\n", "\n")
            .replace('\n', "\r")
            .into_bytes();
        input.push(b'\r');
        if let Some(parser) = &mut tab.demo {
            parser.process(command.replace('\n', "\r\n").as_bytes());
            parser.process(b"\r\nDemo mode: the command was not run.\r\n");
            tab.demo_seq = tab.demo_seq.wrapping_add(1);
            blocks::sync_running_block(tab);
        } else if let Some(session) = tab.session.as_ref().filter(|s| s.running()) {
            if let Err(error) = session.send(input) {
                tab.error = Some(error);
            }
        } else {
            tab.pending.extend(input);
        }
        tab.focus(ctx);
        self.focus = true;
        ctx.request_repaint();
    }
    fn clear_active_tab(&mut self, ctx: &egui::Context) {
        let Some(tab) = self
            .projects
            .get_mut(&self.root)
            .and_then(Project::active_mut)
        else {
            return;
        };
        tab.selection = None;
        tab.blocks.clear();
        tab.input_line_buf.clear();
        self.find.invalidate();
        if let Some(parser) = &mut tab.demo {
            crate::terminal::clear_display(parser);
            tab.demo_seq = tab.demo_seq.wrapping_add(1);
        }
        if let Some(session) = &mut tab.session {
            {
                let mut state = session.state.lock().unwrap();
                crate::terminal::clear_display(&mut state.parser);
                state.output_seq = state.output_seq.wrapping_add(1);
            }
            if session.running() {
                let _ = session.send(vec![12]);
            }
        }
        tab.focus(ctx);
        self.focus = true;
        ctx.request_repaint();
    }
    fn workspace(&mut self, ctx: &egui::Context, root: &Path, demo: bool) {
        if self.root != root {
            capture::clear(ctx);
            self.find.invalidate();
            self.root = root.to_path_buf();
            self.focus = true;
            self.confirm_stop = None;
        }
        if !self.projects.contains_key(root)
            && !self.restored_roots.contains(root)
            && !self.restore_guard
        {
            self.start(ctx, demo);
        }
    }
    fn open_shell(&mut self, ctx: &egui::Context, demo: bool) {
        // Opening Terminal is the launch action. Hydrating a saved layout is not.
        // Reuse the selected placeholder instead of adding a duplicate shell tab.
        if self
            .projects
            .get(&self.root)
            .and_then(Project::active)
            .is_some_and(|tab| tab.restored)
        {
            self.activate_restored(ctx, demo);
        } else if self
            .projects
            .get(&self.root)
            .is_none_or(|project| project.tabs.is_empty())
        {
            self.start(ctx, demo);
        }
    }
    fn can_start(&self) -> bool {
        let reserved = usize::from(self.restored_roots.contains(&self.root));
        self.projects
            .get(&self.root)
            .is_none_or(|project| project.tabs.len() < tabs::MAX_TABS)
            && self.total_tabs().saturating_sub(reserved) < tabs::MAX_TOTAL_TABS
            && (self.projects.contains_key(&self.root)
                || (self.projects.len() + self.restored_roots.len()).saturating_sub(reserved)
                    < tabs::MAX_TOTAL_TABS)
    }
    fn start(&mut self, ctx: &egui::Context, demo: bool) {
        if !self.can_start() {
            return;
        }
        self.restored_roots.remove(&self.root);
        let label = self
            .projects
            .get(&self.root)
            .map_or(1, |project| project.next_label.saturating_add(1));
        let tab_id = self.next_short_tab_id();
        let mut project = Tab {
            id: next_tab_id(),
            tab_id,
            label,
            ..Default::default()
        };
        launch(&mut project, ctx, &self.root, demo);
        let group = self.projects.entry(self.root.clone()).or_default();
        group.next_label = label;
        group.tabs.push(project);
        group.selected = group.tabs.len() - 1;
        self.find.invalidate();
        self.focus = true;
        capture::clear(ctx);
    }
    pub(super) fn show(&mut self, ctx: &egui::Context, root: &Path, demo: bool) -> bool {
        self.workspace(ctx, root, demo);
        let colors = theme::palette(ctx);
        let height = ctx.available_rect().height();
        let frame = egui::Frame::new()
            .fill(colors.bg)
            .inner_margin(egui::Margin::ZERO)
            .stroke(Stroke::new(1.0, colors.border.gamma_multiply(0.8)));
        let expanded = self.expanded;
        if expanded {
            egui::CentralPanel::default()
                .frame(frame)
                .show(ctx, |ui| self.content(ui, demo));
        } else {
            egui::TopBottomPanel::bottom("project-terminal")
                .resizable(true)
                .default_height((height * 0.38).clamp(180.0, 320.0))
                .height_range(140.0..=(height * 0.75).max(140.0))
                .frame(frame)
                .show(ctx, |ui| self.content(ui, demo));
        }
        if let Some((root, id)) = self.confirm_stop.clone() {
            let Some(label) = self
                .projects
                .get(&root)
                .and_then(|project| project.tabs.iter().find(|tab| tab.id == id))
                .map(|tab| tab.label)
            else {
                self.confirm_stop = None;
                return expanded;
            };
            let choice = confirmations::Dialog::new(
                "stop-project-terminal",
                "Stop this terminal?",
                "This ends its shell and interrupts any commands still running.",
                "Keep running",
                "Stop terminal",
            )
            .show(ctx, |ui| {
                confirmations::note(
                    ui,
                    &format!(
                        "Shell {} · Project: {}\nOther shell tabs, files and chat sessions will be kept.",
                        label,
                        root.display()
                    ),
                );
            });
            match choice {
                Some(confirmations::Choice::Cancel) => self.confirm_stop = None,
                Some(confirmations::Choice::Confirm) => {
                    self.close_tab(ctx, &root, id);
                    self.confirm_stop = None;
                    // The adjacent surviving PTY gets focus on the next frame,
                    // not the confirmation's Enter event in this one.
                    tabs::consume_activation(ctx);
                }
                None => {}
            }
        }
        expanded
    }
    fn content(&mut self, ui: &mut egui::Ui, demo: bool) {
        if self.restored_roots.contains(&self.root) {
            self.controls.clear();
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    prompt_ui::heading(
                        ui,
                        "Terminal restored · not running",
                        "The previous process was not restarted. Start a shell explicitly to continue.",
                    );
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        let start = prompt_ui::button(
                            ui,
                            "Start shell",
                            prompt_ui::Button::Primary,
                            self.can_start()
                                && prompt_ui::keyboard_available(ui)
                                && !egui::Popup::is_any_open(ui.ctx()),
                        )
                        .on_disabled_hover_text(
                            "Close another terminal tab first · maximum 32 per window.",
                        );
                        self.controls.push(start.id);
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                egui::Id::new("terminal-legacy-start"),
                                (start.id, start.rect, start.enabled()),
                            );
                        });
                        if start.clicked() {
                            tabs::consume_activation(ui.ctx());
                            self.start(ui.ctx(), demo);
                            self.focus = true;
                        }
                        let hide = prompt_ui::button(
                            ui,
                            "Hide terminal",
                            prompt_ui::Button::Secondary,
                            true,
                        );
                        self.controls.push(hide.id);
                        if hide.clicked() {
                            self.close(ui.ctx());
                        }
                        if self.expanded {
                            let restore = prompt_ui::button(
                                ui,
                                "Restore chat",
                                prompt_ui::Button::Secondary,
                                true,
                            );
                            self.controls.push(restore.id);
                            if restore.clicked() {
                                self.expanded = false;
                            }
                        }
                    });
                });
            return;
        }

        let colors = theme::palette(ui.ctx());
        let mut capture_button = None;
        let mut clear_clicked = false;
        self.controls.clear();

        let (running, available, agent_driving, has_live_tab) = self
            .projects
            .get(&self.root)
            .and_then(Project::active)
            .map_or((false, false, false, false), |tab| {
                (
                    tab.running(),
                    tab.session.is_some() || tab.demo.is_some(),
                    tab.agent_driving,
                    !tab.restored && (tab.session.is_some() || tab.demo.is_some()),
                )
            });

        // 1. Compact 36px top tab strip + monochrome vector action icons.
        let top_bar = egui::TopBottomPanel::top("terminal-top-bar")
            .exact_height(36.0)
            .frame(
                egui::Frame::new()
                    .fill(colors.sidebar)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().interact_size.y = 24.0;
                    ui.spacing_mut().item_spacing.x = 4.0;

                    let right_count = if running { 7.0 } else { 6.0 };
                    let right_reserve = right_count * 26.0 + 10.0;
                    let max_strip_w = (ui.available_width() - right_reserve - 22.0).max(60.0);

                    icons::inline(ui, Icon::Terminal, colors.muted);
                    self.top_tab_strip(ui, demo, max_strip_w);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;

                        let hide =
                            icons::button(ui, Icon::Close, "Hide terminal · commands keep running");
                        self.controls.push(hide.id);
                        if hide.clicked() {
                            self.close(ui.ctx());
                        }

                        let expand = icons::button(
                            ui,
                            if self.expanded {
                                Icon::Collapse
                            } else {
                                Icon::Expand
                            },
                            if self.expanded {
                                "Restore terminal"
                            } else {
                                "Expand terminal"
                            },
                        );
                        self.controls.push(expand.id);
                        if expand.clicked() {
                            self.expanded = !self.expanded;
                        }

                        let clear = ui
                            .add_enabled_ui(available, |ui| {
                                icons::button(
                                    ui,
                                    Icon::Trash,
                                    "Clear terminal screen and scrollback",
                                )
                            })
                            .inner;
                        self.controls.push(clear.id);
                        if clear.clicked() {
                            clear_clicked = true;
                        }

                        let blocks_btn = ui
                            .add_enabled_ui(available, |ui| {
                                icons::toggle_button(
                                    ui,
                                    Icon::Command,
                                    "Command blocks · inspect, copy, quote or re-run commands",
                                    self.show_blocks,
                                )
                            })
                            .inner;
                        self.controls.push(blocks_btn.id);
                        if blocks_btn.clicked() {
                            self.show_blocks = !self.show_blocks;
                        }

                        let find_btn = ui
                            .add_enabled_ui(available, |ui| {
                                icons::toggle_button(
                                    ui,
                                    Icon::Search,
                                    "Find in terminal (Cmd+F)",
                                    self.find.open,
                                )
                            })
                            .inner;
                        self.controls.push(find_btn.id);
                        if find_btn.clicked() {
                            if self.find.open {
                                self.find.close();
                                self.focus = true;
                            } else {
                                self.find.open();
                            }
                        }

                        capture_button = Some(
                            ui.add_enabled_ui(available, |ui| {
                                let response = icons::button(
                                    ui,
                                    Icon::Details,
                                    "Add terminal context to chat",
                                );
                                response.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        available,
                                        "Add terminal context to chat",
                                    )
                                });
                                #[cfg(test)]
                                ui.ctx().data_mut(|data| {
                                    data.insert_temp(
                                        egui::Id::new("terminal-context-button"),
                                        response.rect,
                                    )
                                });
                                response
                            })
                            .inner,
                        );
                        if let Some(button) = &capture_button {
                            self.controls.push(button.id);
                        }

                        if running {
                            let stop = icons::button(ui, Icon::Stop, "Stop terminal…");
                            self.controls.push(stop.id);
                            #[cfg(test)]
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(
                                    egui::Id::new("terminal-tab-close"),
                                    (stop.id, stop.rect),
                                );
                            });
                            if stop.clicked() {
                                self.confirm_stop = self
                                    .projects
                                    .get(&self.root)
                                    .and_then(Project::active)
                                    .map(|tab| (self.root.clone(), tab.id));
                            }
                        }
                    });
                });
            });
        ui.painter().hline(
            top_bar.response.rect.x_range(),
            top_bar.response.rect.bottom(),
            Stroke::new(1.0, colors.border.gamma_multiply(0.65)),
        );
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::new("terminal-heading-bounds"),
                top_bar.response.rect,
            );
        });

        if clear_clicked {
            self.clear_active_tab(ui.ctx());
        }

        // 2. Slim "Agent is controlling this shell · Take over" banner.
        if agent_driving {
            let mut take_over = false;
            let banner = egui::TopBottomPanel::top("terminal-agent-banner")
                .exact_height(28.0)
                .frame(
                    egui::Frame::new()
                        .fill(colors.accent_bg.gamma_multiply(0.85))
                        .inner_margin(egui::Margin::symmetric(10, 3)),
                )
                .show_inside(ui, |ui| {
                    take_over = chrome::agent_banner(ui, &mut self.controls);
                });
            ui.painter().hline(
                banner.response.rect.x_range(),
                banner.response.rect.bottom(),
                Stroke::new(1.0, colors.accent.gamma_multiply(0.35)),
            );
            if take_over
                && let Some(tab) = self
                    .projects
                    .get_mut(&self.root)
                    .and_then(Project::active_mut)
            {
                tab.agent_paused = true;
                tab.agent_driving = false;
                tab.focus(ui.ctx());
                self.focus = true;
                tabs::consume_activation(ui.ctx());
            }
        }

        // 3. Compact Find bar (Cmd+F or Find icon).
        if self.find.open && available {
            let mut closed = false;
            let find_bar = egui::TopBottomPanel::top("terminal-find-bar")
                .exact_height(30.0)
                .frame(
                    egui::Frame::new()
                        .fill(colors.surface)
                        .inner_margin(egui::Margin::symmetric(10, 3)),
                )
                .show_inside(ui, |ui| {
                    closed = self.find.show_bar(ui, &mut self.controls);
                });
            ui.painter().hline(
                find_bar.response.rect.x_range(),
                find_bar.response.rect.bottom(),
                Stroke::new(1.0, colors.border.gamma_multiply(0.55)),
            );
            if closed && let Some(tab) = self.projects.get(&self.root).and_then(Project::active) {
                tab.focus(ui.ctx());
                self.focus = true;
            }
        }

        // 4. Slim 24px bottom status bar (workspace cwd, shell status, agent control).
        let active_cwd = self
            .projects
            .get(&self.root)
            .and_then(Project::active)
            .map(|tab| agent_api::tab_cwd(tab, &self.root))
            .unwrap_or_else(|| self.root.clone());
        let mut status_action = chrome::StatusBarAction::None;
        let status_bar = egui::TopBottomPanel::bottom("terminal-status-bar")
            .exact_height(24.0)
            .frame(
                egui::Frame::new()
                    .fill(colors.sidebar)
                    .inner_margin(egui::Margin::symmetric(10, 2)),
            )
            .show_inside(ui, |ui| {
                let active_tab = self.projects.get(&self.root).and_then(Project::active);
                status_action = chrome::status_bar(
                    ui,
                    &active_cwd,
                    active_tab,
                    self.show_blocks,
                    &mut self.controls,
                );
            });
        ui.painter().hline(
            status_bar.response.rect.x_range(),
            status_bar.response.rect.top(),
            Stroke::new(1.0, colors.border.gamma_multiply(0.65)),
        );
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::new("terminal-status-bar-bounds"),
                status_bar.response.rect,
            );
        });
        match status_action {
            chrome::StatusBarAction::None => {}
            chrome::StatusBarAction::ToggleBlocks => {
                self.show_blocks = !self.show_blocks;
            }
            chrome::StatusBarAction::ToggleAgentPause => {
                if let Some(tab) = self
                    .projects
                    .get_mut(&self.root)
                    .and_then(Project::active_mut)
                {
                    if tab.agent_paused {
                        tab.agent_paused = false;
                    } else {
                        tab.agent_paused = true;
                        tab.agent_driving = false;
                        tab.focus(ui.ctx());
                        self.focus = true;
                    }
                }
            }
        }

        // Header/chrome activation owns its Space text pair, never the PTY
        // (except when typing directly inside the Find search field).
        let find_input = find::TerminalFind::input_id();
        if ui.ctx().memory(|memory| {
            memory
                .focused()
                .is_some_and(|id| id != find_input && self.controls.contains(&id))
        }) {
            tabs::consume_activation(ui.ctx());
        }

        // 5. Full-width PTY canvas + optional Command Blocks drawer/overlay.
        let mut pending_block_action = None;
        let mut close_blocks_overlay = false;
        let root_path = self.root.clone();
        let show_blocks_now = self.show_blocks && has_live_tab;
        let avail_w = ui.available_width();

        if show_blocks_now && avail_w >= 540.0 {
            let drawer_w = (avail_w * 0.38).clamp(240.0, 360.0);
            let drawer = egui::SidePanel::right("terminal-blocks-drawer")
                .exact_width(drawer_w)
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(colors.bg)
                        .inner_margin(egui::Margin::symmetric(10, 8)),
                )
                .show_inside(ui, |ui| {
                    if let Some(tab) = self
                        .projects
                        .get_mut(&root_path)
                        .and_then(Project::active_mut)
                    {
                        let can_rerun = tab.running() || tab.demo.is_some();
                        let (act, close) = blocks::show_blocks_panel(
                            ui,
                            tab,
                            &root_path,
                            can_rerun,
                            false,
                            &mut self.controls,
                        );
                        pending_block_action = act;
                        close_blocks_overlay = close;
                    }
                });
            ui.painter().vline(
                drawer.response.rect.left(),
                drawer.response.rect.y_range(),
                Stroke::new(1.0, colors.border.gamma_multiply(0.65)),
            );
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 6)))
            .show_inside(ui, |ui| {
                if show_blocks_now && avail_w < 540.0 {
                    if let Some(tab) = self
                        .projects
                        .get_mut(&root_path)
                        .and_then(Project::active_mut)
                    {
                        let can_rerun = tab.running() || tab.demo.is_some();
                        let (act, close) = blocks::show_blocks_panel(
                            ui,
                            tab,
                            &root_path,
                            can_rerun,
                            true,
                            &mut self.controls,
                        );
                        pending_block_action = act;
                        close_blocks_overlay = close;
                    }
                } else {
                    self.screen(ui, demo, capture_button.as_ref());
                }
            });

        if close_blocks_overlay {
            self.show_blocks = false;
            self.focus = true;
        }
        if let Some(action) = pending_block_action {
            match action {
                blocks::BlockAction::Copy(text) => ui.ctx().copy_text(text),
                blocks::BlockAction::SendToChat { label, text } => {
                    context_capture::queue(ui.ctx(), &label, &text);
                }
                blocks::BlockAction::Rerun(command) => {
                    self.send_user_command(ui.ctx(), &command);
                }
            }
        }
    }
    fn screen(&mut self, ui: &mut egui::Ui, demo: bool, capture_button: Option<&egui::Response>) {
        if !self.projects.contains_key(&self.root) {
            prompt_ui::heading(
                ui,
                "Terminal · not running",
                "Start a new shell explicitly for this project. Nothing was replayed.",
            );
            ui.add_space(12.0);
            let start = prompt_ui::button(
                ui,
                "Start shell",
                prompt_ui::Button::Primary,
                self.can_start()
                    && prompt_ui::keyboard_available(ui)
                    && !egui::Popup::is_any_open(ui.ctx()),
            );
            self.controls.push(start.id);
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    egui::Id::new("terminal-unknown-start"),
                    (start.id, start.rect, start.enabled()),
                );
            });
            if start.clicked() {
                tabs::consume_activation(ui.ctx());
                self.start(ui.ctx(), demo);
            }
            return;
        }
        let restored = self
            .projects
            .get(&self.root)
            .and_then(Project::active)
            .is_some_and(|tab| tab.restored);
        if restored {
            let tab = self
                .projects
                .get(&self.root)
                .and_then(Project::active)
                .unwrap();
            // Keep an inert, independently owned input surface alive so switching
            // placeholders cannot hand terminal shortcuts to an inline approval.
            let response = ui.interact(
                ui.available_rect_before_wrap(),
                tab.input_id(),
                Sense::click(),
            );
            if self.focus || response.clicked() {
                tab.focus(ui.ctx());
                self.focus = false;
            }
            if response.has_focus() {
                ui.input_mut(|input| {
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                });
            }
            prompt_ui::heading(
                ui,
                "Terminal restored · not running",
                "Output is not saved. No commands or processes were replayed.",
            );
            ui.add_space(12.0);
            let start = prompt_ui::button(
                ui,
                "Start shell",
                prompt_ui::Button::Primary,
                prompt_ui::keyboard_available(ui) && !egui::Popup::is_any_open(ui.ctx()),
            );
            self.controls.push(start.id);
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    egui::Id::new("terminal-restored-start"),
                    (start.id, start.rect),
                );
            });
            if start.clicked() {
                tabs::consume_activation(ui.ctx());
                self.activate_restored(ui.ctx(), demo);
            }
            return;
        }
        let colors = theme::palette(ui.ctx());
        let Some(project) = self
            .projects
            .get_mut(&self.root)
            .and_then(Project::active_mut)
        else {
            return;
        };
        tabs::poll_tab(project);
        if let Some(error) = &project.error {
            ui.label(RichText::new(error).size(11.0).color(colors.muted));
        }
        if project.starting.is_some() {
            ui.label(theme::small(ui, "Starting shell…"));
        }
        if let Some(session) = project.session.as_mut() {
            let (status, error) = {
                let state = session.state.lock().unwrap();
                (state.exited.clone(), state.error.clone())
            };
            if let Some(status) = status.or(error) {
                ui.label(theme::small(ui, &status));
            }
        }
        let font = FontId::monospace(12.0);
        let cell = ui.fonts(|f| Vec2::new(f.glyph_width(&font, 'M'), f.row_height(&font).ceil()));
        let size = ui.available_size().max(Vec2::splat(1.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let input_id = project.input_id();
        let response = ui.interact(rect, input_id, Sense::click_and_drag());
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::new("terminal-output-bounds"), rect));
        if self.focus || response.clicked() || response.drag_started() {
            project.focus(ui.ctx());
            self.focus = false;
        }
        if response.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    input_id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }
        if demo
            && std::mem::take(&mut self.demo_context)
            && let Some(button) = &capture_button
        {
            egui::Popup::open_id(ui.ctx(), button.id.with("terminal-context"));
        }
        let rows = ((rect.height() / cell.y) as u16).clamp(1, 200);
        let cols = ((rect.width() / cell.x) as u16).clamp(1, 400);
        let tab_internal_id = project.id;
        let active_match =
            (self.find.open && !self.find.matches.is_empty()).then_some(self.find.active);

        if let Some(parser) = project.demo.as_mut() {
            parser.set_size(rows.try_into().unwrap(), cols.try_into().unwrap());
            self.find.sync(tab_internal_id, project.demo_seq, parser);
            let input = interact(
                ui,
                &response,
                rect,
                cell,
                parser,
                &mut project.selection,
                &mut project.scroll,
            );
            let submitted = if !input.is_empty() {
                blocks::observe_user_input(&mut project.input_line_buf, parser.screen(), &input)
            } else {
                None
            };
            paint(
                ui,
                rect,
                cell,
                &font,
                parser.screen(),
                project.selection,
                response.has_focus(),
                if self.find.open {
                    &self.find.matches
                } else {
                    &[]
                },
                active_match,
            );
            capture::offer_with_tab(
                &response,
                parser.screen(),
                project.selection,
                &self.root,
                false,
                Some((project.label, project.tab_id.as_str())),
            );
            if let Some(button) = &capture_button {
                capture::offer_with_tab(
                    button,
                    parser.screen(),
                    project.selection,
                    &self.root,
                    true,
                    Some((project.label, project.tab_id.as_str())),
                );
            }
            if let Some(cmd) = submitted {
                blocks::record_block(project, &cmd, blocks::BlockSource::User);
            }
        }
        let mut live_submitted = None;
        if let Some(session) = project.session.as_mut() {
            session.resize(rows, cols);
            let mut state = session.state.lock().unwrap();
            let seq = state.output_seq;
            self.find.sync(tab_internal_id, seq, &mut state.parser);
            let input = interact(
                ui,
                &response,
                rect,
                cell,
                &mut state.parser,
                &mut project.selection,
                &mut project.scroll,
            );
            if !input.is_empty() {
                live_submitted = blocks::observe_user_input(
                    &mut project.input_line_buf,
                    state.parser.screen(),
                    &input,
                );
            }
            paint(
                ui,
                rect,
                cell,
                &font,
                state.parser.screen(),
                project.selection,
                response.has_focus(),
                if self.find.open {
                    &self.find.matches
                } else {
                    &[]
                },
                active_match,
            );
            capture::offer_with_tab(
                &response,
                state.parser.screen(),
                project.selection,
                &self.root,
                false,
                Some((project.label, project.tab_id.as_str())),
            );
            if let Some(button) = &capture_button {
                capture::offer_with_tab(
                    button,
                    state.parser.screen(),
                    project.selection,
                    &self.root,
                    true,
                    Some((project.label, project.tab_id.as_str())),
                );
            }
            drop(state);
            if let Err(error) = session.send(input) {
                project.error = Some(error);
            }
        }
        if let Some(cmd) = live_submitted {
            blocks::record_block(project, &cmd, blocks::BlockSource::User);
        }
    }
}

fn next_tab_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
fn launch(tab: &mut Tab, ctx: &egui::Context, root: &Path, demo: bool) {
    if demo {
        let mut parser = vt100::Parser::new(16.try_into().unwrap(), 90.try_into().unwrap(), 100);
        parser.process(b"\x1b[32mproject\x1b[0m \x1b[36m$\x1b[0m pwd\r\n");
        parser.process(root.to_string_lossy().as_bytes());
        parser.process(b"\r\n\x1b[32mproject\x1b[0m \x1b[36m$\x1b[0m ");
        tab.demo = Some(parser);
        tab.demo_seq = tab.demo_seq.wrapping_add(1);
    } else {
        let (tx, rx) = mpsc::channel();
        tab.starting = Some(rx);
        let root = root.to_path_buf();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = Session::start(&ctx, &root, portable_pty::PtySize::default());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}

fn interact<CB: vt100::Callbacks>(
    ui: &egui::Ui,
    response: &egui::Response,
    rect: egui::Rect,
    cell: Vec2,
    parser: &mut vt100::Parser<CB>,
    selection: &mut Selection,
    scroll: &mut f32,
) -> Vec<u8> {
    if egui::Popup::is_any_open(ui.ctx()) || !prompt_ui::keyboard_available(ui) {
        return Vec::new();
    }
    let screen = parser.screen_mut();
    let (rows, cols) = screen.size();
    if response.hovered() {
        *scroll += ui.input(|i| i.smooth_scroll_delta.y) / cell.y;
        let lines = scroll.trunc() as isize;
        if lines != 0 {
            screen.set_scrollback(screen.scrollback().saturating_add_signed(lines));
            *scroll -= lines as f32;
            *selection = None;
        }
    }
    if let Some(pos) = response.interact_pointer_pos() {
        let point_at = |pos: egui::Pos2| {
            (
                (((pos.y - rect.top()) / cell.y) as u16).min(rows.get() - 1),
                (((pos.x - rect.left()) / cell.x) as u16).min(cols.get() - 1),
            )
        };
        let point = point_at(pos);
        if response.drag_started_by(egui::PointerButton::Primary) {
            let origin = ui
                .input(|input| input.pointer.press_origin())
                .unwrap_or(pos);
            *selection = Some((point_at(origin), point));
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            if let Some((_, end)) = selection {
                *end = (point.0, (point.1 + 1).min(cols.get()));
            }
        } else if response.clicked() {
            *selection = None;
        }
    }
    let mut input = Vec::new();
    if response.has_focus() {
        let mut copied = None;
        ui.input_mut(|i| {
            let interrupt = !cfg!(target_os = "macos") && i.modifiers.ctrl && !i.modifiers.shift;
            i.events.retain(|event| {
                if matches!(event, egui::Event::Copy) {
                    if interrupt {
                        input.push(3);
                        return false;
                    }
                    let text = if let Some((a, b)) = *selection {
                        let (a, b) = if a <= b { (a, b) } else { (b, a) };
                        screen.contents_between(a.0, a.1, b.0, b.1)
                    } else {
                        String::new()
                    };
                    if !text.is_empty() {
                        copied = Some(text);
                    }
                    return false;
                }
                if let Some(bytes) =
                    encode(event, screen.application_cursor(), screen.bracketed_paste())
                {
                    input.extend(bytes);
                    return false;
                }
                true
            });
        });
        if let Some(text) = copied {
            ui.ctx().copy_text(text);
        }
        if !input.is_empty() {
            screen.set_scrollback(0);
            *selection = None;
        }
    }
    input
}

fn encode(event: &egui::Event, application_cursor: bool, bracketed: bool) -> Option<Vec<u8>> {
    use egui::{Event, Key};
    match event {
        Event::Text(text) => Some(text.as_bytes().to_vec()),
        Event::Paste(text) => {
            // Strip terminal controls so a paste cannot terminate its own bracket.
            let text: String = text
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
                .collect();
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            Some(if bracketed {
                format!("\x1b[200~{text}\x1b[201~").into_bytes()
            } else {
                text.replace('\n', "\r").into_bytes()
            })
        }
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            if modifiers.mac_cmd {
                return None;
            }
            if modifiers.ctrl
                && !modifiers.alt
                && matches!(
                    key,
                    Key::A
                        | Key::B
                        | Key::C
                        | Key::D
                        | Key::E
                        | Key::F
                        | Key::G
                        | Key::H
                        | Key::I
                        | Key::J
                        | Key::K
                        | Key::L
                        | Key::M
                        | Key::N
                        | Key::O
                        | Key::P
                        | Key::Q
                        | Key::R
                        | Key::S
                        | Key::T
                        | Key::U
                        | Key::V
                        | Key::W
                        | Key::X
                        | Key::Y
                        | Key::Z
                        | Key::OpenBracket
                        | Key::Backslash
                        | Key::CloseBracket
                        | Key::Space
                )
            {
                let control = match key {
                    Key::A => 1,
                    Key::B => 2,
                    Key::C => 3,
                    Key::D => 4,
                    Key::E => 5,
                    Key::F => 6,
                    Key::G => 7,
                    Key::H => 8,
                    Key::I => 9,
                    Key::J => 10,
                    Key::K => 11,
                    Key::L => 12,
                    Key::M => 13,
                    Key::N => 14,
                    Key::O => 15,
                    Key::P => 16,
                    Key::Q => 17,
                    Key::R => 18,
                    Key::S => 19,
                    Key::T => 20,
                    Key::U => 21,
                    Key::V => 22,
                    Key::W => 23,
                    Key::X => 24,
                    Key::Y => 25,
                    Key::Z => 26,
                    Key::OpenBracket => 27,
                    Key::Backslash => 28,
                    Key::CloseBracket => 29,
                    Key::Space => 0,
                    _ => return None,
                };
                return Some(vec![control]);
            }
            let arrow = match key {
                Key::ArrowUp => Some('A'),
                Key::ArrowDown => Some('B'),
                Key::ArrowRight => Some('C'),
                Key::ArrowLeft => Some('D'),
                Key::Home => Some('H'),
                Key::End => Some('F'),
                _ => None,
            };
            if let Some(arrow) = arrow {
                let modifier = 1
                    + usize::from(modifiers.shift)
                    + 2 * usize::from(modifiers.alt)
                    + 4 * usize::from(modifiers.ctrl);
                return Some(if modifier > 1 {
                    format!("\x1b[1;{modifier}{arrow}").into_bytes()
                } else {
                    format!("\x1b{}{arrow}", if application_cursor { 'O' } else { '[' })
                        .into_bytes()
                });
            }
            let text = match key {
                Key::Enter => "\r",
                Key::Backspace => "\x7f",
                Key::Escape => "\x1b",
                Key::Tab if modifiers.shift => "\x1b[Z",
                Key::Tab => "\t",
                Key::Insert => "\x1b[2~",
                Key::Delete => "\x1b[3~",
                Key::PageUp => "\x1b[5~",
                Key::PageDown => "\x1b[6~",
                Key::F1 => "\x1bOP",
                Key::F2 => "\x1bOQ",
                Key::F3 => "\x1bOR",
                Key::F4 => "\x1bOS",
                Key::F5 => "\x1b[15~",
                Key::F6 => "\x1b[17~",
                Key::F7 => "\x1b[18~",
                Key::F8 => "\x1b[19~",
                Key::F9 => "\x1b[20~",
                Key::F10 => "\x1b[21~",
                Key::F11 => "\x1b[23~",
                Key::F12 => "\x1b[24~",
                _ => return None,
            };
            let mut bytes = Vec::new();
            if modifiers.alt {
                bytes.push(27);
            }
            bytes.extend_from_slice(text.as_bytes());
            Some(bytes)
        }
        _ => None,
    }
}

fn color(color: vt100::Color, default: Color32, bright: bool) -> Color32 {
    match color {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(mut n) => {
            if bright && n < 8 {
                n += 8;
            }
            let rgb = match n {
                0..=15 => [
                    [30, 30, 30],
                    [205, 70, 70],
                    [80, 175, 100],
                    [200, 165, 65],
                    [85, 135, 215],
                    [175, 100, 200],
                    [65, 165, 175],
                    [195, 195, 195],
                    [105, 105, 105],
                    [245, 105, 105],
                    [115, 215, 135],
                    [235, 205, 110],
                    [130, 175, 245],
                    [215, 145, 235],
                    [110, 215, 225],
                    [245, 245, 245],
                ][n as usize],
                16..=231 => {
                    let n = n - 16;
                    let channel = |n| if n == 0 { 0 } else { 55 + n * 40 };
                    [channel(n / 36), channel(n / 6 % 6), channel(n % 6)]
                }
                _ => [8 + (n - 232) * 10; 3],
            };
            Color32::from_rgb(rgb[0], rgb[1], rgb[2])
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(
    ui: &egui::Ui,
    rect: egui::Rect,
    cell_size: Vec2,
    font: &FontId,
    screen: &vt100::Screen,
    selection: Selection,
    focused: bool,
    find_matches: &[crate::terminal::SearchMatch],
    active_match: Option<usize>,
) {
    let colors = theme::palette(ui.ctx());
    let painter = ui.painter().with_clip_rect(rect);
    let (rows, cols) = screen.size();
    let selection = selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
    let visible_top = screen.scrollback_len().saturating_sub(screen.scrollback());
    let visible_end = visible_top + usize::from(rows.get());
    let vis_start_idx = find_matches.partition_point(|m| m.line_from_top < visible_top);
    let vis_end_idx = find_matches.partition_point(|m| m.line_from_top < visible_end);

    for row in 0..rows.get() {
        let line_from_top = visible_top + usize::from(row);
        let row_matches_start = vis_start_idx
            + find_matches[vis_start_idx..vis_end_idx]
                .partition_point(|m| m.line_from_top < line_from_top);
        let row_matches_end = row_matches_start
            + find_matches[row_matches_start..vis_end_idx]
                .partition_point(|m| m.line_from_top == line_from_top);
        let has_row_matches = row_matches_start < row_matches_end;

        for col in 0..cols.get() {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let pos = rect.min + Vec2::new(col as f32 * cell_size.x, row as f32 * cell_size.y);
            let size = Vec2::new(
                cell_size.x * if cell.is_wide() { 2.0 } else { 1.0 },
                cell_size.y,
            );
            let cell_rect = egui::Rect::from_min_size(pos, size);
            let mut fg = color(cell.fgcolor(), colors.text, cell.bold());
            let mut bg = color(cell.bgcolor(), colors.bg, false);
            if cell.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.dim() {
                fg = fg.gamma_multiply(0.6);
            }
            if has_row_matches {
                let col_idx = usize::from(col);
                for (offset, matched) in find_matches[row_matches_start..row_matches_end]
                    .iter()
                    .enumerate()
                {
                    if col_idx >= matched.col_start && col_idx < matched.col_end {
                        let global_idx = row_matches_start + offset;
                        bg = if active_match == Some(global_idx) {
                            colors.amber.gamma_multiply(0.55)
                        } else {
                            colors.amber.gamma_multiply(0.26)
                        };
                        break;
                    }
                }
            }
            if selection.is_some_and(|(a, b)| a <= (row, col) && (row, col) < b) {
                bg = colors.accent_bg;
            }
            if bg != colors.bg {
                painter.rect_filled(cell_rect, 0, bg);
            }
            if cell.has_contents() {
                painter.text(
                    pos,
                    egui::Align2::LEFT_TOP,
                    cell.contents(),
                    font.clone(),
                    fg,
                );
                if cell.underline() {
                    painter.line_segment(
                        [cell_rect.left_bottom(), cell_rect.right_bottom()],
                        Stroke::new(1.0, fg),
                    );
                }
            }
        }
    }
    if !screen.hide_cursor() && screen.scrollback() == 0 {
        let (row, col) = screen.cursor_position();
        let cursor = egui::Rect::from_min_size(
            rect.min + Vec2::new(col as f32 * cell_size.x, row as f32 * cell_size.y),
            cell_size,
        );
        if focused {
            painter.rect_filled(cursor, 0, colors.accent.gamma_multiply(0.5));
        } else {
            painter.rect_stroke(
                cursor,
                0,
                Stroke::new(1.0, colors.muted),
                egui::StrokeKind::Inside,
            );
        }
    }
}

impl Pui {
    pub(super) fn run_in_terminal(&mut self, ctx: &egui::Context, command: &str) {
        self.terminals
            .run_command(ctx, &self.prefs.cwd, self.demo, command);
        if self.demo {
            self.state.notice = Some(format!(
                "Demo mode: command not executed in Terminal ({command})."
            ));
        }
    }
}

#[cfg(test)]
mod auto_open_tests;
#[cfg(test)]
mod restore_tests;
#[cfg(test)]
mod tests;
