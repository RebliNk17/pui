//! Composer first-keystroke session pre-warming and `/ultrareview` multi-agent review dispatch.
use super::*;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const PREWARM_COOLDOWN: Duration = Duration::from_secs(10);
const MAX_TRACKED_SESSIONS: usize = 64;

#[derive(Default)]
pub(super) struct Prewarm {
    last_attempt: BTreeMap<String, Instant>,
}

impl Prewarm {
    fn within_cooldown(&self, key: &str, now: Instant) -> bool {
        self.last_attempt
            .get(key)
            .is_some_and(|last| now.saturating_duration_since(*last) < PREWARM_COOLDOWN)
    }

    fn record(&mut self, key: String, now: Instant) {
        if self.last_attempt.len() >= MAX_TRACKED_SESSIONS && !self.last_attempt.contains_key(&key)
        {
            if let Some(oldest) = self
                .last_attempt
                .iter()
                .min_by_key(|(_, instant)| **instant)
                .map(|(k, _)| k.clone())
            {
                self.last_attempt.remove(&oldest);
            }
        }
        self.last_attempt.insert(key, now);
    }
}

/// Only non-whitespace input that is not a slash command triggers pre-warming.
pub(super) fn eligible_first_input(draft: &str) -> bool {
    let trimmed = draft.trim_start();
    !trimmed.is_empty() && !trimmed.starts_with('/')
}

pub(in crate::app) fn ultrareview_prompt(focus: &str, branch: Option<&str>) -> String {
    let branch_context = match branch.filter(|b| !b.trim().is_empty()) {
        Some(b) => format!("Current workspace branch: `{b}`.\n"),
        None => String::new(),
    };
    let focus_section = if focus.trim().is_empty() {
        String::new()
    } else {
        format!("Requested review focus: **{}**\n", focus.trim())
    };
    format!(
        "Run a deep, parallel multi-agent code review of the current branch and uncommitted workspace changes.\n\
{branch_context}{focus_section}\n\
### Orchestration Steps\n\
1. **Establish diff scope**: Inspect `git status --short`, uncommitted diffs (`git diff` / `git diff --cached`), and branch changes against the base branch (e.g. `main`/`master` or upstream) so you have the exact changed file list and diff context. Do not modify any files.\n\
2. **Spawn 3 parallel read-only `pui_background_agent` reviewers** (`access: \"read-only\"`), passing each reviewer the changed files, base ref/diff summary, and focus scope:\n\
   - **Reviewer 1 — Bugs, Logic & Edge Cases**: off-by-one mistakes, broken invariants, unhandled error/empty/None states, panics/unwraps, and subtle behavioral bugs.\n\
   - **Reviewer 2 — Security, Permissions & Race Conditions**: injection/path-traversal risks, auth/permission boundary bypasses, secret leakage, TOCTOU/concurrency races, and resource leaks.\n\
   - **Reviewer 3 — Architecture, Regressions & Missing Tests**: API/contract regressions, cross-module coupling hazards, performance regressions, and missing unit/integration test coverage.\n\
3. **Await all three**: Call `pui_wait_agents` once with all three `agent_id`s (event-driven wait; no status polling). If `pui_background_agent` is unavailable or blocked by the current permission mode, report that blocker clearly instead of launching unmanaged CLI processes.\n\
4. **Deduplicate & verify**: Cross-check every reported candidate directly against the source files, discard false positives and stylistic nitpicks, merge overlapping findings, and output one **severity-ranked report** (`Critical`, `High`, `Medium`, `Low`) with exact `path:line` references, concrete impact/reproduction, and minimal recommended fix (or state clearly if no actionable issues were found)."
    )
}

impl Pui {
    fn prewarm_session_key(&self) -> String {
        if let Some(ref path) = self.state.session_file
            && !path.is_empty()
        {
            return format!("file:{path}");
        }
        if !self.agents.active.is_empty() {
            return format!("agent:{}", self.agents.active);
        }
        format!("cwd:{}", self.prefs.cwd.display())
    }

    pub(super) fn maybe_prewarm_composer(&mut self, ctx: &egui::Context) -> bool {
        self.maybe_prewarm_composer_at(ctx, Instant::now())
    }

