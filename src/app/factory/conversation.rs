//! Native, addressed Factory conversations. Records are inert; authority lives only in this window.
use super::*;
use crate::factory::conversations::{Address, Entry, Record, Turn};
use crate::factory::orchestrator::{FactoryRun, StageStatus};
use std::time::{Duration, Instant};
mod panel;
mod route;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct ConversationUi {
    pub(super) workspace: bool,
    focus: bool,
    opener: Option<egui::Id>,
    drafts: HashMap<Option<Address>, (String, bool)>,
    pending: HashMap<String, Pending>,
    revisions: HashMap<Address, (u64, usize, String)>,
    last_capture: Option<Instant>,
}
struct Pending {
    key: Address,
    turn: String,
    model: String,
    started: Instant,
    claimed: bool,
}

// Store only bounded public prose. Never read thinking, system/developer messages,
// tool arguments/results, environment, or session files. Never copy assembled stage prompts.
// Avoid copying probable credentials even from ordinary displayed assistant text.
pub(super) fn public_text(s: &str, limit: usize) -> String {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    if [
        "-----begin ",
        "private key",
        "authorization:",
        "bearer ",
        "api_key",
        "api key:",
        "apikey",
        "password",
        "access_token",
        "token=",
        "token\"",
        "secret\"",
        "api-key",
        "api key=",
        "client_secret",
        "credentials:",
        "token:",
        "secret=",
        "secret:",
        "sk-",
        "ghp_",
        "github_pat_",
        "akia",
        "xoxb-",
        "xoxp-",
        "<thinking>",
        "<analysis>",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return "[Potentially sensitive content withheld]".into();
    }
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i == limit {
            out.push_str(" … [truncated]");
            break;
        }
        if matches!(c, '\n' | '\t')
            || !c.is_control()
                && !matches!(c, '\u{061C}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            out.push(c)
        }
    }
    out
}

