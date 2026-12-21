//! Multi-folder Environments with pinned Git Account isolation across Git, SSH, `gh`/`glab`,
//! built-in Changes/PR panes, Terminal tabs, agent `bash`, and subagents.
use super::*;
use crate::git_env::{
    DiscoveredCliAccount, DiscoverySnapshot, GitAccount, GitProvider, verify_git_account,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Environment {
    pub id: String,
    pub name: String,
    pub folders: Vec<PathBuf>,
    pub active_folder: Option<PathBuf>,
    pub git_account_id: Option<String>,
}

impl Environment {
    pub fn primary_folder(&self) -> Option<&PathBuf> {
        self.active_folder
            .as_ref()
            .filter(|f| self.folders.contains(f))
            .or_else(|| self.folders.first())
    }

    pub fn add_folder(&mut self, folder: PathBuf) {
        if !folder.as_os_str().is_empty() && !self.folders.contains(&folder) {
            self.folders.push(folder.clone());
        }
        if !folder.as_os_str().is_empty() {
            self.active_folder = Some(folder);
        }
    }
}

fn env_text_input(
    ui: &mut egui::Ui,
    value: &mut String,
    salt: &str,
    hint: &str,
    char_limit: usize,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let focus_id = ui.make_persistent_id((salt, "focused"));
    let was_focused = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(focus_id))
        .unwrap_or(false);
    let inner = egui::Frame::new()
        .fill(prompt_ui::background(ui.ctx()))
        .stroke(Stroke::new(
            1.0,
            if was_focused {
                colors.accent.gamma_multiply(0.65)
            } else {
                prompt_ui::border(ui.ctx())
            },
        ))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            let width = ui.available_width().max(40.0);
            ui.add(
                egui::TextEdit::singleline(value)
                    .id_salt(salt)
                    .font(FontId::proportional(13.0))
                    .frame(false)
                    .margin(egui::Margin::ZERO)
                    .vertical_align(Align::Center)
                    .min_size(egui::vec2(width, 20.0))
                    .desired_width(width)
                    .char_limit(char_limit)
                    .hint_text(RichText::new(hint).size(12.5).color(colors.dim)),
            )
        })
        .inner;
    let focused = inner.has_focus();
    ui.ctx().data_mut(|d| d.insert_temp(focus_id, focused));
    inner
}

#[derive(Clone, Default)]
struct EnvDraft {
    editing_id: Option<String>,
    name: String,
    folders: Vec<PathBuf>,
    git_account_id: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Default)]
struct AccountDraft {
    editing_id: Option<String>,
    label: String,
    provider: GitProvider,
    host: String,
    username: String,
    author_name: String,
    author_email: String,
    ssh_key_path: String,
    use_cli_auth: bool,
    status: Option<Result<String, String>>,
}

#[derive(Default)]
pub(in crate::app) struct EnvironmentView {
    env_query: String,
    folder_query: String,
    env_focus: bool,
    folder_focus: bool,
    env_dialog: Option<EnvDraft>,
    confirm_delete_env: Option<(String, String)>,
    accounts_dialog_open: bool,
    account_draft: Option<AccountDraft>,
    discovery: Option<DiscoverySnapshot>,
    discovery_rx: Option<Receiver<DiscoverySnapshot>>,
    verify_rx: Option<Receiver<Result<String, String>>>,
    env_folder_picker_rx: Option<Receiver<Option<PathBuf>>>,
    add_to_active_env_rx: Option<Receiver<Option<PathBuf>>>,
    ssh_key_picker_rx: Option<Receiver<Option<PathBuf>>>,
}

fn env_popup_id() -> egui::Id {
    egui::Id::new("new-chat-environment-popup")
}

fn env_folder_popup_id() -> egui::Id {
    egui::Id::new("new-chat-environment-folder-popup")
}

fn display_path(path: &std::path::Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rel) = path.strip_prefix(home)
    {
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

fn new_slug_id(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4().simple())
}

impl EnvironmentView {
    pub(in crate::app) fn dialog_open(&self) -> bool {
        self.env_dialog.is_some() || self.accounts_dialog_open || self.confirm_delete_env.is_some()
    }

    fn trigger_discovery(&mut self, ctx: &egui::Context) {
        if self.discovery_rx.is_some() {
            return;
        }
        #[cfg(not(test))]
        {
            let (tx, rx) = mpsc::channel();
            self.discovery_rx = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let snap = crate::git_env::discover_system_git_accounts();
                let _ = tx.send(snap);
                ctx.request_repaint();
            });
        }
        #[cfg(test)]
        let _ = ctx;
    }
}

impl Pui {
    /// Ensure at least one Environment exists, migrating existing `cwd` and recent `projects`
    /// seamlessly on first run, and publish `(folder, GitAccount)` bindings to `crate::git_env`.
    pub(super) fn ensure_environments(&mut self) {
        let known_projects = self.chat_projects();
        if self.prefs.environments.is_empty() {
            let mut folders = Vec::new();
            for candidate in std::iter::once(&self.prefs.cwd)
                .chain(self.prefs.projects.iter())
                .chain(known_projects.iter())
            {
                if !candidate.as_os_str().is_empty() && !folders.contains(candidate) {
                    folders.push(candidate.clone());
                }
            }
            let active_folder = (!self.prefs.cwd.as_os_str().is_empty())
                .then(|| self.prefs.cwd.clone())
                .or_else(|| folders.first().cloned());
            let default_id = "env-default".to_owned();
            self.prefs.environments.push(Environment {
                id: default_id.clone(),
                name: "Default".into(),
                folders,
                active_folder,
                git_account_id: None,
            });
            self.prefs.active_environment_id = Some(default_id);
        } else {
            if let Some(def) = self
                .prefs
                .environments
                .iter_mut()
                .find(|e| e.id == "env-default")
            {
                for p in &known_projects {
                    if !p.as_os_str().is_empty() && !def.folders.contains(p) {
                        def.folders.push(p.clone());
                    }
                }
            }
            if self
                .prefs
                .active_environment_id
                .as_ref()
                .is_none_or(|id| !self.prefs.environments.iter().any(|e| &e.id == id))
            {
                let matched = self
                    .prefs
                    .environments
                    .iter()
                    .find(|e| e.folders.iter().any(|f| self.prefs.cwd.starts_with(f)))
                    .or_else(|| self.prefs.environments.first())
                    .map(|e| e.id.clone());
                self.prefs.active_environment_id = matched;
            }
        }
        self.sync_git_env_bindings();
    }