    pub(super) fn maybe_prewarm_composer_at(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        if !eligible_first_input(&self.draft) {
            return false;
        }
        if self.demo
            || self.is_mirror()
            || self.side_chat.rendering
            || self.active_cloud_host().is_some()
            || self.active_cloud_meta().is_some()
        {
            return false;
        }
        if self.client.is_some()
            || self.connected
            || self.loading_chat
            || !self.state.ready()
            || self.deletion.in_progress()
            || self.history_pending.is_some()
            || self.restoring_code()
            || self.resource_reload.pending()
            || self.resource_reload.confirming()
            || self.agents.idle.retiring.contains_key(&self.agents.active)
        {
            return false;
        }
        if let Some(node) = self.agents.nodes.get(&self.agents.active)
            && (node.cloud_host.is_some()
                || node.setup_pending()
                || node.failure.is_some()
                || (node.stopped && node.status != "Saved"))
        {
            return false;
        }
        #[cfg(not(test))]
        if let Some(ref session_file) = self.state.session_file
            && !std::path::Path::new(session_file).is_file()
        {
            return false;
        }
        let key = self.prewarm_session_key();
        if self.prewarm.within_cooldown(&key, now) {
            return false;
        }
        self.prewarm.record(key, now);

        let composer_id = composer_text::widget_id(ctx, "composer");
        let had_focus = ctx.memory(|m| m.has_focus(composer_id));
        let preserved_messages = self.state.messages.clone();
        let preserved_name = self.state.session_name.clone();

        if self.agents.idle.dormant.contains(&self.agents.active) {
            let id = self.agents.active.clone();
            let _ = self.wake_idle_agent(&id);
        } else if !self.resume_agent() {
            let session = self.state.session_file.as_ref().map(PathBuf::from);
            self.connect(ctx, session);
            if !preserved_messages.is_empty() && self.state.messages.is_empty() {
                self.state.messages = preserved_messages;
                if !preserved_name.is_empty() {
                    self.state.session_name = preserved_name;
                }
            }
        }
        if had_focus {
            ctx.memory_mut(|m| m.request_focus(composer_id));
        }
        self.client.is_some()
    }

