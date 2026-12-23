//! Application controller & native UI for Pui's 6 Claude Code parity power tools:
//! 1. Lifecycle Hooks (`PreToolUse`, `PostToolUse`, `UserPromptSubmit`, `Stop`, `SessionStart`, `Notification`)
//! 2. Auto-Memory & `/memory` Manager
//! 3. `/insights` Session Analytics & Friction Dashboard
//! 4. Custom Agent Personas (`.claude/agents/*.md` & `.pi/agents/*.md`)
//! 5. Browsable MCP / Skill / Hook / Persona Marketplace
//! 6. Session Teleport (Local ↔ Cloud Sandbox & Portable Bundle)
use super::*;
use crate::{
    agent_profiles::{self, AgentProfile, ProfileOrigin},
    hooks::{self, HookEvent, HookPayload, HookRule, HookRunRecord, HookScope, HooksStore},
    insights::{self, FrictionAction, InsightsReport},
    marketplace::{self, CatalogKind},
    memory::{self, MemoryKind, MemoryScope, MemoryStore},
    teleport::{self, TeleportPreview},
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(in crate::app) struct HookDraft {
    pub open: bool,
    pub name: String,
    pub event: Option<HookEvent>,
    pub matcher: String,
    pub command: String,
    pub repo_scoped: bool,
}

#[derive(Default)]
pub(in crate::app) struct MemoryDraft {
    pub content: String,
    pub kind: MemoryKind,
    pub repo_scoped: bool,
}

#[derive(Default)]
pub(in crate::app) struct ProfileDraft {
    pub open: bool,
    pub name: String,
    pub description: String,
    pub model: String,
    pub access: String,
    pub tools_csv: String,
    pub system_prompt: String,
    pub target_claude_dir: bool,
    pub repo_scoped: bool,
}

#[derive(Default)]
pub(in crate::app) struct TeleportModal {
    pub open: bool,
    pub preview: Option<TeleportPreview>,
    pub apply_patch_in_worktree: bool,
    pub status: Option<String>,
    pub error: Option<String>,
}

pub(in crate::app) struct PowerTools {
    // 1. Hooks
    pub hooks: HooksStore,
    pub hooks_path: Option<PathBuf>,
    pub hook_rx: Vec<Receiver<HookRunRecord>>,
    pub hook_draft: HookDraft,
    pub hook_notice: Option<String>,
    /// Tracks toolCallId -> file_path from `tool_execution_start` so `PostToolUse`
    /// receives `$PUI_HOOK_PATH` even when `tool_execution_end` omits arguments.
    pub tool_call_paths: HashMap<String, String>,
    // 2. Auto-Memory
    pub memory: MemoryStore,
    pub memory_path: Option<PathBuf>,
    pub memory_draft: MemoryDraft,
    pub memory_search: String,
    pub memory_notice: Option<String>,
    // 3. Insights
    pub insights_report: Option<InsightsReport>,
    pub insights_rx: Option<Receiver<InsightsReport>>,
    pub insights_loading: bool,
    pub insights_notice: Option<String>,
    // 4. Agent Personas
    pub profiles: Vec<AgentProfile>,
    pub profiles_cwd: Option<PathBuf>,
    pub profile_draft: ProfileDraft,
    pub profile_task_input: String,
    pub profile_notice: Option<String>,
    // 5. Marketplace
    pub marketplace_kind: CatalogKind,
    pub marketplace_query: String,
    pub marketplace_notice: Option<String>,
    pub marketplace_error: Option<String>,
    pub marketplace_installed_cache: HashMap<String, bool>,
    pub marketplace_cache_cwd: Option<PathBuf>,
    pub marketplace_cache_dirty: bool,
    // 6. Teleport
    pub teleport: TeleportModal,
}

impl Default for PowerTools {
    fn default() -> Self {
        Self {
            hooks: HooksStore::default(),
            hooks_path: None,
            hook_rx: Vec::new(),
            hook_draft: HookDraft::default(),
            hook_notice: None,
            tool_call_paths: HashMap::new(),
            memory: MemoryStore::default(),
            memory_path: None,
            memory_draft: MemoryDraft::default(),
            memory_search: String::new(),
            memory_notice: None,
            insights_report: None,
            insights_rx: None,
            insights_loading: false,
            insights_notice: None,
            profiles: Vec::new(),
            profiles_cwd: None,
            profile_draft: ProfileDraft::default(),
            profile_task_input: String::new(),
            profile_notice: None,
            marketplace_kind: CatalogKind::All,
            marketplace_query: String::new(),
            marketplace_notice: None,
            marketplace_error: None,
            marketplace_installed_cache: HashMap::new(),
            marketplace_cache_cwd: None,
            marketplace_cache_dirty: true,
            teleport: TeleportModal {
                apply_patch_in_worktree: true,
                ..Default::default()
            },
        }
    }
}

impl PowerTools {
    pub fn load(demo: bool, cwd: &Path) -> Self {
        let mut this = Self {
            profiles: agent_profiles::discover_profiles(cwd),
            profiles_cwd: Some(cwd.to_path_buf()),
            ..Default::default()
        };
        if demo || cfg!(test) {
            if demo {
                this.hooks.rules = hooks::builtin_presets();
                let _ = this.memory.add_memory(
                    "Use ./scripts/test-rust.sh for full validation before pushing to master.",
                    MemoryKind::BuildTest,
                    MemoryScope::Repo(cwd.to_path_buf()),
                    false,
                    None,
                );
                let _ = this.memory.add_memory(
                    "Prefer concise diffs and Quiet Mac prompt primitives for all dialogs.",
                    MemoryKind::Preference,
                    MemoryScope::Global,
                    true,
                    None,
                );
                this.insights_report = Some(InsightsReport {
                    sessions_scanned: 42,
                    total_turns: 318,
                    total_cost_usd: 24.85,
                    total_input_tokens: 820_000,
                    total_cache_read_tokens: 5_400_000,
                    total_output_tokens: 195_000,
                    cache_hit_pct: 86.8,
                    total_tool_calls: 612,
                    total_tool_failures: 19,
                    models: vec![
                        insights::ModelStats {
                            model: "gemini-4-neon".into(),
                            turns: 220,
                            cost_usd: 16.40,
                            input_tokens: 540_000,
                            cache_read_tokens: 4_100_000,
                            output_tokens: 140_000,
                        },
                        insights::ModelStats {
                            model: "claude-sonnet-4-5".into(),
                            turns: 98,
                            cost_usd: 8.45,
                            input_tokens: 280_000,
                            cache_read_tokens: 1_300_000,
                            output_tokens: 55_000,
                        },
                    ],
                    repos: vec![insights::RepoStats {
                        repo: "pui".into(),
                        sessions: 28,
                        turns: 210,
                        cost_usd: 17.20,
                    }],
                    tools: vec![
                        insights::ToolStats {
                            tool: "bash".into(),
                            calls: 280,
                            failures: 11,
                            sample_error: Some("cargo clippy failed with unused variable".into()),
                        },
                        insights::ToolStats {
                            tool: "edit".into(),
                            calls: 194,
                            failures: 5,
                            sample_error: Some("oldText did not match uniquely".into()),
                        },
                    ],
                    recommendations: vec![insights::FrictionRecommendation {
                        title: "Frequent file edits detected — automate formatting".into(),
                        detail: "Install a PostToolUse auto-format hook so formatting never causes extra lint cycles.".into(),
                        action_label: "Add Rustfmt hook".into(),
                        action: FrictionAction::AddHook {
                            name: "Rust Auto-Format (from Insights)".into(),
                            tool_matcher: "edit|write".into(),
                            command: r#"case "$PUI_HOOK_PATH" in *.rs) rustfmt "$PUI_HOOK_PATH" ;; esac"#.into(),
                        },
                    }],
                });
            }
            return this;
        }
        if let Some(p) = hooks::default_store_path() {
            this.hooks = HooksStore::load_from(&p);
            this.hooks_path = Some(p);
        }
        if let Some(p) = memory::default_store_path() {
            this.memory = MemoryStore::load_from(&p);
            this.memory_path = Some(p);
        }
        this
    }

    pub fn persist_hooks(&mut self) {
        if let Some(path) = &self.hooks_path
            && let Err(e) = self.hooks.save_to(path)
        {
            self.hook_notice = Some(e);
        }
    }

    pub fn persist_memory(&mut self) {
        if let Some(path) = &self.memory_path
            && let Err(e) = self.memory.save_to(path)
        {
            self.memory_notice = Some(e);
        }
    }

    pub fn refresh_profiles(&mut self, cwd: &Path) {
        self.profiles = agent_profiles::discover_profiles(cwd);
        self.profiles_cwd = Some(cwd.to_path_buf());
    }
}

fn pt_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    let _ = theme::badge(ui, text, color);
}