    pub(super) fn sync_git_env_bindings(&self) {
        if self.demo {
            return;
        }
        let mut bindings: Vec<(PathBuf, GitAccount)> = Vec::new();
        for env in &self.prefs.environments {
            let Some(acct_id) = env.git_account_id.as_deref() else {
                continue;
            };
            let Some(acct) = self
                .prefs
                .git_accounts
                .iter()
                .find(|a| a.id == acct_id)
                .cloned()
            else {
                continue;
            };
            for folder in &env.folders {
                if !folder.as_os_str().is_empty() {
                    bindings.push((folder.clone(), acct.clone()));
                }
            }
        }
        // Also map active/parked managed worktrees back to their parent session's folder binding
        // so worktree subagents created under `~/Library/Application Support/pui/worktrees/*`
        // inherit the exact same Environment Git Account!
        for node in self.agents.nodes.values() {
            if let Some(wt) = &node.worktree {
                let root_id = self.family_root_id(&node.id);
                let origin_cwd = self
                    .agents
                    .nodes
                    .get(&root_id)
                    .map(|r| &r.cwd)
                    .unwrap_or(&node.cwd);
                if let Some(acct) = crate::git_env::account_for_path_in(&bindings, origin_cwd) {
                    bindings.push((wt.clone(), acct.clone()));
                }
            }
        }
        crate::git_env::sync_bindings(bindings);
    }

    pub(super) fn active_environment(&self) -> Option<&Environment> {
        let id = self.prefs.active_environment_id.as_deref()?;
        self.prefs.environments.iter().find(|e| e.id == id)
    }

    pub(super) fn active_git_account(&self) -> Option<&GitAccount> {
        let acct_id = self.active_environment()?.git_account_id.as_deref()?;
        self.prefs.git_accounts.iter().find(|a| a.id == acct_id)
    }

    pub(super) fn select_environment(&mut self, env_id: &str) {
        let Some(idx) = self.prefs.environments.iter().position(|e| e.id == env_id) else {
            return;
        };
        self.prefs.active_environment_id = Some(env_id.to_owned());
        let folder = self.prefs.environments[idx].primary_folder().cloned();
        self.sync_git_env_bindings();
        if let Some(folder) = folder {
            self.select_chat_project(folder);
        }
    }

    pub(super) fn select_environment_folder(&mut self, env_id: &str, folder: PathBuf) {
        if let Some(env) = self.prefs.environments.iter_mut().find(|e| e.id == env_id) {
            env.add_folder(folder.clone());
        }
        self.prefs.active_environment_id = Some(env_id.to_owned());
        self.sync_git_env_bindings();
        self.select_chat_project(folder);
    }

    pub(super) fn open_new_environment_dialog(&mut self, ctx: &egui::Context) {
        self.env_view.trigger_discovery(ctx);
        let initial_folders = if self.prefs.cwd.as_os_str().is_empty() {
            Vec::new()
        } else {
            vec![self.prefs.cwd.clone()]
        };
        self.env_view.env_dialog = Some(EnvDraft {
            editing_id: None,
            name: String::new(),
            folders: initial_folders,
            git_account_id: self.prefs.git_accounts.first().map(|a| a.id.clone()),
            error: None,
        });
    }

    pub(super) fn open_edit_environment_dialog(&mut self, ctx: &egui::Context, env_id: &str) {
        let Some(env) = self
            .prefs
            .environments
            .iter()
            .find(|e| e.id == env_id)
            .cloned()
        else {
            return;
        };
        self.env_view.trigger_discovery(ctx);
        self.env_view.env_dialog = Some(EnvDraft {
            editing_id: Some(env.id),
            name: env.name,
            folders: env.folders,
            git_account_id: env.git_account_id,
            error: None,
        });
    }

    pub(super) fn open_git_accounts_dialog(&mut self, ctx: &egui::Context) {
        self.env_view.trigger_discovery(ctx);
        self.env_view.accounts_dialog_open = true;
        if self.env_view.account_draft.is_none() && self.prefs.git_accounts.is_empty() {
            self.env_view.account_draft = Some(AccountDraft {
                host: "github.com".into(),
                use_cli_auth: true,
                ..Default::default()
            });
        }
    }