    pub(super) fn submit_ultrareview(&mut self, args: &str) {
        if self.demo || !self.connected || self.client.is_none() || !self.ultracode_ready {
            self.state.error =
                Some("Connect to Pi before running /ultrareview. Your draft was kept.".into());
            return;
        }
        if !self.state.ready()
            || self.loading_chat
            || self.history_pending.is_some()
            || self.restoring_code()
        {
            self.state.error = Some(
                "Wait for the current operation to finish before running /ultrareview. Your draft was kept."
                    .into(),
            );
            return;
        }
        let branch = self
            .workspace
            .is_git
            .then_some(self.workspace.branch.as_str())
            .filter(|b| !b.is_empty());
        let prompt = ultrareview_prompt(args, branch);
        let composed = self.context_chips.compose(&prompt);
        let message = run_status::WaitingMessage {
            text: composed,
            images: Vec::new(),
            mode: self.prefs.settings.delivery,
        };
        self.prepare_initial_title(&message);
        if !self.deliver_message(message, "prompt") {
            return;
        }
        self.undo_rewind = None;
        self.state.restart_notice.clear();
        self.turn_ux.on_user_submit();
        self.context_chips.clear();
        self.context_chips.clear_quotes();
        self.draft.clear();
        self.recall = Default::default();
        self.completions = Default::default();
        self.focus_composer = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disconnected_local_app(ctx: &egui::Context) -> Pui {
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                ..Default::default()
            },
        );
        app.demo = false;
        app.client = None;
        app.connected = false;
        app.loading_chat = false;
        app.ultracode_ready = false;
        app.state = State {
            session_file: Some("/fixture/saved-local.jsonl".into()),
            session_name: "Saved local chat".into(),
            messages: vec![Message {
                role: "user".into(),
                text: "Earlier prompt".into(),
                timestamp: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        app
    }

    #[test]
    fn first_keystroke_prewarms_idle_local_chat_and_preserves_draft_and_preview() {
        let ctx = egui::Context::default();
        let mut app = disconnected_local_app(&ctx);
        app.focus_composer = true;

        // Render initial frame to focus composer.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx));
            },
        );
        assert!(app.client.is_none());

        // Whitespace and slash commands must NOT pre-warm.
        app.draft = "   ".into();
        assert!(!app.maybe_prewarm_composer_at(&ctx, Instant::now()));
        assert!(app.client.is_none());

        app.draft = "/settings".into();
        assert!(!app.maybe_prewarm_composer_at(&ctx, Instant::now()));
        assert!(app.client.is_none());

        app.draft.clear();
        // Type first real character via UI event!
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                events: vec![egui::Event::Text("F".into())],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx));
            },
        );
        assert_eq!(app.draft, "F");
        assert!(
            app.client.is_some(),
            "Expected background RPC client prewarm"
        );
        assert_eq!(
            app.state.messages.len(),
            1,
            "Existing transcript preview must stay visible during prewarm"
        );
        assert!(ctx.memory(|m| m.has_focus(egui::Id::new("composer"))));
    }

    #[test]
    fn prewarm_respects_ten_second_debounce_and_skips_demo_and_cloud_chats() {
        let ctx = egui::Context::default();
        let mut app = disconnected_local_app(&ctx);
        let t0 = Instant::now();

        // Demo mode never prewarms.
        app.demo = true;
        app.draft = "hello".into();
        assert!(!app.maybe_prewarm_composer_at(&ctx, t0));
        assert!(app.client.is_none());
        app.demo = false;

        // Cloud session never prewarms locally.
        let cloud_path = PathBuf::from("/fixture/saved-local.jsonl");
        app.cloud_session_meta.insert(
            cloud_path.clone(),
            CloudSessionMeta {
                host: crate::remote::CloudHostConfig {
                    name: "cloud".into(),
                    host: "cloud.example.test".into(),
                    port: 443,
                    token: "tok".into(),
                    tls: true,
                },
                status: "Idle".into(),
                busy: false,
                has_pending_dialog: false,
                cwd: "/workspace".into(),
                repo_name: "pui".into(),
                branch: Some("main".into()),
            },
        );
        assert!(!app.maybe_prewarm_composer_at(&ctx, t0));
        assert!(app.client.is_none());
        app.cloud_session_meta.clear();

        // Local chat prewarms on t0.
        assert!(app.maybe_prewarm_composer_at(&ctx, t0));
        assert!(app.client.is_some());

        // Simulate disconnect within 10s: must debounce!
        app.client = None;
        app.connected = false;
        app.loading_chat = false;
        assert!(!app.maybe_prewarm_composer_at(&ctx, t0 + Duration::from_secs(5)));
        assert!(app.client.is_none());

        // After 10s cooldown expires, prewarms again.
        assert!(app.maybe_prewarm_composer_at(&ctx, t0 + Duration::from_secs(11)));
        assert!(app.client.is_some());
    }

    #[test]
    fn ultrareview_dispatches_three_agent_parallel_review_prompt_with_focus() {
        let ctx = egui::Context::default();
        let mut app = disconnected_local_app(&ctx);
        let (client, _, commands) = rpc::Client::stub_with_records();
        app.client = Some(client);
        app.connected = true;
        app.ultracode_ready = true;
        app.workspace.is_git = true;
        app.workspace.branch = "feat/auth-refactor".into();
        app.draft = "/ultrareview auth module".into();

        app.submit(&ctx);

        assert!(app.draft.is_empty());
        assert_eq!(app.deliveries.len(), 1);
        let sent = &app.deliveries[0].message.text;
        assert!(sent.contains("feat/auth-refactor"));
        assert!(sent.contains("auth module"));
        assert!(sent.contains("pui_background_agent"));
        assert!(sent.contains("access: \"read-only\""));
        assert!(sent.contains("Bugs, Logic & Edge Cases"));
        assert!(sent.contains("Security, Permissions & Race Conditions"));
        assert!(sent.contains("Architecture, Regressions & Missing Tests"));
        assert!(sent.contains("pui_wait_agents"));
        assert!(sent.contains("path:line"));

        let rpc_cmds: Vec<_> = commands.try_iter().collect();
        assert!(rpc_cmds.iter().any(|c| c["type"] == "prompt"));
    }
}