fn pt_input(ui: &mut egui::Ui, value: &mut String, hint: &str, multiline: bool) {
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

fn pt_button(
    ui: &mut egui::Ui,
    label: &str,
    hue: Color32,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    let colors = theme::palette(ui.ctx());
    let resp = ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(11.5).color(if enabled {
            colors.text
        } else {
            colors.dim
        }))
        .fill(if !enabled {
            colors.surface
        } else if primary {
            hue.gamma_multiply(0.20)
        } else {
            colors.surface
        })
        .stroke(Stroke::new(
            1.0_f32,
            if !enabled {
                colors.border
            } else if primary {
                hue.gamma_multiply(0.45)
            } else {
                colors.border
            },
        ))
        .corner_radius(7)
        .min_size(Vec2::new(0.0, 26.0)),
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

impl Pui {
    pub(in crate::app) fn poll_power_tools(&mut self) {
        // 1. Drain finished lifecycle hook executions.
        let mut finished_hooks = Vec::new();
        self.power_tools.hook_rx.retain(|rx| match rx.try_recv() {
            Ok(rec) => {
                finished_hooks.push(rec);
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
        });
        if !finished_hooks.is_empty() {
            let mut should_abort = false;
            for rec in finished_hooks {
                if rec.blocked {
                    should_abort = true;
                    self.state.notice = Some(format!(
                        "Hook \"{}\" blocked tool call: {}",
                        rec.hook_name, rec.stderr
                    ));
                }
                self.power_tools.hooks.record_run(rec);
            }
            self.power_tools.persist_hooks();
            if should_abort && self.state.busy {
                self.stop();
            }
        }

        // 2. Drain background `/insights` session mining job.
        if let Some(rx) = &self.power_tools.insights_rx
            && let Ok(report) = rx.try_recv()
        {
            self.power_tools.insights_report = Some(report);
            self.power_tools.insights_rx = None;
            self.power_tools.insights_loading = false;
        }

        // 3. Refresh personas if active workspace folder changed.
        if self.power_tools.profiles_cwd.as_deref() != Some(self.prefs.cwd.as_path()) {
            self.power_tools.refresh_profiles(&self.prefs.cwd);
        }
    }

    /// Fires matching lifecycle hooks asynchronously on a bounded background thread.
    pub(in crate::app) fn fire_lifecycle_hooks(
        &mut self,
        event: HookEvent,
        tool_name: Option<String>,
        file_path: Option<String>,
        summary: Option<String>,
    ) {
        if self.demo || cfg!(test) {
            return;
        }
        let cwd = self.prefs.cwd.clone();
        let rules = self
            .power_tools
            .hooks
            .matching_rules(event, tool_name.as_deref(), &cwd);
        if rules.is_empty() {
            return;
        }
        let payload = HookPayload {
            event,
            cwd,
            tool_name,
            file_path,
            summary,
        };
        for rule in rules {
            let (tx, rx) = mpsc::channel();
            self.power_tools.hook_rx.push(rx);
            let ctx = self.ctx.clone();
            let payload = payload.clone();
            std::thread::spawn(move || {
                let rec = hooks::execute_hook(&rule, &payload);
                let _ = tx.send(rec);
                ctx.request_repaint();
            });
        }
    }

    pub(in crate::app) fn run_hook_test(&mut self, rule: HookRule) {
        let payload = HookPayload {
            event: rule.event,
            cwd: self.prefs.cwd.clone(),
            tool_name: Some("edit".into()),
            file_path: Some("src/main.rs".into()),
            summary: Some("Manual test from Settings → Hooks".into()),
        };
        if self.demo {
            self.power_tools.hooks.record_run(HookRunRecord {
                id: format!("hrun-{}", &uuid::Uuid::new_v4().to_string()[..8]),
                hook_id: rule.id,
                hook_name: rule.name.clone(),
                event: rule.event,
                tool_name: payload.tool_name,
                exit_code: 0,
                blocked: false,
                duration_ms: 14,
                stdout: "Design preview test succeeded.".into(),
                stderr: String::new(),
                ran_at: hooks::now_secs(),
            });
            self.power_tools.hook_notice = Some(format!("Tested \"{}\" (exit 0).", rule.name));
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.power_tools.hook_rx.push(rx);
        let ctx = self.ctx.clone();
        let name = rule.name.clone();
        std::thread::spawn(move || {
            let rec = hooks::execute_hook(&rule, &payload);
            let _ = tx.send(rec);
            ctx.request_repaint();
        });
        self.power_tools.hook_notice = Some(format!("Running test for \"{name}\"…"));
    }

    pub(in crate::app) fn maybe_auto_capture_memory(&mut self, user_text: &str) {
        if self.demo {
            return;
        }
        let cwd = self.prefs.cwd.clone();
        let session = self.state.session_file.clone();
        if self
            .power_tools
            .memory
            .maybe_auto_capture(user_text, &cwd, session.as_deref())
            .is_some()
        {
            self.power_tools.persist_memory();
        }
    }

    pub(in crate::app) fn refresh_insights(&mut self) {
        if self.demo || self.power_tools.insights_loading {
            return;
        }
        let Some(root) = crate::sessions::session_root() else {
            self.power_tools.insights_notice = Some("Session directory not available yet.".into());
            return;
        };
        self.power_tools.insights_loading = true;
        let (tx, rx) = mpsc::channel();
        self.power_tools.insights_rx = Some(rx);
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let report = insights::analyze_sessions_in(&root, 150);
            let _ = tx.send(report);
            ctx.request_repaint();
        });
    }

    pub(in crate::app) fn open_teleport_modal(&mut self) {
        let title = self
            .state
            .chat_title()
            .unwrap_or_else(|| self.state.session_name.clone());
        let title = if title.trim().is_empty() {
            "Current chat".to_owned()
        } else {
            title
        };
        let preview =
            teleport::inspect_local_state(&self.prefs.cwd, &title, self.state.messages.len());
        self.power_tools.teleport.preview = Some(preview);
        self.power_tools.teleport.open = true;
        self.power_tools.teleport.status = None;
        self.power_tools.teleport.error = None;
    }

    /// Resolves an optional persona `profile` name on agent spawn requests, returning
    /// `(composed_task, resolved_access, resolved_model)`.
    pub(in crate::app) fn apply_agent_profile(
        &self,
        profile_name: Option<&str>,
        task: &str,
        access: &str,
        model: Option<String>,
    ) -> (String, String, Option<String>) {
        let Some(name) = profile_name.map(str::trim).filter(|s| !s.is_empty()) else {
            return (task.to_owned(), access.to_owned(), model);
        };
        let Some(profile) = self
            .power_tools
            .profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
        else {
            return (task.to_owned(), access.to_owned(), model);
        };
        let composed = profile.compose_task_prompt(task);
        let resolved_access = if access.is_empty() {
            profile.access.clone()
        } else {
            access.to_owned()
        };
        let resolved_model = model.or_else(|| profile.model.clone());
        (composed, resolved_access, resolved_model)
    }

    // ==================== SETTINGS PAGE: HOOKS ====================
    pub(in crate::app) fn settings_hooks(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let cwd = self.prefs.cwd.clone();
        let mut changed = false;

        ui.horizontal_wrapped(|ui| {
            let action = pt_button(ui, "+ New hook", colors.accent, true, true);
            reveal::mark(ui, "New hook", action.rect.expand(6.0), true);
            if action.clicked() {
                self.power_tools.hook_draft = HookDraft {
                    open: true,
                    event: Some(HookEvent::PostToolUse),
                    matcher: "edit|write".into(),
                    ..Default::default()
                };
            }
            let action = pt_button(ui, "Import .claude/settings.json", colors.blue, false, true);
            reveal::mark(
                ui,
                "Import .claude/settings.json",
                action.rect.expand(6.0),
                true,
            );
            if action.clicked() {
                let candidate = cwd.join(".claude").join("settings.json");
                let path = if candidate.is_file() {
                    Some(candidate)
                } else {
                    dirs::home_dir().map(|h| h.join(".claude").join("settings.json"))
                };
                if let Some(p) = path.filter(|p| p.is_file()) {
                    match self
                        .power_tools
                        .hooks
                        .import_from_claude_settings(&p, HookScope::Global)
                    {
                        Ok(n) => {
                            changed = true;
                            self.power_tools.hook_notice =
                                Some(format!("Imported {n} hook(s) from {}.", p.display()));
                        }
                        Err(e) => self.power_tools.hook_notice = Some(e),
                    }
                } else {
                    self.power_tools.hook_notice =
                        Some("No .claude/settings.json found in workspace or home.".into());
                }
            }
        });

        if let Some(note) = self.power_tools.hook_notice.clone() {
            ui.add_space(6.0);
            ui.label(RichText::new(note).size(11.5).color(colors.green));
        }

        // 1-click preset pills
        ui.add_space(8.0);
        let heading = ui.label(
            RichText::new("1-Click Presets")
                .size(12.0)
                .strong()
                .color(colors.text),
        );
        reveal::mark(ui, "1-Click Presets", heading.rect.expand(6.0), true);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for preset in hooks::builtin_presets() {
                let installed = self
                    .power_tools
                    .hooks
                    .rules
                    .iter()
                    .any(|r| r.id == preset.id);
                let label = if installed {
                    format!("✓ {}", preset.name)
                } else {
                    format!("+ {}", preset.name)
                };
                if pt_button(ui, &label, colors.green, installed, !installed).clicked() {
                    self.power_tools.hooks.add_rule(preset);
                    changed = true;
                }
            }
        });

        // New hook form
        if self.power_tools.hook_draft.open {
            ui.add_space(10.0);
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.accent.gamma_multiply(0.4)))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Create Lifecycle Hook").size(12.5).strong().color(colors.text));
                    ui.add_space(6.0);
                    pt_input(ui, &mut self.power_tools.hook_draft.name, "Hook name (e.g., Run rustfmt)", false);
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let cur = self.power_tools.hook_draft.event.unwrap_or(HookEvent::PostToolUse);
                        for ev in HookEvent::ALL {
                            if pt_button(ui, ev.label(), colors.accent, cur == ev, true)
                                .on_hover_text(ev.description())
                                .clicked()
                            {
                                self.power_tools.hook_draft.event = Some(ev);
                            }
                        }
                    });
                    ui.add_space(6.0);
                    pt_input(ui, &mut self.power_tools.hook_draft.matcher, "Tool matcher (e.g. edit|write, bash, *)", false);
                    ui.add_space(6.0);
                    pt_input(ui, &mut self.power_tools.hook_draft.command, "Shell command (uses $PUI_HOOK_EVENT, $PUI_HOOK_TOOL, $PUI_HOOK_PATH, stdin JSON)", true);
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.power_tools.hook_draft.repo_scoped, "Scope to current repository only");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if pt_button(ui, "Save hook", colors.green, true, true).clicked()
                            && !self.power_tools.hook_draft.command.trim().is_empty()
                        {
                            let ev = self.power_tools.hook_draft.event.unwrap_or(HookEvent::PostToolUse);
                            let name = if self.power_tools.hook_draft.name.trim().is_empty() {
                                format!("{} hook", ev.label())
                            } else {
                                self.power_tools.hook_draft.name.trim().to_owned()
                            };
                            self.power_tools.hooks.add_rule(HookRule {
                                id: format!("hook-{}", &uuid::Uuid::new_v4().to_string()[..8]),
                                name,
                                enabled: true,
                                event: ev,
                                tool_matcher: self.power_tools.hook_draft.matcher.trim().to_owned(),
                                command: self.power_tools.hook_draft.command.trim().to_owned(),
                                timeout_secs: 15,
                                scope: if self.power_tools.hook_draft.repo_scoped {
                                    HookScope::Repo(cwd.clone())
                                } else {
                                    HookScope::Global
                                },
                            });
                            self.power_tools.hook_draft = HookDraft::default();
                            changed = true;
                        }
                        if pt_button(ui, "Cancel", colors.muted, false, true).clicked() {
                            self.power_tools.hook_draft.open = false;
                        }
                    });
                });
        }

        // Configured rules
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!(
                "Configured Hooks ({})",
                self.power_tools.hooks.rules.len()
            ))
            .size(12.5)
            .strong()
            .color(colors.text),
        );
        ui.add_space(4.0);
        let mut to_test = None;
        let mut to_delete = None;
        for (idx, rule) in self.power_tools.hooks.rules.iter_mut().enumerate() {
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.border))
                .corner_radius(9)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let prev = rule.enabled;
                        ui.checkbox(&mut rule.enabled, "");
                        if rule.enabled != prev {
                            changed = true;
                        }
                        ui.label(
                            RichText::new(&rule.name)
                                .size(12.0)
                                .strong()
                                .color(colors.text),
                        );
                        pt_badge(ui, rule.event.label(), colors.accent);
                        pt_badge(ui, &rule.tool_matcher, colors.blue);
                        pt_badge(ui, &rule.scope.label(), colors.muted);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pt_button(ui, "Remove", colors.red, false, true).clicked() {
                                to_delete = Some(idx);
                            }
                            if pt_button(ui, "Test", colors.green, false, true).clicked() {
                                to_test = Some(rule.clone());
                            }
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(&rule.command)
                                .size(11.0)
                                .monospace()
                                .color(colors.muted),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(5.0);
        }
        if let Some(idx) = to_delete {
            self.power_tools.hooks.rules.remove(idx);
            changed = true;
        }
        if let Some(rule) = to_test {
            self.run_hook_test(rule);
        }

        // Recent hook executions
        if !self.power_tools.hooks.history.is_empty() {
            ui.add_space(10.0);
            ui.label(
                RichText::new("Recent Hook Executions")
                    .size(12.0)
                    .strong()
                    .color(colors.text),
            );
            ui.add_space(4.0);
            for rec in self.power_tools.hooks.history.iter().take(10) {
                let col = if rec.blocked {
                    colors.amber
                } else if rec.exit_code == 0 {
                    colors.green
                } else {
                    colors.red
                };
                ui.horizontal_wrapped(|ui| {
                    pt_badge(
                        ui,
                        if rec.blocked {
                            "BLOCKED"
                        } else if rec.exit_code == 0 {
                            "OK"
                        } else {
                            "ERR"
                        },
                        col,
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} ({}) · exit {} · {}ms",
                            rec.hook_name,
                            rec.event.label(),
                            rec.exit_code,
                            rec.duration_ms
                        ))
                        .size(11.5)
                        .color(colors.text),
                    );
                    if !rec.stderr.is_empty() {
                        ui.label(RichText::new(&rec.stderr).size(11.0).color(colors.red));
                    } else if !rec.stdout.is_empty() {
                        ui.label(RichText::new(&rec.stdout).size(11.0).color(colors.muted));
                    }
                });
            }
        }

        if changed {
            self.power_tools.persist_hooks();
        }
    }

    // ==================== SETTINGS PAGE: MEMORY ====================
    pub(in crate::app) fn settings_memory(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let cwd = self.prefs.cwd.clone();
        let mut changed = false;

        let prev_cap = self.power_tools.memory.auto_capture_enabled;
        let prev_inj = self.power_tools.memory.auto_inject_enabled;
        ui.horizontal_wrapped(|ui| {
            let option = ui.checkbox(
                &mut self.power_tools.memory.auto_capture_enabled,
                "Auto-capture explicit \"Remember that…\" / \"Always use…\" cues",
            );
            reveal::mark(ui, "Auto-capture memories", option.rect.expand(6.0), true);
            let option = ui.checkbox(
                &mut self.power_tools.memory.auto_inject_enabled,
                "Inject learned memories into Factory & new contexts",
            );
            reveal::mark(ui, "Inject learned memories", option.rect.expand(6.0), true);
            let action = pt_button(ui, "Export to AGENTS.md", colors.blue, false, true);
            reveal::mark(ui, "Export to AGENTS.md", action.rect.expand(6.0), true);
            if action.clicked() {
                match self.power_tools.memory.export_to_agents_md(&cwd) {
                    Ok(p) => {
                        self.power_tools.memory_notice =
                            Some(format!("Exported applicable memories to {}.", p.display()));
                    }
                    Err(e) => self.power_tools.memory_notice = Some(e),
                }
            }
        });
        if self.power_tools.memory.auto_capture_enabled != prev_cap
            || self.power_tools.memory.auto_inject_enabled != prev_inj
        {
            changed = true;
        }
        if let Some(note) = self.power_tools.memory_notice.clone() {
            ui.add_space(4.0);
            ui.label(RichText::new(note).size(11.5).color(colors.green));
        }

        ui.add_space(8.0);
        egui::Frame::new()
            .fill(colors.surface)
            .stroke(Stroke::new(1.0_f32, colors.border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let heading = ui.label(
                    RichText::new("Add Memory Entry")
                        .size(12.0)
                        .strong()
                        .color(colors.text),
                );
                reveal::mark(ui, "Add Memory Entry", heading.rect.expand(6.0), true);
                ui.add_space(5.0);
                pt_input(
                    ui,
                    &mut self.power_tools.memory_draft.content,
                    "e.g., Always run ./scripts/test-rust.sh before pushing to master",
                    false,
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for kind in MemoryKind::ALL {
                        let sel = self.power_tools.memory_draft.kind == kind;
                        if pt_button(ui, kind.label(), colors.accent, sel, true).clicked() {
                            self.power_tools.memory_draft.kind = kind;
                        }
                    }
                    ui.checkbox(
                        &mut self.power_tools.memory_draft.repo_scoped,
                        "Repo-scoped",
                    );
                    if pt_button(ui, "+ Save memory", colors.green, true, true).clicked()
                        && !self.power_tools.memory_draft.content.trim().is_empty()
                    {
                        let scope = if self.power_tools.memory_draft.repo_scoped {
                            MemoryScope::Repo(cwd.clone())
                        } else {
                            MemoryScope::Global
                        };
                        let content = self.power_tools.memory_draft.content.clone();
                        let kind = self.power_tools.memory_draft.kind;
                        if self
                            .power_tools
                            .memory
                            .add_memory(
                                &content,
                                kind,
                                scope,
                                false,
                                self.state.session_file.clone(),
                            )
                            .is_some()
                        {
                            self.power_tools.memory_draft.content.clear();
                            self.power_tools.memory_notice = Some("Saved memory.".into());
                            changed = true;
                        }
                    }
                });
            });

        ui.add_space(10.0);
        pt_input(
            ui,
            &mut self.power_tools.memory_search,
            "Search memories…",
            false,
        );
        ui.add_space(8.0);

        let q = self.power_tools.memory_search.trim().to_ascii_lowercase();
        let entries = self.power_tools.memory.entries.clone();
        let mut pin_id = None;
        let mut del_id = None;
        for entry in entries {
            if !q.is_empty() && !entry.content.to_ascii_lowercase().contains(&q) {
                continue;
            }
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(
                    1.0_f32,
                    if entry.pinned {
                        colors.accent.gamma_multiply(0.45)
                    } else {
                        colors.border
                    },
                ))
                .corner_radius(9)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        pt_badge(ui, entry.kind.label(), colors.accent);
                        pt_badge(ui, &entry.scope.label(), colors.blue);
                        if entry.pinned {
                            pt_badge(ui, "Pinned", colors.amber);
                        }
                        if entry.auto_captured {
                            pt_badge(ui, "Auto", colors.green);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pt_button(ui, "Forget", colors.red, false, true).clicked() {
                                del_id = Some(entry.id.clone());
                            }
                            if pt_button(
                                ui,
                                if entry.pinned { "Unpin" } else { "Pin" },
                                colors.amber,
                                false,
                                true,
                            )
                            .clicked()
                            {
                                pin_id = Some(entry.id.clone());
                            }
                        });
                    });
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&entry.content).size(12.0).color(colors.text),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(5.0);
        }
        if let Some(id) = pin_id {
            self.power_tools.memory.toggle_pin(&id);
            changed = true;
        }
        if let Some(id) = del_id {
            self.power_tools.memory.remove(&id);
            changed = true;
        }
        if changed {
            self.power_tools.persist_memory();
        }
    }

    // ==================== SETTINGS PAGE: INSIGHTS ====================
    pub(in crate::app) fn settings_insights(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        if self.power_tools.insights_report.is_none() && !self.power_tools.insights_loading {
            self.refresh_insights();
        }
        ui.horizontal(|ui| {
            let action = pt_button(
                ui,
                if self.power_tools.insights_loading {
                    "Analyzing sessions…"
                } else {
                    "Refresh insights"
                },
                colors.accent,
                true,
                !self.power_tools.insights_loading,
            );
            reveal::mark(ui, "Refresh insights", action.rect.expand(6.0), true);
            if action.clicked() {
                self.refresh_insights();
            }
            if self.power_tools.insights_loading {
                ui.spinner();
            }
        });
        if let Some(note) = self.power_tools.insights_notice.clone() {
            ui.add_space(4.0);
            ui.label(RichText::new(note).size(11.5).color(colors.green));
        }
        ui.add_space(10.0);

        let Some(report) = self.power_tools.insights_report.clone() else {
            ui.label(
                RichText::new("Scanning local session transcripts…")
                    .size(12.0)
                    .color(colors.muted),
            );
            return;
        };

        // KPI strip
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for (label, val, hue) in [
                ("Sessions", report.sessions_scanned.to_string(), colors.text),
                (
                    "Assistant turns",
                    report.total_turns.to_string(),
                    colors.blue,
                ),
                (
                    "Total spend",
                    format!("${:.2}", report.total_cost_usd),
                    colors.accent,
                ),
                (
                    "Cache hit rate",
                    format!("{:.1}%", report.cache_hit_pct),
                    colors.green,
                ),
                (
                    "Tool failures",
                    format!(
                        "{} / {}",
                        report.total_tool_failures, report.total_tool_calls
                    ),
                    if report.total_tool_failures > 0 {
                        colors.amber
                    } else {
                        colors.green
                    },
                ),
            ] {
                egui::Frame::new()
                    .fill(colors.surface)
                    .stroke(Stroke::new(1.0_f32, colors.border))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.label(RichText::new(label).size(10.5).color(colors.muted));
                        ui.label(RichText::new(val).size(15.0).strong().color(hue));
                    });
            }
        });

        // Actionable Friction Recommendations
        if !report.recommendations.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("Friction Recommendations (1-Click Fixes)")
                    .size(12.5)
                    .strong()
                    .color(colors.amber),
            );
            ui.add_space(4.0);
            for rec in &report.recommendations {
                egui::Frame::new()
                    .fill(colors.surface)
                    .stroke(Stroke::new(1.0_f32, colors.amber.gamma_multiply(0.35)))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(11, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&rec.title)
                                    .size(12.0)
                                    .strong()
                                    .color(colors.text),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if pt_button(ui, &rec.action_label, colors.green, true, true)
                                    .clicked()
                                {
                                    match &rec.action {
                                        FrictionAction::AddHook {
                                            name,
                                            tool_matcher,
                                            command,
                                        } => {
                                            self.power_tools.hooks.add_rule(HookRule {
                                                id: format!(
                                                    "hook-{}",
                                                    &uuid::Uuid::new_v4().to_string()[..8]
                                                ),
                                                name: name.clone(),
                                                enabled: true,
                                                event: HookEvent::PostToolUse,
                                                tool_matcher: tool_matcher.clone(),
                                                command: command.clone(),
                                                timeout_secs: 15,
                                                scope: HookScope::Global,
                                            });
                                            self.power_tools.persist_hooks();
                                            self.power_tools.insights_notice =
                                                Some(format!("Added hook \"{name}\"."));
                                        }
                                        FrictionAction::SaveMemory { content } => {
                                            let _ = self.power_tools.memory.add_memory(
                                                content,
                                                MemoryKind::RepoGotcha,
                                                MemoryScope::Global,
                                                false,
                                                None,
                                            );
                                            self.power_tools.persist_memory();
                                            self.power_tools.insights_notice =
                                                Some("Saved recommendation to Memory.".into());
                                        }
                                    }
                                }
                            });
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(&rec.detail).size(11.5).color(colors.muted),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(5.0);
            }
        }

        // Spend by Model
        if !report.models.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("Spend & Turns by Model")
                    .size(12.5)
                    .strong()
                    .color(colors.text),
            );
            ui.add_space(4.0);
            let max_cost = report
                .models
                .iter()
                .map(|m| m.cost_usd)
                .fold(0.01_f64, f64::max);
            for m in report.models.iter().take(8) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&m.model).size(11.5).color(colors.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("${:.2} · {} turns", m.cost_usd, m.turns))
                                .size(11.0)
                                .color(colors.muted),
                        );
                    });
                });
                let frac = (m.cost_usd / max_cost).clamp(0.02, 1.0) as f32;
                let (bar, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
                ui.painter().rect_filled(bar, 2, colors.border);
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, 5.0)),
                    2,
                    colors.accent,
                );
                ui.add_space(4.0);
            }
        }

        // Tool Failure Hotspots
        if !report.tools.is_empty() {
            ui.add_space(10.0);
            ui.label(
                RichText::new("Tool Calls & Failure Hotspots")
                    .size(12.5)
                    .strong()
                    .color(colors.text),
            );
            ui.add_space(4.0);
            for t in report.tools.iter().take(10) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&t.tool)
                            .size(11.5)
                            .monospace()
                            .strong()
                            .color(colors.text),
                    );
                    pt_badge(ui, &format!("{} calls", t.calls), colors.blue);
                    if t.failures > 0 {
                        pt_badge(ui, &format!("{} failed", t.failures), colors.red);
                    }
                    if let Some(sample) = &t.sample_error {
                        ui.label(RichText::new(sample).size(10.5).color(colors.muted));
                    }
                });
            }
        }
    }

    // ==================== SETTINGS PAGE: PERSONAS ====================
    pub(in crate::app) fn settings_personas(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let cwd = self.prefs.cwd.clone();

        ui.horizontal_wrapped(|ui| {
            let action = pt_button(ui, "+ New persona", colors.accent, true, true);
            reveal::mark(ui, "New persona", action.rect.expand(6.0), true);
            if action.clicked() {
                self.power_tools.profile_draft = ProfileDraft {
                    open: true,
                    access: "read-only".into(),
                    target_claude_dir: true,
                    repo_scoped: true,
                    ..Default::default()
                };
            }
            if icons::button(ui, Icon::Refresh, "Refresh personas").clicked() {
                self.power_tools.refresh_profiles(&cwd);
            }
        });
        if let Some(note) = self.power_tools.profile_notice.clone() {
            ui.add_space(4.0);
            ui.label(RichText::new(note).size(11.5).color(colors.green));
        }

        if self.power_tools.profile_draft.open {
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.accent.gamma_multiply(0.45)))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Create Agent Persona (.claude/agents/*.md)")
                            .size(12.5)
                            .strong()
                            .color(colors.text),
                    );
                    ui.add_space(5.0);
                    pt_input(
                        ui,
                        &mut self.power_tools.profile_draft.name,
                        "Persona name (e.g. sql-reviewer)",
                        false,
                    );
                    ui.add_space(5.0);
                    pt_input(
                        ui,
                        &mut self.power_tools.profile_draft.description,
                        "Short description",
                        false,
                    );
                    ui.add_space(5.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Access:").size(11.5).color(colors.muted));
                        for acc in ["read-only", "worktree", "workspace"] {
                            let active = self.power_tools.profile_draft.access == acc;
                            if pt_button(ui, acc, colors.blue, active, true).clicked() {
                                self.power_tools.profile_draft.access = acc.into();
                            }
                        }
                        ui.checkbox(
                            &mut self.power_tools.profile_draft.repo_scoped,
                            "Save to repo",
                        );
                        if self.power_tools.profile_draft.repo_scoped {
                            ui.checkbox(
                                &mut self.power_tools.profile_draft.target_claude_dir,
                                "Use .claude/agents/ (Claude Code compatible)",
                            );
                        }
                    });
                    ui.add_space(5.0);
                    pt_input(
                        ui,
                        &mut self.power_tools.profile_draft.model,
                        "Optional model override (e.g. anthropic/claude-sonnet-4-5)",
                        false,
                    );
                    ui.add_space(5.0);
                    pt_input(
                        ui,
                        &mut self.power_tools.profile_draft.system_prompt,
                        "Persona system prompt instructions…",
                        true,
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if pt_button(ui, "Save persona", colors.green, true, true).clicked() {
                            let target = if self.power_tools.profile_draft.repo_scoped {
                                if self.power_tools.profile_draft.target_claude_dir {
                                    ProfileOrigin::RepoClaude
                                } else {
                                    ProfileOrigin::RepoPi
                                }
                            } else {
                                ProfileOrigin::Global
                            };
                            let profile = AgentProfile {
                                name: self.power_tools.profile_draft.name.trim().to_owned(),
                                description: self
                                    .power_tools
                                    .profile_draft
                                    .description
                                    .trim()
                                    .to_owned(),
                                model: (!self.power_tools.profile_draft.model.trim().is_empty())
                                    .then(|| {
                                        self.power_tools.profile_draft.model.trim().to_owned()
                                    }),
                                access: self.power_tools.profile_draft.access.clone(),
                                tools: self
                                    .power_tools
                                    .profile_draft
                                    .tools_csv
                                    .split(',')
                                    .map(|t| t.trim().to_owned())
                                    .filter(|t| !t.is_empty())
                                    .collect(),
                                system_prompt: self
                                    .power_tools
                                    .profile_draft
                                    .system_prompt
                                    .trim()
                                    .to_owned(),
                                origin: target.clone(),
                                path: None,
                            };
                            match agent_profiles::save_profile(&profile, &cwd, target) {
                                Ok(path) => {
                                    self.power_tools.profile_draft = ProfileDraft::default();
                                    self.power_tools.refresh_profiles(&cwd);
                                    self.power_tools.profile_notice =
                                        Some(format!("Saved persona to {}.", path.display()));
                                }
                                Err(e) => self.power_tools.profile_notice = Some(e),
                            }
                        }
                        if pt_button(ui, "Cancel", colors.muted, false, true).clicked() {
                            self.power_tools.profile_draft.open = false;
                        }
                    });
                });
        }

        ui.add_space(8.0);
        pt_input(
            ui,
            &mut self.power_tools.profile_task_input,
            "Task prompt for 1-click Spawn with Persona…",
            false,
        );
        ui.add_space(8.0);

        let profiles = self.power_tools.profiles.clone();
        let mut spawn_choice: Option<AgentProfile> = None;
        for p in &profiles {
            egui::Frame::new()
                .fill(colors.surface)
                .stroke(Stroke::new(1.0_f32, colors.border))
                .corner_radius(9)
                .inner_margin(egui::Margin::symmetric(11, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&p.name)
                                .size(12.5)
                                .strong()
                                .color(colors.text),
                        );
                        pt_badge(ui, p.origin.label(), colors.accent);
                        pt_badge(ui, &p.access, colors.blue);
                        if let Some(m) = &p.model {
                            pt_badge(ui, m, colors.muted);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pt_button(ui, "Spawn background", colors.green, true, !self.demo)
                                .clicked()
                            {
                                spawn_choice = Some(p.clone());
                            }
                        });
                    });
                    if !p.description.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&p.description).size(11.5).color(colors.muted),
                            )
                            .wrap(),
                        );
                    }
                });
            ui.add_space(5.0);
        }
        if let Some(profile) = spawn_choice {
            let task_text = if self.power_tools.profile_task_input.trim().is_empty() {
                format!(
                    "Review the current repository and recent changes as {}.",
                    profile.name
                )
            } else {
                self.power_tools.profile_task_input.trim().to_owned()
            };
            let source = self.ensure_agent();
            let req = json!({
                "action": "spawn_background",
                "name": format!("Persona · {}", profile.name),
                "profile": profile.name,
                "task": task_text,
                "access": profile.access,
            });
            match self.agent_control(&source, &req) {
                Ok(_) => {
                    self.power_tools.profile_notice = Some(format!(
                        "Spawned background worker using `{}`.",
                        profile.name
                    ));
                }
                Err(e) => self.power_tools.profile_notice = Some(e),
            }
        }
    }

    // ==================== SETTINGS PAGE: MARKETPLACE ====================
    pub(in crate::app) fn settings_marketplace(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let cwd = self.prefs.cwd.clone();

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for kind in CatalogKind::ALL {
                let active = self.power_tools.marketplace_kind == kind;
                if pt_button(ui, kind.label(), colors.accent, active, true).clicked() {
                    self.power_tools.marketplace_kind = kind;
                }
            }
        });
        ui.add_space(6.0);
        reveal::around(ui, "Search the marketplace", |ui| {
            pt_input(
                ui,
                &mut self.power_tools.marketplace_query,
                "Search curated MCP servers, skills, hook packs, and personas…",
                false,
            );
        });
        if let Some(err) = self.power_tools.marketplace_error.clone() {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(11.5).color(colors.red));
        } else if let Some(note) = self.power_tools.marketplace_notice.clone() {
            ui.add_space(4.0);
            ui.label(RichText::new(note).size(11.5).color(colors.green));
        }
        ui.add_space(8.0);

        let q = self
            .power_tools
            .marketplace_query
            .trim()
            .to_ascii_lowercase();
        let items = marketplace::catalog();
        if self.power_tools.marketplace_cache_dirty
            || self.power_tools.marketplace_cache_cwd.as_deref() != Some(cwd.as_path())
        {
            self.power_tools.marketplace_installed_cache.clear();
            for entry in &items {
                let is_inst = marketplace::is_installed(entry, &cwd, &self.power_tools.hooks);
                self.power_tools
                    .marketplace_installed_cache
                    .insert(entry.id.to_owned(), is_inst);
            }
            self.power_tools.marketplace_cache_cwd = Some(cwd.clone());
            self.power_tools.marketplace_cache_dirty = false;
        }
        for entry in items {
            if self.power_tools.marketplace_kind != CatalogKind::All
                && entry.category != self.power_tools.marketplace_kind
            {
                continue;
            }
            if !q.is_empty()
                && !entry.title.to_ascii_lowercase().contains(&q)
                && !entry.summary.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let installed = self
                .power_tools
                .marketplace_installed_cache
                .get(entry.id)
                .copied()
                .unwrap_or(false);
            ui.push_id(entry.id, |ui| {
                egui::Frame::new()
                    .fill(colors.surface)
                    .stroke(Stroke::new(1.0_f32, colors.border))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(entry.title)
                                    .size(12.5)
                                    .strong()
                                    .color(colors.text),
                            );
                            pt_badge(ui, entry.category.label(), colors.accent);
                            pt_badge(ui, entry.badge, colors.blue);
                            if installed {
                                pt_badge(ui, "Installed", colors.green);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let label = if installed { "Reinstall" } else { "Install" };
                                if pt_button(ui, label, colors.green, !installed, !self.demo)
                                    .clicked()
                                {
                                    match marketplace::install_entry(
                                        &entry,
                                        &cwd,
                                        &mut self.power_tools.hooks,
                                    ) {
                                        Ok(msg) => {
                                            self.power_tools.persist_hooks();
                                            self.power_tools.refresh_profiles(&cwd);
                                            self.power_tools.marketplace_cache_dirty = true;
                                            self.power_tools.marketplace_error = None;
                                            self.power_tools.marketplace_notice = Some(msg);
                                        }
                                        Err(e) => self.power_tools.marketplace_error = Some(e),
                                    }
                                }
                            });
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(entry.summary).size(11.5).color(colors.muted),
                            )
                            .wrap(),
                        );
                    });
            });
            ui.add_space(5.0);
        }
    }

    // ==================== QUIET MAC MODAL: SESSION TELEPORT ====================
    pub(in crate::app) fn teleport_dialog(&mut self, ctx: &egui::Context) {
        if !self.power_tools.teleport.open {
            return;
        }
        let colors = theme::palette(ctx);
        let preview = self
            .power_tools
            .teleport
            .preview
            .clone()
            .unwrap_or_default();
        let has_cloud = self.prefs.remote.cloud_host.is_some();
        let mut close = false;
        let mut do_cloud = false;
        let mut do_export = false;
        let mut do_import = false;

        let modal = prompt_ui::modal(ctx, egui::Id::new("session-teleport-modal"), 480.0, |ui| {
            prompt_ui::heading(
                ui,
                "Session Teleport",
                "Transfer this chat's transcript, Git branch, and uncommitted diff between Local Desktop, Pui Cloud, or another machine.",
            );
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(prompt_ui::subtle(ui.ctx()))
                .stroke(Stroke::new(1.0_f32, prompt_ui::border(ui.ctx())))
                .corner_radius(9)
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("Chat: {}", preview.title))
                            .size(12.0)
                            .strong()
                            .color(colors.text),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Branch: {} ({}) · {} messages · {} modified file(s) ({} B diff)",
                            preview.branch,
                            preview.head_commit.as_deref().unwrap_or("—"),
                            preview.message_count,
                            preview.diff_files_count,
                            preview.diff_bytes
                        ))
                        .size(11.0)
                        .color(colors.muted),
                    );
                });
            ui.add_space(8.0);
            ui.checkbox(
                &mut self.power_tools.teleport.apply_patch_in_worktree,
                "When importing a bundle, apply its diff inside a fresh isolated Git worktree",
            );
            if let Some(err) = &self.power_tools.teleport.error {
                ui.add_space(6.0);
                ui.label(RichText::new(err).size(11.5).color(colors.red));
            } else if let Some(msg) = &self.power_tools.teleport.status {
                ui.add_space(6.0);
                ui.label(RichText::new(msg).size(11.5).color(colors.green));
            }
            ui.add_space(10.0);
            prompt_ui::footer(ui, |ui| {
                if prompt_ui::button(
                    ui,
                    "Send to cloud…",
                    prompt_ui::Button::Primary,
                    has_cloud && !self.demo,
                )
                .on_disabled_hover_text(
                    "Pair a Pui Cloud Host in Settings → Remote & Mobile first.",
                )
                .clicked()
                {
                    do_cloud = true;
                }
                if prompt_ui::button(
                    ui,
                    "Export bundle…",
                    prompt_ui::Button::Secondary,
                    !self.demo,
                )
                .clicked()
                {
                    do_export = true;
                }
                if prompt_ui::button(
                    ui,
                    "Import bundle…",
                    prompt_ui::Button::Secondary,
                    !self.demo,
                )
                .clicked()
                {
                    do_import = true;
                }
                if prompt_ui::button(ui, "Close", prompt_ui::Button::Secondary, true).clicked() {
                    close = true;
                }
            });
        });

        if modal.should_close() || close {
            self.power_tools.teleport.open = false;
            return;
        }

        if do_cloud {
            self.power_tools.teleport.open = false;
            self.open_handoff();
        } else if do_export {
            let session_path = self.state.session_file.as_ref().map(PathBuf::from);
            if let Some(dest) = rfd::FileDialog::new()
                .set_title("Export Pui Teleport Bundle")
                .set_file_name("session.pui-teleport.json")
                .save_file()
            {
                match teleport::create_bundle(
                    &self.prefs.cwd,
                    session_path.as_deref(),
                    &preview.title,
                    self.state.messages.len(),
                )
                .and_then(|b| teleport::export_bundle_file(&b, &dest))
                {
                    Ok(saved) => {
                        self.power_tools.teleport.status =
                            Some(format!("Exported teleport bundle to {}.", saved.display()));
                        self.power_tools.teleport.error = None;
                    }
                    Err(e) => self.power_tools.teleport.error = Some(e),
                }
            }
        } else if do_import
            && let Some(src) = rfd::FileDialog::new()
                .set_title("Import Pui Teleport Bundle")
                .add_filter("Pui Teleport Bundle", &["json"])
                .pick_file()
        {
            match teleport::load_bundle_file(&src).and_then(|b| {
                teleport::import_bundle_locally(
                    &b,
                    &self.prefs.cwd,
                    self.power_tools.teleport.apply_patch_in_worktree,
                )
                .map(|(sp, wd)| (b.title, sp, wd))
            }) {
                Ok((title, session_path, work_dir)) => {
                    self.power_tools.teleport.open = false;
                    self.refresh_sessions();
                    self.open_chat(Session {
                        path: session_path,
                        cwd: work_dir.clone(),
                        project: self.prefs.cwd.clone(),
                        title,
                        created: None,
                        modified: std::time::SystemTime::now(),
                    });
                    self.state.notice = Some(format!(
                        "Imported teleported session into {}.",
                        work_dir.display()
                    ));
                }
                Err(e) => self.power_tools.teleport.error = Some(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_power_tool_views_and_teleport_modal_render_in_light_and_dark_themes() {
        for mode in [theme::Theme::Light, theme::Theme::Dark] {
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
            app.open_teleport_modal();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1024.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.settings_hooks(ui);
                        app.settings_memory(ui);
                        app.settings_insights(ui);
                        app.settings_personas(ui);
                        app.settings_marketplace(ui);
                    });
                    app.teleport_dialog(ctx);
                },
            );
        }
    }
}
