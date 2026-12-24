//! In-Factory, read-only inspector for Factory-owned workers (capability stages and
//! the AI intent refiner). Keeps the user inside Software Factory: it never switches
//! chats, answers worker dialogs, approves actions or runs commands. The only actions
//! on executable work are Back and an owner-checked cancel. Questions use a separate tool-free Pi exchange.
use super::conversation::public_text;
use super::*;
use crate::app::agents::FactoryWorkerOwner;
use crate::factory::conversations::{Address, Entry, Record};
use crate::factory::orchestrator::RunStatus;

#[cfg(test)]
pub(super) mod tests;

/// Long Factory prompts are previewed and expanded on request.
const TASK_PREVIEW_CHARS: usize = 1200;

/// Transient (never persisted) inspector target. Tab, selected run and draft are untouched.
pub(in crate::app) struct FactoryInspector {
    pub owner: FactoryWorkerOwner,
    pub address: Option<Address>,
    pub saved_only: bool,
    pub agent_id: String,
    pub task_expanded: bool,
    pub confirm_cancel: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Unavailable,
    Retained,
    Disconnected,
    Queued,
    Running,
    Waiting,
    Finished,
    Stopped,
    Failed,
}

pub(super) struct Snapshot {
    pub title: String,
    pub context: String,
    pub status: String,
    pub phase: Phase,
    pub task: String,
    pub output: Option<String>,
    pub entries: Vec<Entry>,
    pub error: Option<String>,
    pub blocked: Option<String>,
    pub can_cancel: bool,
    pub stage_worker: bool,
}