    pub(super) fn poll_environments(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.env_view.discovery_rx {
            match rx.try_recv() {
                Ok(snap) => {
                    if let Some(draft) = &mut self.env_view.account_draft {
                        if draft.author_name.is_empty() && !snap.global_user_name.is_empty() {
                            draft.author_name = snap.global_user_name.clone();
                        }
                        if draft.author_email.is_empty() && !snap.global_user_email.is_empty() {
                            draft.author_email = snap.global_user_email.clone();
                        }
                    }
                    self.env_view.discovery = Some(snap);
                    self.env_view.discovery_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.env_view.discovery_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.env_view.verify_rx {
            match rx.try_recv() {
                Ok(result) => {
                    if let Some(draft) = &mut self.env_view.account_draft {
                        draft.status = Some(result);
                    }
                    self.env_view.verify_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.env_view.verify_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.env_view.env_folder_picker_rx {
            match rx.try_recv() {
                Ok(Some(folder)) => {
                    if let Some(draft) = &mut self.env_view.env_dialog
                        && !draft.folders.contains(&folder)
                    {
                        draft.folders.push(folder.clone());
                        if draft.name.trim().is_empty() {
                            draft.name = sessions::project_name(&folder);
                        }
                    }
                    self.env_view.env_folder_picker_rx = None;
                    ctx.request_repaint();
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.env_view.env_folder_picker_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.env_view.add_to_active_env_rx {
            match rx.try_recv() {
                Ok(Some(folder)) => {
                    self.env_view.add_to_active_env_rx = None;
                    if let Some(env_id) = self.prefs.active_environment_id.clone() {
                        self.select_environment_folder(&env_id, folder);
                    } else {
                        self.select_chat_project(folder);
                    }
                    ctx.request_repaint();
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.env_view.add_to_active_env_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.env_view.ssh_key_picker_rx {
            match rx.try_recv() {
                Ok(Some(key_path)) => {
                    if let Some(draft) = &mut self.env_view.account_draft {
                        draft.ssh_key_path = key_path.display().to_string();
                    }
                    self.env_view.ssh_key_picker_rx = None;
                    ctx.request_repaint();
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.env_view.ssh_key_picker_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    /// Renders the Environment + Multi-Folder selector on the New Chat screen.
    pub(super) fn show_new_chat_environment_selector(&mut self, ui: &mut egui::Ui, width: f32) {
        self.ensure_environments();
        let colors = theme::palette(ui.ctx());
        let active_env = self.active_environment().cloned();
        let active_acct = self.active_git_account().cloned();

        let env_title = match (&active_env, &active_acct) {
            (Some(env), Some(acct)) => format!("{} · {}", env.name, acct.badge()),
            (Some(env), None) => env.name.clone(),
            (None, _) => "Select environment".into(),
        };

        ui.label(theme::small(ui, "Environment"));
        let mut picked_env_id: Option<String> = None;
        let mut action_new_env = false;
        let mut action_edit_env: Option<String> = None;
        let mut action_manage_accounts = false;

        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
            ui.painter().rect(
                rect,
                7,
                if response.hovered() || response.has_focus() {
                    colors.hover
                } else {
                    colors.surface
                },
                Stroke::new(1.0, colors.border),
                egui::StrokeKind::Inside,
            );
            icons::draw(
                ui,
                egui::Rect::from_center_size(
                    rect.left_center() + egui::vec2(17.0, 0.0),
                    Vec2::splat(14.0),
                ),
                Icon::Branch,
                if active_acct.is_some() {
                    colors.accent
                } else {
                    colors.muted
                },
            );
            new_chat::project_picker::paint_text(
                ui,
                &env_title,
                egui::Rect::from_min_max(
                    rect.min + egui::vec2(32.0, 0.0),
                    rect.max - egui::vec2(25.0, 0.0),
                ),
                12.0,
                colors.text,
            );
            icons::chevron(
                ui,
                egui::Rect::from_center_size(
                    rect.right_center() - egui::vec2(13.0, 0.0),
                    Vec2::splat(12.0),
                ),
                true,
                colors.dim,
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::ComboBox,
                    ui.is_enabled(),
                    format!("Environment: {env_title}"),
                )
            });

            let was_open = egui::Popup::is_id_open(ui.ctx(), env_popup_id());
            if response.clicked() && !was_open {
                self.env_view.env_query.clear();
                self.env_view.env_focus = true;
            }
            let popup_width = 396.0_f32.min((ui.ctx().screen_rect().width() - 24.0).max(160.0));
            let popup = egui::Popup::from_toggle_button_response(&response)
                .id(env_popup_id())
                .width(popup_width)
                .gap(6.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .frame(prompt_ui::popup(ui.ctx()).inner_margin(10));
            popup.show(|ui| {
                theme::menu_controls(ui);
                ui.set_width((popup_width - 20.0).max(0.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Switch environment")
                            .size(12.0)
                            .color(colors.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(theme::small(
                            ui,
                            format!("{} environments", self.prefs.environments.len()),
                        ));
                    });
                });
                let search = egui::Frame::new()
                    .fill(colors.bg)
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            icons::inline(ui, Icon::Search, colors.dim);
                            ui.add(
                                egui::TextEdit::singleline(&mut self.env_view.env_query)
                                    .id_salt("environment-search")
                                    .font(FontId::proportional(11.5))
                                    .frame(false)
                                    .hint_text("Find an environment…")
                                    .char_limit(128)
                                    .desired_width(ui.available_width()),
                            )
                        })
                        .inner
                    })
                    .inner;
                if self.env_view.env_focus && !ui.is_sizing_pass() {
                    search.request_focus();
                    self.env_view.env_focus = false;
                }
                let q = self.env_view.env_query.to_lowercase();
                let max_h = (ui.ctx().screen_rect().height() - 240.0).clamp(64.0, 240.0);
                egui::ScrollArea::vertical()
                    .id_salt("environment-list-scroll")
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for env in &self.prefs.environments {
                            let acct = env
                                .git_account_id
                                .as_deref()
                                .and_then(|id| self.prefs.git_accounts.iter().find(|a| a.id == id));
                            let hay = format!(
                                "{} {} {}",
                                env.name,
                                acct.map(|a| a.summary()).unwrap_or_default(),
                                env.folders
                                    .iter()
                                    .map(|f| display_path(f))
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            )
                            .to_lowercase();
                            if !q.is_empty() && !q.split_whitespace().all(|w| hay.contains(w)) {
                                continue;
                            }
                            let selected =
                                self.prefs.active_environment_id.as_deref() == Some(&env.id);
                            ui.push_id(&env.id, |ui| {
                                let (r, row) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 48.0),
                                    Sense::click(),
                                );
                                if selected || row.hovered() {
                                    ui.painter().rect_filled(
                                        r,
                                        6,
                                        if selected {
                                            colors.accent_bg
                                        } else {
                                            colors.hover
                                        },
                                    );
                                }
                                let title_line = match acct {
                                    Some(a) => format!("{} · {}", env.name, a.badge()),
                                    None => env.name.clone(),
                                };
                                let subtitle_line = format!(
                                    "{} folder{} · {}",
                                    env.folders.len(),
                                    if env.folders.len() == 1 { "" } else { "s" },
                                    acct.map(|a| a.summary())
                                        .unwrap_or_else(|| "System default Git".into())
                                );
                                new_chat::project_picker::paint_text(
                                    ui,
                                    &title_line,
                                    egui::Rect::from_min_max(
                                        egui::pos2(r.left() + 12.0, r.top() + 5.0),
                                        egui::pos2(r.right() - 26.0, r.top() + 24.0),
                                    ),
                                    12.5,
                                    colors.text,
                                );
                                new_chat::project_picker::paint_text(
                                    ui,
                                    &subtitle_line,
                                    egui::Rect::from_min_max(
                                        egui::pos2(r.left() + 12.0, r.top() + 25.0),
                                        egui::pos2(r.right() - 26.0, r.bottom() - 4.0),
                                    ),
                                    10.8,
                                    colors.muted,
                                );
                                if selected {
                                    icons::draw(
                                        ui,
                                        egui::Rect::from_center_size(
                                            r.right_center() - egui::vec2(14.0, 0.0),
                                            Vec2::splat(13.0),
                                        ),
                                        Icon::Check,
                                        colors.accent,
                                    );
                                }
                                if row
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    picked_env_id = Some(env.id.clone());
                                    ui.close();
                                }
                            });
                        }
                    });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if prompt_ui::text_link(ui, "New environment…", Icon::Plus, true).clicked() {
                        action_new_env = true;
                        ui.close();
                    }
                    if let Some(env) = &active_env
                        && prompt_ui::text_link(ui, "Edit environment…", Icon::Sliders, true)
                            .clicked()
                    {
                        action_edit_env = Some(env.id.clone());
                        ui.close();
                    }
                    if prompt_ui::text_link(ui, "Git accounts…", Icon::Branch, true).clicked() {
                        action_manage_accounts = true;
                        ui.close();
                    }
                });
            });
        });

        // Secondary selector: pick among folders inside the active Environment (or add a folder to it).
        ui.add_space(8.0);
        let folder_heading = match &active_env {
            Some(env) if env.folders.len() > 1 => {
                format!("Workspace folder ({} in {})", env.folders.len(), env.name)
            }
            Some(env) => format!("Workspace folder in {}", env.name),
            None => "Workspace folder".into(),
        };
        ui.label(theme::small(ui, folder_heading));

        let current_cwd = self.prefs.cwd.clone();
        let env_folders = active_env
            .as_ref()
            .map(|e| e.folders.clone())
            .unwrap_or_default();
        let mut picked_folder: Option<PathBuf> = None;
        let mut browse_add_folder = false;

        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
            ui.painter().rect(
                rect,
                7,
                if response.hovered() || response.has_focus() {
                    colors.hover
                } else {
                    colors.surface
                },
                Stroke::new(1.0, colors.border),
                egui::StrokeKind::Inside,
            );
            icons::draw(
                ui,
                egui::Rect::from_center_size(
                    rect.left_center() + egui::vec2(17.0, 0.0),
                    Vec2::splat(14.0),
                ),
                Icon::Folder,
                colors.muted,
            );
            let folder_label = if current_cwd.as_os_str().is_empty() {
                "Choose a folder…".into()
            } else {
                sessions::project_name(&current_cwd)
            };
            new_chat::project_picker::paint_text(
                ui,
                &folder_label,
                egui::Rect::from_min_max(
                    rect.min + egui::vec2(32.0, 0.0),
                    rect.max - egui::vec2(25.0, 0.0),
                ),
                12.0,
                colors.text,
            );
            icons::chevron(
                ui,
                egui::Rect::from_center_size(
                    rect.right_center() - egui::vec2(13.0, 0.0),
                    Vec2::splat(12.0),
                ),
                true,
                colors.dim,
            );

            let was_open = egui::Popup::is_id_open(ui.ctx(), env_folder_popup_id());
            if response.clicked() && !was_open {
                self.env_view.folder_query.clear();
                self.env_view.folder_focus = true;
            }
            let popup_width = 396.0_f32.min((ui.ctx().screen_rect().width() - 24.0).max(160.0));
            let popup = egui::Popup::from_toggle_button_response(&response)
                .id(env_folder_popup_id())
                .width(popup_width)
                .gap(6.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .frame(prompt_ui::popup(ui.ctx()).inner_margin(10));
            popup.show(|ui| {
                theme::menu_controls(ui);
                ui.set_width((popup_width - 20.0).max(0.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Folders in environment")
                            .size(12.0)
                            .color(colors.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(theme::small(ui, format!("{} folders", env_folders.len())));
                    });
                });
                let search = egui::Frame::new()
                    .fill(colors.bg)
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            icons::inline(ui, Icon::Search, colors.dim);
                            ui.add(
                                egui::TextEdit::singleline(&mut self.env_view.folder_query)
                                    .id_salt("env-folder-search")
                                    .font(FontId::proportional(11.5))
                                    .frame(false)
                                    .hint_text("Find a folder in this environment…")
                                    .char_limit(128)
                                    .desired_width(ui.available_width()),
                            )
                        })
                        .inner
                    })
                    .inner;
                if self.env_view.folder_focus && !ui.is_sizing_pass() {
                    search.request_focus();
                    self.env_view.folder_focus = false;
                }
                let fq = self.env_view.folder_query.to_lowercase();
                let max_h = (ui.ctx().screen_rect().height() - 240.0).clamp(64.0, 220.0);
                egui::ScrollArea::vertical()
                    .id_salt("env-folders-scroll")
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if env_folders.is_empty() {
                            ui.label(theme::small(
                                ui,
                                "No folders in this environment yet. Add one below.",
                            ));
                        }
                        for path in &env_folders {
                            let hay = path.to_string_lossy().to_lowercase();
                            if !fq.is_empty() && !fq.split_whitespace().all(|w| hay.contains(w)) {
                                continue;
                            }
                            let selected = path == &current_cwd;
                            ui.push_id(path, |ui| {
                                let (r, row) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 44.0),
                                    Sense::click(),
                                );
                                if selected || row.hovered() {
                                    ui.painter().rect_filled(
                                        r,
                                        6,
                                        if selected {
                                            colors.accent_bg
                                        } else {
                                            colors.hover
                                        },
                                    );
                                }
                                new_chat::project_picker::paint_text(
                                    ui,
                                    &sessions::project_name(path),
                                    egui::Rect::from_min_max(
                                        egui::pos2(r.left() + 12.0, r.top() + 4.0),
                                        egui::pos2(r.right() - 26.0, r.top() + 22.0),
                                    ),
                                    12.2,
                                    colors.text,
                                );
                                new_chat::project_picker::paint_text(
                                    ui,
                                    &display_path(path),
                                    egui::Rect::from_min_max(
                                        egui::pos2(r.left() + 12.0, r.top() + 23.0),
                                        egui::pos2(r.right() - 26.0, r.bottom() - 4.0),
                                    ),
                                    10.5,
                                    colors.muted,
                                );
                                if selected {
                                    icons::draw(
                                        ui,
                                        egui::Rect::from_center_size(
                                            r.right_center() - egui::vec2(14.0, 0.0),
                                            Vec2::splat(13.0),
                                        ),
                                        Icon::Check,
                                        colors.accent,
                                    );
                                }
                                if row
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    picked_folder = Some(path.clone());
                                    ui.close();
                                }
                            });
                        }
                    });
                ui.separator();
                if prompt_ui::text_link(
                    ui,
                    "Add folder to environment…",
                    Icon::Folder,
                    self.env_view.add_to_active_env_rx.is_none(),
                )
                .clicked()
                {
                    browse_add_folder = true;
                    ui.close();
                }
            });
        });

        let summary_line = match &active_acct {
            Some(acct) => format!("{} · Git: {}", display_path(&current_cwd), acct.summary()),
            None => display_path(&current_cwd),
        };
        ui.add(
            egui::Label::new(theme::small(ui, summary_line))
                .wrap()
                .selectable(true),
        );
        ui.add_space(4.0);
        if prompt_ui::text_link(
            ui,
            "Open folder…",
            Icon::Folder,
            self.chat_folder_rx.is_none(),
        )
        .clicked()
        {
            browse_add_folder = true;
        }
        if self.chat_folder_rx.is_some() {
            ui.label(theme::small(
                ui,
                "Choose a folder in the file picker, or cancel to keep this environment folder.",
            ));
        }

        let ctx = ui.ctx().clone();
        if let Some(env_id) = picked_env_id {
            self.select_environment(&env_id);
        }
        if let Some(folder) = picked_folder {
            if let Some(env_id) = self.prefs.active_environment_id.clone() {
                self.select_environment_folder(&env_id, folder);
            } else {
                self.select_chat_project(folder);
            }
        }
        if browse_add_folder {
            self.choose_chat_folder(self.prefs.cwd.clone());
        }
        if action_new_env {
            self.open_new_environment_dialog(&ctx);
        }
        if let Some(env_id) = action_edit_env {
            self.open_edit_environment_dialog(&ctx, &env_id);
        }
        if action_manage_accounts {
            self.open_git_accounts_dialog(&ctx);
        }
    }

    /// Quiet Mac dialogs for Environment & Git Account management.
    pub(super) fn show_environment_dialogs(&mut self, ctx: &egui::Context) {
        self.poll_environments(ctx);

        if let Some((del_id, del_name)) = self.env_view.confirm_delete_env.clone() {
            let title = format!("Delete environment “{del_name}”?");
            let decision = confirmations::Dialog::new(
                "confirm-delete-environment",
                &title,
                "Removes this environment grouping from Pui. Your repository folders and files on disk are never deleted.",
                "Cancel",
                "Delete environment",
            )
            .destructive(true)
            .show(ctx, |_ui| {});
            match decision {
                Some(confirmations::Choice::Confirm) => {
                    self.prefs.environments.retain(|e| e.id != del_id);
                    if self.prefs.active_environment_id.as_deref() == Some(&del_id) {
                        self.prefs.active_environment_id =
                            self.prefs.environments.first().map(|e| e.id.clone());
                    }
                    self.env_view.confirm_delete_env = None;
                    self.env_view.env_dialog = None;
                    self.ensure_environments();
                }
                Some(confirmations::Choice::Cancel) => {
                    self.env_view.confirm_delete_env = None;
                }
                None => {}
            }
            return;
        }

        if self.env_view.accounts_dialog_open {
            self.render_git_accounts_dialog(ctx);
            return;
        }

        if self.env_view.env_dialog.is_some() {
            self.render_env_editor_dialog(ctx);
        }
    }

    fn render_env_editor_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.env_view.env_dialog.clone() else {
            return;
        };
        let is_edit = draft.editing_id.is_some();
        let can_delete = is_edit && self.prefs.environments.len() > 1;
        let mut close_dialog = false;
        let mut save_dialog = false;
        let mut open_accounts = false;
        let mut request_delete = false;
        let mut pick_folder = false;
        let mut remove_idx: Option<usize> = None;

        let out = prompt_ui::modal(ctx, egui::Id::new("pui-environment-editor"), 500.0, |ui| {
            if prompt_ui::close(ui) {
                close_dialog = true;
            }
            prompt_ui::heading(
                ui,
                if is_edit {
                    "Edit environment"
                } else {
                    "New environment"
                },
                "Group multiple folders under one pinned Git account so commits, SSH, HTTPS, gh/glab, terminals, and subagents always use that account.",
            );
            ui.add_space(6.0);

            let max_scroll = (ctx.screen_rect().height() - 250.0).clamp(140.0, 420.0);
            egui::ScrollArea::vertical()
                .id_salt("env-editor-scroll")
                .max_height(max_scroll)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(theme::small(ui, "Environment name"));
                    ui.add_space(4.0);
                    env_text_input(
                        ui,
                        &mut draft.name,
                        "env-editor-name",
                        "e.g. Personal, Work, Open Source",
                        80,
                    );

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(theme::small(ui, "Pinned Git account"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if prompt_ui::text_link(ui, "Manage Git accounts…", Icon::Plus, true)
                                .clicked()
                            {
                                open_accounts = true;
                            }
                        });
                    });
                    ui.add_space(4.0);

                    if prompt_ui::option(
                        ui,
                        "System default Git",
                        "Use your Mac's ambient ~/.gitconfig, ssh-agent, and active gh/glab login.",
                        draft.git_account_id.is_none(),
                    )
                    .clicked()
                    {
                        draft.git_account_id = None;
                    }
                    for acct in &self.prefs.git_accounts {
                        let selected = draft.git_account_id.as_deref() == Some(&acct.id);
                        let title = format!("{} ({})", acct.label, acct.badge());
                        if prompt_ui::option(ui, &title, &acct.summary(), selected).clicked() {
                            draft.git_account_id = Some(acct.id.clone());
                        }
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label(theme::small(
                            ui,
                            format!("Workspace folders ({})", draft.folders.len()),
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if prompt_ui::text_link(
                                ui,
                                "Add folder…",
                                Icon::Folder,
                                self.env_view.env_folder_picker_rx.is_none(),
                            )
                            .clicked()
                            {
                                pick_folder = true;
                            }
                        });
                    });
                    ui.add_space(4.0);

                    if draft.folders.is_empty() {
                        prompt_ui::note(
                            ui,
                            "Add one or more repository folders to this environment.",
                        );
                    } else {
                        for (idx, folder) in draft.folders.iter().enumerate() {
                            ui.push_id((idx, folder), |ui| {
                                egui::Frame::new()
                                    .fill(prompt_ui::subtle(ui.ctx()))
                                    .stroke(Stroke::new(1.0, prompt_ui::border(ui.ctx())))
                                    .corner_radius(8)
                                    .inner_margin(egui::Margin::symmetric(12, 9))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(display_path(folder))
                                                    .size(11.5)
                                                    .color(theme::palette(ui.ctx()).text),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if prompt_ui::icon_action(
                                                        ui,
                                                        Icon::Close,
                                                        "Remove folder from environment",
                                                        true,
                                                    )
                                                    .clicked()
                                                    {
                                                        remove_idx = Some(idx);
                                                    }
                                                },
                                            );
                                        });
                                    });
                            });
                        }
                    }

                    if let Some(err) = &draft.error {
                        ui.add_space(4.0);
                        ui.colored_label(theme::palette(ui.ctx()).red, err);
                    }
                });

            ui.add_space(8.0);
            prompt_ui::footer(ui, |ui| {
                let can_save = !draft.name.trim().is_empty() && !draft.folders.is_empty();
                if prompt_ui::button(
                    ui,
                    if is_edit {
                        "Save changes"
                    } else {
                        "Create environment"
                    },
                    prompt_ui::Button::Primary,
                    can_save,
                )
                .clicked()
                {
                    save_dialog = true;
                }
                if prompt_ui::button(ui, "Cancel", prompt_ui::Button::Secondary, true).clicked() {
                    close_dialog = true;
                }
                if can_delete
                    && prompt_ui::button(ui, "Delete", prompt_ui::Button::Danger, true).clicked()
                {
                    request_delete = true;
                }
            });
        });

        if out.should_close() {
            close_dialog = true;
        }
        if let Some(idx) = remove_idx
            && idx < draft.folders.len()
        {
            draft.folders.remove(idx);
        }
        if pick_folder && self.env_view.env_folder_picker_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.env_view.env_folder_picker_rx = Some(rx);
            let start_dir = draft
                .folders
                .last()
                .cloned()
                .unwrap_or_else(|| self.prefs.cwd.clone());
            let repaint = ctx.clone();
            std::thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new();
                if start_dir.is_dir() {
                    dialog = dialog.set_directory(start_dir);
                }
                let _ = tx.send(dialog.pick_folder());
                repaint.request_repaint();
            });
        }
        if request_delete && let Some(id) = draft.editing_id.clone() {
            self.env_view.confirm_delete_env = Some((id, draft.name.clone()));
            self.env_view.env_dialog = Some(draft);
            return;
        }
        if open_accounts {
            self.env_view.env_dialog = Some(draft);
            self.open_git_accounts_dialog(ctx);
            return;
        }
        if save_dialog {
            let clean_name = draft.name.trim().to_owned();
            if clean_name.is_empty() || draft.folders.is_empty() {
                draft.error = Some("Enter a name and add at least one folder.".into());
                self.env_view.env_dialog = Some(draft);
                return;
            }
            let target_id = if let Some(edit_id) = draft.editing_id.clone() {
                if let Some(existing) = self.prefs.environments.iter_mut().find(|e| e.id == edit_id)
                {
                    existing.name = clean_name;
                    existing.folders = draft.folders.clone();
                    if existing
                        .active_folder
                        .as_ref()
                        .is_none_or(|f| !existing.folders.contains(f))
                    {
                        existing.active_folder = existing.folders.first().cloned();
                    }
                    existing.git_account_id = draft.git_account_id.clone();
                }
                edit_id
            } else {
                let id = new_slug_id("env");
                let active_folder = draft.folders.first().cloned();
                self.prefs.environments.push(Environment {
                    id: id.clone(),
                    name: clean_name,
                    folders: draft.folders.clone(),
                    active_folder,
                    git_account_id: draft.git_account_id.clone(),
                });
                id
            };
            self.env_view.env_dialog = None;
            self.select_environment(&target_id);
            return;
        }
        if close_dialog {
            self.env_view.env_dialog = None;
        } else {
            self.env_view.env_dialog = Some(draft);
        }
    }

    fn render_git_accounts_dialog(&mut self, ctx: &egui::Context) {
        let mut close_dialog = false;
        let mut rescan = false;
        let mut import_cli: Option<DiscoveredCliAccount> = None;
        let mut start_new_account = false;
        let mut edit_account_id: Option<String> = None;
        let mut delete_account_id: Option<String> = None;
        let mut save_draft = false;
        let mut cancel_draft = false;
        let mut verify_draft = false;
        let mut browse_ssh = false;

        let mut draft = self.env_view.account_draft.clone();
        let discovered = self.env_view.discovery.clone();

        let out = prompt_ui::modal(ctx, egui::Id::new("pui-git-accounts-dialog"), 540.0, |ui| {
            if prompt_ui::close(ui) {
                close_dialog = true;
            }
            prompt_ui::heading(
                ui,
                "Git accounts",
                "Pin a Git identity, SSH private key (-o IdentitiesOnly=yes), and gh/glab login to any environment without changing global ~/.gitconfig.",
            );
            ui.add_space(6.0);

            let max_scroll = (ctx.screen_rect().height() - 250.0).clamp(140.0, 440.0);
            egui::ScrollArea::vertical()
                .id_salt("git-accounts-scroll")
                .max_height(max_scroll)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());

                    ui.horizontal(|ui| {
                        ui.label(theme::small(
                            ui,
                            format!("Saved Git accounts ({})", self.prefs.git_accounts.len()),
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if prompt_ui::text_link(ui, "New account…", Icon::Plus, true).clicked()
                            {
                                start_new_account = true;
                            }
                            if prompt_ui::text_link(
                                ui,
                                "Scan Mac",
                                Icon::Search,
                                self.env_view.discovery_rx.is_none(),
                            )
                            .clicked()
                            {
                                rescan = true;
                            }
                        });
                    });

                    for acct in &self.prefs.git_accounts {
                        ui.push_id(&acct.id, |ui| {
                            egui::Frame::new()
                                .fill(prompt_ui::subtle(ui.ctx()))
                                .stroke(Stroke::new(1.0, prompt_ui::border(ui.ctx())))
                                .corner_radius(7)
                                .inner_margin(10)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} · {}",
                                                    acct.label,
                                                    acct.badge()
                                                ))
                                                .size(12.5)
                                                .strong()
                                                .color(theme::palette(ui.ctx()).text),
                                            );
                                            ui.label(theme::small(ui, acct.summary()));
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if prompt_ui::icon_action(
                                                    ui,
                                                    Icon::Close,
                                                    "Remove Git account",
                                                    true,
                                                )
                                                .clicked()
                                                {
                                                    delete_account_id = Some(acct.id.clone());
                                                }
                                                if prompt_ui::text_link(
                                                    ui,
                                                    "Edit",
                                                    Icon::Sliders,
                                                    true,
                                                )
                                                .clicked()
                                                {
                                                    edit_account_id = Some(acct.id.clone());
                                                }
                                            },
                                        );
                                    });
                                });
                        });
                    }

                    if let Some(snap) = &discovered {
                        let unimported: Vec<_> = snap
                            .cli_accounts
                            .iter()
                            .filter(|d| {
                                !self.prefs.git_accounts.iter().any(|a| {
                                    a.host.eq_ignore_ascii_case(&d.host)
                                        && a.username.eq_ignore_ascii_case(&d.username)
                                })
                            })
                            .cloned()
                            .collect();
                        if !unimported.is_empty() {
                            ui.add_space(6.0);
                            ui.label(theme::small(ui, "Detected CLI logins on this Mac"));
                            for item in unimported {
                                let title = format!(
                                    "Import @{} ({} · {})",
                                    item.username,
                                    item.provider.label(),
                                    item.host
                                );
                                if prompt_ui::option(
                                    ui,
                                    &title,
                                    "Click to pre-fill a Git account from this logged-in CLI session.",
                                    false,
                                )
                                .clicked()
                                {
                                    import_cli = Some(item);
                                }
                            }
                        }
                    }

                    if let Some(d) = &mut draft {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.label(
                            RichText::new(if d.editing_id.is_some() {
                                "Edit Git account"
                            } else {
                                "Configure Git account"
                            })
                            .size(13.0)
                            .strong(),
                        );

                        ui.label(theme::small(ui, "Account label"));
                        ui.add_space(3.0);
                        env_text_input(ui, &mut d.label, "acct-label", "e.g. Personal, Work", 64);

                        ui.add_space(6.0);
                        ui.label(theme::small(ui, "Provider"));
                        ui.horizontal_wrapped(|ui| {
                            for p in [
                                GitProvider::GitHub,
                                GitProvider::GitLab,
                                GitProvider::Custom,
                            ] {
                                if theme::choice(ui, d.provider == p, p.label()).clicked() {
                                    d.provider = p;
                                    if d.host.trim().is_empty()
                                        || d.host == "github.com"
                                        || d.host == "gitlab.com"
                                    {
                                        d.host = p.default_host().to_owned();
                                    }
                                }
                            }
                        });

                        ui.add_space(6.0);
                        ui.label(theme::small(ui, "Host & username"));
                        ui.add_space(3.0);
                        ui.columns(2, |cols| {
                            env_text_input(&mut cols[0], &mut d.host, "acct-host", "github.com", 128);
                            env_text_input(
                                &mut cols[1],
                                &mut d.username,
                                "acct-user",
                                "username (e.g. RebliNk17)",
                                128,
                            );
                        });

                        ui.add_space(6.0);
                        ui.label(theme::small(ui, "Commit author name & email"));
                        ui.add_space(3.0);
                        ui.columns(2, |cols| {
                            env_text_input(
                                &mut cols[0],
                                &mut d.author_name,
                                "acct-author-name",
                                "Author name",
                                128,
                            );
                            env_text_input(
                                &mut cols[1],
                                &mut d.author_email,
                                "acct-author-email",
                                "author@example.com",
                                160,
                            );
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(theme::small(
                                ui,
                                "SSH private key (-o IdentitiesOnly=yes)",
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if prompt_ui::text_link(
                                    ui,
                                    "Browse key…",
                                    Icon::Folder,
                                    self.env_view.ssh_key_picker_rx.is_none(),
                                )
                                .clicked()
                                {
                                    browse_ssh = true;
                                }
                            });
                        });
                        ui.add_space(3.0);
                        env_text_input(
                            ui,
                            &mut d.ssh_key_path,
                            "acct-ssh-key",
                            "~/.ssh/id_ed25519 (optional)",
                            512,
                        );
                        if let Some(snap) = &discovered
                            && !snap.ssh_keys.is_empty()
                        {
                            ui.horizontal_wrapped(|ui| {
                                for key in &snap.ssh_keys {
                                    let short = key
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("key");
                                    let full = key.display().to_string();
                                    if theme::choice(ui, d.ssh_key_path == full, short).clicked() {
                                        d.ssh_key_path = full;
                                    }
                                }
                            });
                        }

                        if d.provider != GitProvider::Custom {
                            prompt_ui::compact_toggle_row(
                                ui,
                                &mut d.use_cli_auth,
                                &format!(
                                    "Isolate {} CLI & HTTPS Git via logged-in @username token",
                                    d.provider.label()
                                ),
                            );
                        }

                        if let Some(status) = &d.status {
                            match status {
                                Ok(msg) => {
                                    ui.colored_label(theme::palette(ui.ctx()).green, msg);
                                }
                                Err(err) => {
                                    ui.colored_label(theme::palette(ui.ctx()).red, err);
                                }
                            }
                        }

                        ui.horizontal(|ui| {
                            let can_save_acct = !d.label.trim().is_empty()
                                && (!d.author_email.trim().is_empty()
                                    || !d.ssh_key_path.trim().is_empty()
                                    || !d.username.trim().is_empty());
                            if prompt_ui::button(
                                ui,
                                "Save account",
                                prompt_ui::Button::Primary,
                                can_save_acct,
                            )
                            .clicked()
                            {
                                save_draft = true;
                            }
                            if prompt_ui::button(
                                ui,
                                "Verify auth",
                                prompt_ui::Button::Secondary,
                                self.env_view.verify_rx.is_none(),
                            )
                            .clicked()
                            {
                                verify_draft = true;
                            }
                            if prompt_ui::button(
                                ui,
                                "Cancel edit",
                                prompt_ui::Button::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                cancel_draft = true;
                            }
                        });
                    }
                });

            ui.add_space(8.0);
            prompt_ui::footer(ui, |ui| {
                if prompt_ui::button(ui, "Done", prompt_ui::Button::Primary, true).clicked() {
                    close_dialog = true;
                }
            });
        });

        if out.should_close() {
            close_dialog = true;
        }
        if rescan {
            self.env_view.trigger_discovery(ctx);
        }
        if start_new_account {
            let (def_name, def_email) = self
                .env_view
                .discovery
                .as_ref()
                .map(|s| (s.global_user_name.clone(), s.global_user_email.clone()))
                .unwrap_or_default();
            draft = Some(AccountDraft {
                host: "github.com".into(),
                author_name: def_name,
                author_email: def_email,
                use_cli_auth: true,
                ..Default::default()
            });
        }
        if let Some(cli) = import_cli {
            let (def_name, def_email) = self
                .env_view
                .discovery
                .as_ref()
                .map(|s| (s.global_user_name.clone(), s.global_user_email.clone()))
                .unwrap_or_default();
            let first_ssh = self
                .env_view
                .discovery
                .as_ref()
                .and_then(|s| s.ssh_keys.first())
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            draft = Some(AccountDraft {
                editing_id: None,
                label: cli.username.clone(),
                provider: cli.provider,
                host: cli.host,
                username: cli.username,
                author_name: def_name,
                author_email: def_email,
                ssh_key_path: first_ssh,
                use_cli_auth: true,
                status: None,
            });
        }
        if let Some(id) = edit_account_id
            && let Some(acct) = self.prefs.git_accounts.iter().find(|a| a.id == id)
        {
            draft = Some(AccountDraft {
                editing_id: Some(acct.id.clone()),
                label: acct.label.clone(),
                provider: acct.provider,
                host: acct.host.clone(),
                username: acct.username.clone(),
                author_name: acct.author_name.clone(),
                author_email: acct.author_email.clone(),
                ssh_key_path: acct
                    .ssh_key_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                use_cli_auth: acct.cli_account.is_some(),
                status: None,
            });
        }
        if let Some(del_id) = delete_account_id {
            self.prefs.git_accounts.retain(|a| a.id != del_id);
            for env in &mut self.prefs.environments {
                if env.git_account_id.as_deref() == Some(&del_id) {
                    env.git_account_id = None;
                }
            }
            if let Some(env_draft) = &mut self.env_view.env_dialog
                && env_draft.git_account_id.as_deref() == Some(&del_id)
            {
                env_draft.git_account_id = None;
            }
            self.sync_git_env_bindings();
        }
        if browse_ssh && self.env_view.ssh_key_picker_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.env_view.ssh_key_picker_rx = Some(rx);
            let repaint = ctx.clone();
            std::thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new();
                if let Some(home) = dirs::home_dir() {
                    let ssh = home.join(".ssh");
                    if ssh.is_dir() {
                        dialog = dialog.set_directory(ssh);
                    }
                }
                let _ = tx.send(dialog.pick_file());
                repaint.request_repaint();
            });
        }
        if verify_draft
            && let Some(d) = &draft
            && self.env_view.verify_rx.is_none()
        {
            let candidate = draft_to_git_account(d);
            let (tx, rx) = mpsc::channel();
            self.env_view.verify_rx = Some(rx);
            let repaint = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(verify_git_account(&candidate));
                repaint.request_repaint();
            });
        }
        if save_draft && let Some(d) = &draft {
            let saved = draft_to_git_account(d);
            let saved_id = saved.id.clone();
            if let Some(existing) = self
                .prefs
                .git_accounts
                .iter_mut()
                .find(|a| a.id == saved_id)
            {
                *existing = saved;
            } else {
                self.prefs.git_accounts.push(saved);
            }
            if let Some(env_draft) = &mut self.env_view.env_dialog
                && env_draft.git_account_id.is_none()
            {
                env_draft.git_account_id = Some(saved_id);
            }
            draft = None;
            self.sync_git_env_bindings();
        }
        if cancel_draft {
            draft = None;
        }
        if close_dialog {
            self.env_view.accounts_dialog_open = false;
            self.env_view.account_draft = None;
        } else {
            self.env_view.account_draft = draft;
        }
    }
}