impl Pui {
    pub(super) fn chat_state(&self, id: &str) -> Option<(&State, bool, bool)> {
        if id == self.agents.active {
            Some((&self.state, self.connected, self.client.is_some()))
        } else {
            self.agents
                .parked
                .get(id)
                .map(|c| (&c.state, c.connected, c.client.is_some()))
        }
    }
    pub(super) fn root_address(&self, run: &FactoryRun, index: usize) -> Option<Address> {
        let stage = run.stages.get(index)?;
        let root = stage.agent_id.as_ref()?;
        (stage.attempt > 0
            && self
                .factory
                .store
                .intents
                .iter()
                .any(|i| i.id == run.intent_id && i.repo == run.repo))
        .then(|| Address {
            task: run.intent_id.clone(),
            run: run.id.clone(),
            stage: index,
            attempt: stage.attempt,
            path: vec![root.clone()],
        })
    }
    fn address_run(&self, key: &Address) -> Option<&FactoryRun> {
        self.factory.store.runs.iter().find(|r| {
            r.id == key.run
                && r.intent_id == key.task
                && self
                    .factory
                    .store
                    .intents
                    .iter()
                    .any(|i| i.id == key.task && i.repo == r.repo)
        })
    }
    pub(super) fn owns_address(&self, key: &Address) -> bool {
        let Some(run) = self.address_run(key) else {
            return false;
        };
        let Some(stage) = run.stages.get(key.stage) else {
            return false;
        };
        let Some(root) = key.path.first() else {
            return false;
        };
        if key.path.len() > 32
            || stage.attempt != key.attempt
            || stage.agent_id.as_ref() != Some(root)
            || !self.owns_factory_worker(
                root,
                &agents::FactoryWorkerOwner::Stage {
                    run_id: key.run.clone(),
                    stage_idx: key.stage,
                },
            )
        {
            return false;
        }
        for (depth, id) in key.path.iter().enumerate() {
            let Some(node) = self.agents.nodes.get(id) else {
                return false;
            };
            if &node.id != id
                || key.path[..depth].contains(id)
                || node.workflow_id.is_some()
                || node.cloud_host.is_some()
            {
                return false;
            }
            if depth > 0 {
                let parent = &key.path[depth - 1];
                if node.factory_owner.is_some()
                    || node.parent.as_ref() != Some(parent)
                    || !self.agents.nodes[parent].children.contains(id)
                {
                    return false;
                }
            }
        }
        true
    }
    fn addresses(&self, root: Address) -> Vec<Address> {
        let mut found = vec![];
        let mut todo = vec![root];
        while let Some(key) = todo.pop() {
            if !self.owns_address(&key) {
                continue;
            }
            if found.len() >= 128 {
                break;
            }
            if key.path.len() < 32 {
                for child in self.agents.nodes[key.target()]
                    .children
                    .iter()
                    .rev()
                    .take(128)
                {
                    let mut path = key.clone();
                    path.path.push(child.clone());
                    todo.push(path);
                }
            }
            found.push(key);
        }
        found
    }
    pub(super) fn public_record(&self, key: &Address) -> Option<Record> {
        if !self.owns_address(key) {
            return None;
        }
        let run = self.address_run(key)?;
        let stage = &run.stages[key.stage];
        let node = &self.agents.nodes[key.target()];
        let intent = self
            .factory
            .store
            .intents
            .iter()
            .find(|i| i.id == key.task)?;
        let task = if key.path.len() == 1 {
            // Only show fields that actually occur in the recorded assignment; never
            // expose the compiled prompt (it also contains memory and instructions).
            let heading = format!("## Executable Intent: {}", intent.title);
            let objective = format!("**Objective**: {}", intent.objective);
            if node.task.contains(&heading) && node.task.contains(&objective) {
                format!(
                    "# {}\n\n{} · {}\n\n{}",
                    public_text(&intent.title, 140),
                    stage.capability.label(),
                    intent.id,
                    public_text(&intent.objective, 1000)
                )
            } else {
                String::new()
            }
        } else {
            public_text(&node.task, 1400)
        };
        let mut entries = Vec::new();
        if let Some((state, _, _)) = self.chat_state(key.target()) {
            // A forked child can inherit the parent's earlier messages. Start only
            // after this child's genuine host-recorded assignment. No fallback to
            // inherited prose if a fork was compacted or its boundary is missing.
            let start = if key.path.len() == 1 || node.background {
                Some(0)
            } else {
                let assignment = format!(
                    "Parent agent {} assigned this bounded task:\n{}\n\nReturn a concise completion summary, files changed/findings, verification evidence, unresolved blockers. No progress chatter.",
                    key.path[key.path.len() - 2],
                    node.task
                );
                state
                    .messages
                    .iter()
                    .rposition(|m| m.role == "user" && m.text == assignment)
                    .map(|p| p + 1)
            };
            let messages = start
                .and_then(|p| state.messages.get(p..))
                .unwrap_or_default();
            let total = messages.len();
            if total > 24 {
                entries.push(Entry {
                    role: "Record".into(),
                    text: "Earlier messages omitted from this bounded record.".into(),
                })
            }
            for message in messages.iter().skip(total.saturating_sub(24)) {
                // User records may be host wrappers, privileged assignments or forked history.
                // Explicit user questions appear only through the separately correlated turns.
                if message.role != "assistant" {
                    continue;
                }
                if !message.text.trim().is_empty() {
                    entries.push(Entry {
                        role: "Worker".into(),
                        text: public_text(&message.text, 1200),
                    })
                }
                for tool in message.tools.iter().take(12) {
                    let name = public_text(&tool.name, 100);
                    entries.push(Entry {
                        role: "Tool call".into(),
                        text: name.clone(),
                    });
                    if tool.finished {
                        entries.push(Entry {
                            role: "Tool result".into(),
                            text: format!(
                                "{name} · {} · raw output withheld",
                                if tool.failed { "failed" } else { "completed" }
                            ),
                        });
                    }
                }
                if message.error.is_some() {
                    entries.push(Entry {
                        role: "Error".into(),
                        text: "Worker reported an error; provider diagnostics withheld.".into(),
                    })
                }
            }
        }
        if (key.path.len() == 1 || node.background)
            && !entries.iter().any(|e| e.role == "Worker")
            && let Some(s) = node.result.as_deref().filter(|r| !r.trim().is_empty())
        {
            entries.push(Entry {
                role: "Worker".into(),
                text: public_text(s, 1200),
            })
        }
        if entries.len() > 48 {
            entries.drain(..entries.len() - 47);
            entries.insert(
                0,
                Entry {
                    role: "Record".into(),
                    text: "Earlier activity truncated.".into(),
                },
            );
        }
        Some(Record {
            address: key.clone(),
            name: public_text(&node.name, 140),
            assignment: task,
            entries,
            status: self.public_worker_status(key.target()),
        })
    }
    pub(super) fn public_worker_status(&self, id: &str) -> String {
        let Some(n) = self.agents.nodes.get(id) else {
            return "Unavailable".into();
        };
        let (state, connected, client) = self
            .chat_state(id)
            .map_or((None, false, false), |(s, c, p)| (Some(s), c, p));
        if n.failure.is_some() || state.is_some_and(|s| s.error.is_some()) {
            "Failed"
        } else if n.stopped {
            "Stopped"
        } else if n.settled {
            "Finished"
        } else if state.is_some_and(|s| !s.dialogs.is_empty()) {
            "Waiting for input"
        } else if n.launch.is_none() {
            "Queued · waiting for a worker slot"
        } else if !client {
            "Disconnected"
        } else if !connected {
            "Connecting"
        } else {
            "Running"
        }
        .into()
    }
    pub(super) fn capture_factory_conversations(&mut self) {
        self.expire_factory_questions();
        if self.agents.factory_runs.is_empty() {
            return;
        }
        // Capture at most twice per second, with an immediate final capture before settlement.
        let immediate = self.agents.factory_runs.keys().any(|id| {
            self.factory
                .store
                .runs
                .iter()
                .find(|r| &r.id == id && r.status == RunStatus::Running)
                .and_then(|r| r.stages.get(r.current_stage_idx))
                .and_then(|s| s.agent_id.as_ref())
                .and_then(|id| self.agents.nodes.get(id))
                .is_some_and(|n| n.settled || n.stopped || n.failure.is_some())
        });
        if !immediate
            && self
                .factory
                .conversation
                .last_capture
                .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        self.factory.conversation.last_capture = Some(Instant::now());
        let mut keys = vec![];
        for run in self
            .factory
            .store
            .runs
            .iter()
            .filter(|r| self.agents.factory_runs.contains_key(&r.id))
        {
            if let Some(root) = self.root_address(run, run.current_stage_idx) {
                keys.extend(self.addresses(root));
            }
        }
        self.factory
            .conversation
            .revisions
            .retain(|key, _| keys.contains(key));
        let mut dirty = false;
        for key in keys {
            let st = self.chat_state(key.target()).map(|(s, _, _)| s);
            let stamp = (
                st.map_or(0, |s| s.transcript_revision),
                st.map_or(0, |s| s.messages.len()),
                self.public_worker_status(key.target()),
            );
            if self.factory.conversation.revisions.get(&key) == Some(&stamp) {
                continue;
            }
            self.factory
                .conversation
                .revisions
                .insert(key.clone(), stamp);
            if let Some(record) = self.public_record(&key) {
                dirty |= self.factory.store.conversations.retain_worker(record)
            }
        }
        if dirty {
            self.factory.persist()
        }
    }
    pub(super) fn retained_record(&self, key: &Address) -> Option<Record> {
        self.address_run(key)?;
        self.factory
            .store
            .conversations
            .record(key)
            .cloned()
            .or_else(|| {
                let run = self.address_run(key)?;
                let stage = run.stages.get(key.stage)?;
                if key.path.len() != 1 || self.root_address(run, key.stage).as_ref() != Some(key) {
                    return None;
                }
                let entries = if stage.artifact.is_empty() {
                    vec![]
                } else {
                    vec![Entry {
                        role: "Saved stage artifact".into(),
                        text: public_text(&stage.artifact, 1800),
                    }]
                };
                Some(Record {
                    address: key.clone(),
                    name: format!("{} worker", stage.capability.label()),
                    assignment: String::new(),
                    entries,
                    status: stage.status.label().into(),
                })
            })
    }
    pub(super) fn previous_run_conversations(&mut self, ui: &mut egui::Ui, intent: &Intent) {
        let older: Vec<_> = self
            .factory
            .store
            .conversations
            .workers
            .iter()
            .filter(|w| {
                w.address.task == intent.id
                    && Some(&w.address.run) != intent.active_run_id.as_ref()
                    && self.address_run(&w.address).is_some()
            })
            .map(|w| (w.address.clone(), w.name.clone()))
            .collect();
        if !older.is_empty() {
            ui.collapsing("Previous run conversations", |ui| {
                for (k, name) in older {
                    if ui.button(format!("{name} · {}", k.label())).clicked() {
                        self.open_address(k);
                    }
                }
            });
        }
    }
    pub(super) fn stage_conversations(
        &mut self,
        ui: &mut egui::Ui,
        run: &FactoryRun,
        index: usize,
    ) {
        let root = self.root_address(run, index);
        let mut keys = root.clone().map_or_else(Vec::new, |k| self.addresses(k));
        if let Some(k) = root.as_ref()
            && !keys.contains(k)
        {
            keys.push(k.clone())
        }
        for record in &self.factory.store.conversations.workers {
            let k = &record.address;
            if k.task == run.intent_id && k.run == run.id && k.stage == index && !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        keys.sort_by(|a, b| (a.attempt, &a.path).cmp(&(b.attempt, &b.path)));
        for key in keys {
            if Some(&key) == root.as_ref() && self.owns_address(&key) {
                continue;
            } // The primary Inspect worker button already opens the current root.
            let label = if self.owns_address(&key) {
                format!(
                    "Chat with {}",
                    public_text(&self.agents.nodes[key.target()].name, 60)
                )
            } else {
                format!("View retained {}", key.target())
            };
            if ui
                .button(format!("{label} · attempt {}", key.attempt))
                .clicked()
            {
                self.open_address(key);
            }
        }
    }
}