enum Action {
    None,
    ToggleTask,
    RequestCancel,
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Only external web/mail links may leave the inspector. Internal `#agent/…` and
/// `#terminal/…` links, local files and localhost previews would switch Pui away from
/// the Factory (or another chat), so they are dropped.
fn external_link(url: &str) -> bool {
    url.starts_with("mailto:")
        || (crate::app::webview::web_url(url) && !crate::app::webview::local_preview_url(url))
}

pub(super) fn retain_external_links(commands: &mut Vec<egui::OutputCommand>, from: usize) {
    let mut index = 0;
    commands.retain(|command| {
        let keep = index < from
            || !matches!(command, egui::OutputCommand::OpenUrl(open) if !external_link(&open.url));
        index += 1;
        keep
    });
}

/// Native styled Markdown without reply-only affordances (no Run-in-Terminal buttons),
/// with link side effects contained to external browsers.
pub(super) fn contained_markdown(ui: &mut egui::Ui, source: &str) {
    let before = ui.ctx().output(|o| o.commands.len());
    crate::markdown::show(ui, source);
    ui.ctx()
        .output_mut(|o| retain_external_links(&mut o.commands, before));
}

fn task_preview(task: &str) -> (String, bool) {
    if task.chars().count() <= TASK_PREVIEW_CHARS {
        return (task.to_owned(), false);
    }
    let mut out = String::new();
    for line in task.lines() {
        if out.chars().count() + line.chars().count() > TASK_PREVIEW_CHARS {
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    if out.trim().is_empty() {
        out = task.chars().take(TASK_PREVIEW_CHARS).collect();
    }
    // Keep a truncated fenced block from swallowing the rest of the card.
    if out.matches("```").count() % 2 == 1 {
        out.push_str("```\n");
    }
    out.push('…');
    (out, true)
}

fn dialog_reason(dialog: &Value) -> String {
    if let Some(approval) = crate::app::prompts::approval(dialog) {
        format!("approval: {}", approval.title)
    } else if let Some(request) = crate::app::questions::Request::parse(dialog) {
        format!("an answer: {}", request.summary())
    } else {
        let title = protocol::string(dialog, "title").trim();
        if title.is_empty() {
            "input".into()
        } else {
            format!("input: {title}")
        }
    }
}

fn card(ui: &mut egui::Ui, fill: Color32, stroke: Color32, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

fn section(ui: &mut egui::Ui, label: &str) {
    let colors = theme::palette(ui.ctx());
    ui.add_space(14.0);
    ui.label(RichText::new(label).size(12.5).strong().color(colors.text));
    ui.add_space(6.0);
}

impl Pui {
    /// Inspect a Factory worker in place. Rejects non-owned or reassigned workers.
    pub(in crate::app) fn open_factory_inspector(
        &mut self,
        owner: FactoryWorkerOwner,
        agent_id: String,
    ) {
        if !self.factory_inspector_owner_valid(&agent_id, &owner) {
            self.factory.error = Some("This worker is no longer available to inspect.".into());
            return;
        }
        let address = match &owner {
            FactoryWorkerOwner::Stage { run_id, stage_idx } => self
                .factory
                .store
                .runs
                .iter()
                .find(|r| &r.id == run_id)
                .and_then(|r| self.root_address(r, *stage_idx)),
            FactoryWorkerOwner::Refiner => None,
        };
        if matches!(owner, FactoryWorkerOwner::Stage { .. })
            && address.as_ref().is_none_or(|k| !self.owns_address(k))
        {
            self.factory.error = Some("Worker attempt identity is unavailable.".into());
            return;
        }
        self.conversation_opened(false);
        self.factory.inspector = Some(FactoryInspector {
            address,
            saved_only: false,
            owner,
            agent_id,
            task_expanded: false,
            confirm_cancel: false,
        });
    }

    pub(super) fn open_address(&mut self, key: Address) {
        let saved_only = !self.owns_address(&key);
        if saved_only && self.retained_record(&key).is_none() {
            self.factory.error = Some("This attempt is unavailable.".into());
            return;
        }
        self.conversation_opened(false);
        self.factory.inspector = Some(FactoryInspector {
            owner: FactoryWorkerOwner::Stage {
                run_id: key.run.clone(),
                stage_idx: key.stage,
            },
            agent_id: key.target().into(),
            address: Some(key),
            saved_only,
            task_expanded: false,
            confirm_cancel: false,
        });
    }
    fn factory_inspector_owner_valid(&self, agent_id: &str, owner: &FactoryWorkerOwner) -> bool {
        if !self.owns_factory_worker(agent_id, owner) {
            return false;
        }
        match owner {
            FactoryWorkerOwner::Refiner => true,
            FactoryWorkerOwner::Stage { run_id, stage_idx } => self
                .factory
                .store
                .runs
                .iter()
                .find(|r| &r.id == run_id)
                .and_then(|r| r.stages.get(*stage_idx))
                .is_some_and(|s| s.agent_id.as_deref() == Some(agent_id)),
        }
    }

    pub(super) fn factory_inspector_snapshot(&self) -> Option<Snapshot> {
        let inspector = self.factory.inspector.as_ref()?;
        let id = inspector.agent_id.as_str();
        let stage_run = match &inspector.owner {
            FactoryWorkerOwner::Stage { run_id, stage_idx } => self
                .factory
                .store
                .runs
                .iter()
                .find(|r| &r.id == run_id)
                .map(|r| (r, *stage_idx)),
            FactoryWorkerOwner::Refiner => None,
        };
        let stage_worker = matches!(inspector.owner, FactoryWorkerOwner::Stage { .. });
        let context = match (&inspector.owner, stage_run) {
            (FactoryWorkerOwner::Refiner, _) => "AI intent refiner · Quick Intake draft".to_owned(),
            (_, Some((run, idx))) => {
                let cap = run
                    .stages
                    .get(idx)
                    .map(|s| s.capability.label())
                    .unwrap_or("Stage");
                let attempt = inspector
                    .address
                    .as_ref()
                    .map(|k| format!(" · {}", k.label()))
                    .unwrap_or_default();
                format!(
                    "{cap} stage{attempt} · {}",
                    public_text(&run.intent_title, 100)
                )
            }
            _ => "Stage worker".to_owned(),
        };
        if inspector.saved_only
            && let Some(record) = inspector
                .address
                .as_ref()
                .and_then(|k| self.retained_record(k))
        {
            return Some(Snapshot {
                title: record.name,
                context: record.address.label(),
                status: format!("Retained · last recorded: {}", record.status),
                phase: Phase::Retained,
                task: record.assignment,
                output: None,
                entries: record.entries,
                error: None,
                blocked: None,
                can_cancel: false,
                stage_worker: true,
            });
        }
        let valid = inspector.address.as_ref().map_or_else(
            || self.factory_inspector_owner_valid(id, &inspector.owner),
            |k| !inspector.saved_only && self.owns_address(k),
        );
        if !valid {
            return Some(Snapshot {
                title: "Worker unavailable".into(),
                context,
                status: "Unavailable".into(),
                phase: Phase::Unavailable,
                task: String::new(),
                output: None,
                entries: Vec::new(),
                error: None,
                blocked: None,
                can_cancel: false,
                stage_worker,
            });
        }
        let node = &self.agents.nodes[id];
        let state = if id == self.agents.active {
            Some(&self.state)
        } else {
            self.agents.parked.get(id).map(|c| &c.state)
        };
        let dialog = state.and_then(|s| s.dialogs.front());
        let node_failure = non_empty(node.failure.as_deref());
        let state_error = state.and_then(|s| non_empty(s.error.as_deref()));
        let ready = state.is_none_or(|s| s.ready());
        let phase = if node_failure.is_some() {
            Phase::Failed
        } else if node.stopped {
            Phase::Stopped
        } else if dialog.is_some() {
            Phase::Waiting
        } else if node.launch.is_none() && !node.settled {
            Phase::Queued
        } else if !node.settled
            && node.launch.is_some()
            && !self.chat_state(id).is_some_and(|(_, _, c)| c)
        {
            Phase::Disconnected
        } else if node.settled && ready {
            if state_error.is_some() {
                Phase::Failed
            } else {
                Phase::Finished
            }
        } else {
            Phase::Running
        };
        let status = match phase {
            Phase::Finished => "Finished".to_owned(),
            _ => self.public_worker_status(id),
        };
        let record = inspector
            .address
            .as_ref()
            .and_then(|k| self.public_record(k));
        let refiner = matches!(inspector.owner, FactoryWorkerOwner::Refiner);
        let stage_artifact = stage_run
            .and_then(|(run, idx)| run.stages.get(idx))
            .map(|s| s.artifact.trim())
            .filter(|a| !a.is_empty())
            .map(|a| public_text(a, 16_000));
        let output = if refiner {
            state
                .and_then(|s| {
                    s.messages
                        .iter()
                        .rev()
                        .find(|m| m.role == "assistant" && !m.text.trim().is_empty())
                })
                .map(|m| public_text(&m.text, 1800))
                .or_else(|| node.result.as_deref().map(|s| public_text(s, 1800)))
        } else {
            stage_artifact
        };
        let (task, entries) = record.map_or_else(
            || {
                (
                    if refiner && self.factory.draft.refining_agent.as_deref() == Some(id) {
                        public_text(&self.factory.draft.raw_intake, 1400)
                    } else {
                        String::new()
                    },
                    vec![],
                )
            },
            |Record {
                 assignment,
                 entries,
                 ..
             }| (assignment, entries),
        );
        let active = matches!(phase, Phase::Queued | Phase::Running | Phase::Waiting);
        let can_cancel = active
            && match (&inspector.owner, stage_run) {
                (FactoryWorkerOwner::Refiner, _) => {
                    self.factory.draft.refining_agent.as_deref() == Some(id)
                }
                (_, Some((run, idx))) => {
                    matches!(run.status, RunStatus::Running | RunStatus::NeedsHuman)
                        && run.current_stage_idx == idx
                        && inspector
                            .address
                            .as_ref()
                            .is_some_and(|k| k.path.len() == 1)
                }
                _ => false,
            };
        let blocked = dialog.map(|d| {
            let hint = if can_cancel {
                if stage_worker {
                    "Use Cancel run to stop it safely; nothing is approved."
                } else {
                    "Use Cancel structuring to stop it safely; nothing is approved."
                }
            } else {
                "Return to the Factory to review this run."
            };
            format!(
                "Waiting for {}. Answer it below, or stop it. {hint}",
                public_text(&dialog_reason(d), 160)
            )
        });
        Some(Snapshot {
            title: public_text(&node.name, 140),
            context,
            status,
            phase,
            task,
            output,
            entries,
            error: node_failure.or(state_error).map(|s| public_text(&s, 480)),
            blocked,
            can_cancel,
            stage_worker,
        })
    }

    pub(super) fn factory_worker_asking(&self, id: &str) -> bool {
        let state = if id == self.agents.active {
            Some(&self.state)
        } else {
            self.agents.parked.get(id).map(|c| &c.state)
        };
        self.agents
            .nodes
            .get(id)
            .is_some_and(|n| n.factory_owner.is_some() && !n.stopped && !n.settled)
            && state.is_some_and(|s| !s.dialogs.is_empty())
    }

    /// The worker's own question or approval, answered through its own connection.
    /// Scope and choices are the ordinary inline prompt's.
    pub(super) fn factory_worker_question(&mut self, ui: &mut egui::Ui, id: &str) {
        if self.factory_worker_asking(id) {
            ui.add_space(8.0);
            // Search and chat fields are on screen too, so ⌘↵, ⌘⌫ and Escape must not
            // decide for the worker. Its buttons stay reachable with Tab.
            let keys = egui::Id::new("side-chat-prompt-keyboard");
            let before = ui.data(|d| d.get_temp::<bool>(keys));
            ui.data_mut(|d| d.insert_temp(keys, false));
            self.with_agent_chat(id, |app| {
                ui.push_id(("factory-worker-question", id), |ui| app.agent_question(ui));
            });
            ui.data_mut(|d| match before {
                Some(value) => {
                    d.insert_temp(keys, value);
                }
                None => {
                    d.remove::<bool>(keys);
                }
            });
        }
    }

    /// Body of the right pane (the only active panel on narrow screens).
    pub(super) fn factory_inspector_body(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(snapshot) = self.factory_inspector_snapshot() else {
            return;
        };
        let Some(inspector) = self.factory.inspector.as_ref() else {
            return;
        };
        let task_expanded = inspector.task_expanded;
        let confirm_cancel = inspector.confirm_cancel;
        let agent_id = inspector.agent_id.clone();
        let owner = inspector.owner.clone();
        let action = render(ui, &snapshot, task_expanded, &agent_id);
        if snapshot.phase == Phase::Waiting {
            self.factory_worker_question(ui, &agent_id);
        }

        if confirm_cancel {
            let description = format!(
                "Stops this stage worker and cancels the run. Saved evidence is kept; nothing is approved or replayed. ({})",
                snapshot.context
            );
            let choice = confirmations::Dialog::new(
                "factory-inspector-cancel-run",
                "Cancel this run?",
                &description,
                "Keep running",
                "Cancel run",
            )
            .show(&ctx, |_| {});
            match choice {
                Some(confirmations::Choice::Confirm) => {
                    if let FactoryWorkerOwner::Stage { run_id, .. } = &owner
                        && snapshot.can_cancel
                        && self.factory_inspector_owner_valid(&agent_id, &owner)
                    {
                        let run_id = run_id.clone();
                        self.cancel_factory_run(&run_id);
                    }
                    if let Some(i) = self.factory.inspector.as_mut() {
                        i.confirm_cancel = false;
                    }
                }
                Some(confirmations::Choice::Cancel) => {
                    if let Some(i) = self.factory.inspector.as_mut() {
                        i.confirm_cancel = false;
                    }
                }
                None => {}
            }
        }

        match action {
            Action::None => {}
            Action::ToggleTask => {
                if let Some(i) = self.factory.inspector.as_mut() {
                    i.task_expanded = !i.task_expanded;
                }
            }
            Action::RequestCancel => {
                if !snapshot.can_cancel || !self.factory_inspector_owner_valid(&agent_id, &owner) {
                    return;
                }
                match owner {
                    FactoryWorkerOwner::Refiner => self.cancel_intent_structuring(),
                    FactoryWorkerOwner::Stage { .. } => {
                        if let Some(i) = self.factory.inspector.as_mut() {
                            i.confirm_cancel = true;
                        }
                    }
                }
            }
        }
    }
}

fn phase_color(phase: Phase, colors: &theme::Palette) -> Color32 {
    match phase {
        Phase::Unavailable | Phase::Disconnected | Phase::Failed => colors.red,
        Phase::Retained => colors.dim,
        Phase::Queued | Phase::Waiting => colors.amber,
        Phase::Running => colors.accent,
        Phase::Finished => colors.green,
        Phase::Stopped => colors.dim,
    }
}

fn empty_output(snapshot: &Snapshot) -> String {
    match snapshot.phase {
        Phase::Queued => {
            "Queued — waiting for a worker slot. Output appears here once the worker starts.".into()
        }
        Phase::Running => format!("No output yet · {}", snapshot.status),
        Phase::Waiting => "No output yet. The worker is paused for input (see above).".into(),
        Phase::Finished => "The worker finished without a written response.".into(),
        Phase::Stopped => "Stopped before producing output.".into(),
        Phase::Failed => "No output. The worker failed (see the error above).".into(),
        Phase::Disconnected => "Disconnected before a response was recorded.".into(),
        Phase::Retained => "No response captured in this saved attempt.".into(),
        Phase::Unavailable => String::new(),
    }
}

fn tool_outcome(text: &str) -> Option<(&str, bool)> {
    let (name, outcome) = text
        .strip_suffix(" · raw output withheld")?
        .rsplit_once(" · ")?;
    match outcome {
        "completed" => Some((name, true)),
        "failed" => Some((name, false)),
        _ => None,
    }
}

fn render(ui: &mut egui::Ui, snapshot: &Snapshot, task_expanded: bool, agent_id: &str) -> Action {
    let colors = theme::palette(ui.ctx());
    let mut action = Action::None;

    // Compact worker identity header (no duplicate "Back to Factory" button since the
    // drawer already has a crisp × close button, and no 3-line boilerplate wall).
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        icons::inline(ui, Icon::Spark, colors.accent);
        ui.add(
            egui::Label::new(
                RichText::new(&snapshot.title)
                    .size(14.5)
                    .strong()
                    .color(colors.text),
            )
            .wrap(),
        );
    });
    ui.add_space(5.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let _ = theme::badge(ui, &snapshot.status, phase_color(snapshot.phase, colors));
        ui.label(
            RichText::new(agent_id)
                .size(11.0)
                .monospace()
                .color(colors.dim),
        );
        ui.label(
            RichText::new("Read-only")
                .size(11.0)
                .color(colors.dim),
        )
        .on_hover_text(
            "Opening this view changes nothing. If the worker asks something, you can answer it here. Public messages and tool outcomes only; raw arguments and tool payloads are withheld.",
        );
        if snapshot.can_cancel {
            let label = if snapshot.stage_worker {
                "Cancel run…"
            } else {
                "Cancel structuring"
            };
            if super::ui::action_pill(ui, label, colors.red, false, true).clicked() {
                action = Action::RequestCancel;
            }
        }
    });
    if !snapshot.context.is_empty() {
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(&snapshot.context)
                    .size(11.5)
                    .color(colors.muted),
            )
            .wrap(),
        );
    }

    if snapshot.phase == Phase::Unavailable {
        ui.add_space(14.0);
        card(ui, colors.surface, colors.border, |ui| {
            ui.label(
                RichText::new("This worker is no longer available.")
                    .size(13.0)
                    .strong()
                    .color(colors.text),
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "It may have ended with a previous session or now belongs to different work. Nothing was replayed. Saved stage evidence remains in the run inspector.",
                    )
                    .size(12.0)
                    .color(colors.muted),
                )
                .wrap(),
            );
        });
        return action;
    }

    if let Some(err) = &snapshot.error {
        ui.add_space(12.0);
        card(
            ui,
            colors.red.gamma_multiply(0.10),
            colors.red.gamma_multiply(0.35),
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new(err).size(12.0).color(colors.red))
                        .selectable(true)
                        .wrap(),
                );
            },
        );
    }
    if let Some(blocked) = &snapshot.blocked {
        ui.add_space(12.0);
        card(
            ui,
            colors.amber.gamma_multiply(0.10),
            colors.amber.gamma_multiply(0.35),
            |ui| {
                ui.label(
                    RichText::new("Needs input")
                        .size(12.0)
                        .strong()
                        .color(colors.amber),
                );
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(RichText::new(blocked).size(12.0).color(colors.text)).wrap(),
                );
            },
        );
    }

    section(ui, "Output");
    card(ui, colors.surface, colors.border, |ui| {
        let mut index = 0;
        while index < snapshot.entries.len() {
            let entry = &snapshot.entries[index];
            if !matches!(entry.role.as_str(), "Tool call" | "Tool result") {
                if entry.role == "Worker" {
                    contained_markdown(ui, &entry.text);
                } else {
                    ui.label(theme::small(ui, &entry.text));
                }
                index += 1;
                continue;
            }
            let start = index;
            let mut tools = Vec::new();
            while let Some(entry) = snapshot.entries.get(index) {
                match entry.role.as_str() {
                    "Tool call" => {
                        let result = snapshot
                            .entries
                            .get(index + 1)
                            .and_then(|next| {
                                (next.role == "Tool result").then_some(next.text.as_str())
                            })
                            .and_then(tool_outcome)
                            .filter(|(name, _)| *name == entry.text);
                        tools.push((entry.text.as_str(), result.map(|(_, ok)| ok)));
                        index += 1 + usize::from(result.is_some());
                    }
                    "Tool result" => {
                        // A bounded record can start after the matching call was pruned.
                        if let Some((name, ok)) = tool_outcome(&entry.text) {
                            tools.push((name, Some(ok)));
                        }
                        index += 1;
                    }
                    _ => break,
                }
            }
            ui.push_id((agent_id, start), |ui| {
                crate::transcript::public_activity(ui, tools)
            });
        }
        if let Some(output) = &snapshot.output {
            contained_markdown(ui, output);
        } else if snapshot.entries.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(empty_output(snapshot))
                        .size(12.0)
                        .color(colors.muted),
                )
                .wrap(),
            );
        }
    });
    section(ui, "Public assignment");
    card(ui, colors.surface, colors.border, |ui| {
        if snapshot.task.trim().is_empty() {
            ui.label(
                RichText::new("No task brief was recorded.")
                    .size(12.0)
                    .color(colors.dim),
            );
            return;
        }
        let (preview, truncated) = task_preview(&snapshot.task);
        if task_expanded || !truncated {
            contained_markdown(ui, &snapshot.task);
        } else {
            contained_markdown(ui, &preview);
        }
        if truncated {
            ui.add_space(8.0);
            let label = if task_expanded {
                "Show less"
            } else {
                "Show full task"
            };
            if prompt_ui::button(ui, label, prompt_ui::Button::Secondary, true).clicked() {
                action = Action::ToggleTask;
            }
        }
    });
    action
}