fn expand_tilde(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return Some(home.join(rest));
    }
    Some(PathBuf::from(trimmed))
}

fn draft_to_git_account(d: &AccountDraft) -> GitAccount {
    let id = d
        .editing_id
        .clone()
        .unwrap_or_else(|| new_slug_id("gitacct"));
    let username = d.username.trim().to_owned();
    let cli_account = (d.use_cli_auth && d.provider != GitProvider::Custom && !username.is_empty())
        .then(|| username.clone());
    GitAccount {
        id,
        label: d.label.trim().to_owned(),
        provider: d.provider,
        host: if d.host.trim().is_empty() {
            d.provider.default_host().to_owned()
        } else {
            d.host.trim().to_owned()
        },
        username,
        author_name: d.author_name.trim().to_owned(),
        author_email: d.author_email.trim().to_owned(),
        ssh_key_path: expand_tilde(&d.ssh_key_path),
        cli_account,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_app(ctx: &egui::Context) -> Pui {
        Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        )
    }

    #[test]
    fn auto_migrates_existing_projects_into_default_multi_folder_environment() {
        let ctx = egui::Context::default();
        let mut app = make_test_app(&ctx);
        app.prefs.environments.clear();
        app.sessions.clear();
        app.prefs.chats.clear();
        app.agents.nodes.clear();
        app.prefs.cwd = PathBuf::from("/Users/shai/personal/pui");
        app.prefs.projects = vec![
            PathBuf::from("/Users/shai/personal/pui"),
            PathBuf::from("/Users/shai/git/AndroidEmulatorAPI"),
        ];
        app.ensure_environments();

        assert_eq!(app.prefs.environments.len(), 1);
        let env = &app.prefs.environments[0];
        assert_eq!(env.name, "Default");
        assert_eq!(env.folders.len(), 2);
        assert_eq!(
            env.primary_folder().unwrap(),
            &PathBuf::from("/Users/shai/personal/pui")
        );
    }

    #[test]
    fn environment_dialogs_render_cleanly_in_light_dark_and_narrow_viewports() {
        let ctx = egui::Context::default();
        let mut app = make_test_app(&ctx);
        app.prefs.git_accounts.push(GitAccount {
            id: "acct-1".into(),
            label: "Personal".into(),
            provider: GitProvider::GitHub,
            host: "github.com".into(),
            username: "RebliNk17".into(),
            author_name: "Shai".into(),
            author_email: "shai@example.com".into(),
            ssh_key_path: Some(PathBuf::from("/Users/shai/.ssh/id_ed25519")),
            cli_account: Some("RebliNk17".into()),
        });
        app.env_view.env_dialog = Some(EnvDraft {
            editing_id: None,
            name: "Personal".into(),
            folders: vec![
                PathBuf::from("/Users/shai/personal/pui"),
                PathBuf::from("/Users/shai/personal/side-repo"),
            ],
            git_account_id: Some("acct-1".into()),
            error: None,
        });

        for (dark, width) in [(true, 960.0), (false, 360.0)] {
            ctx.set_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(width, 680.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(input.take(), |ctx| {
                app.show_environment_dialogs(ctx);
            });
            assert!(app.env_view.env_dialog.is_some());
        }

        // Escape dismisses cleanly.
        let mut esc = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(900.0, 680.0),
            )),
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(esc.take(), |ctx| {
            app.show_environment_dialogs(ctx);
        });
        assert!(app.env_view.env_dialog.is_none());
    }
}
