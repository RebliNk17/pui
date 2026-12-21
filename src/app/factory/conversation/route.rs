//! A live exchange uses a one-time rendezvous with the exact connected Pi worker.
//! The prompt RPC contains ONLY a nonce, never the user's text. No wake/reconnect.
use super::*;
const COMMAND: &str = "pui-factory-question-v1";
const TIMEOUT: Duration = Duration::from_secs(65);
impl Pui {
    pub(super) fn eligible_question_model(&self, key: &Address) -> Result<String, String> {
        if self.demo
            || self.factory.storage_blocked().is_some()
            || self.agents.exiting
            || !self.owns_address(key)
        {
            return Err("No live owned worker for this attempt.".into());
        }
        let run = self.address_run(key).ok_or("Source run unavailable.")?;
        let task = self
            .factory
            .store
            .intents
            .iter()
            .find(|i| i.id == key.task)
            .ok_or("Source task unavailable.")?;
        let stage = &run.stages[key.stage];
        if task.active_run_id.as_ref() != Some(&key.run)
            || task.status != IntentStatus::Running
            || run.status != RunStatus::Running
            || run.current_stage_idx != key.stage
            || stage.status != StageStatus::Running
            || self.factory.pending_host_runs.contains(&run.id)
            || run.pending_gate.is_some()
        {
            return Err("This is not the active worker attempt. Nothing will be restarted.".into());
        }
        if run.total_cost_usd >= task.budget_usd {
            return Err("Task budget is exhausted.".into());
        }
        let context = self
            .agents
            .factory_runs
            .get(&key.run)
            .ok_or("No live launch authority for this run.")?;
        let mode = self.factory_permission(context)?;
        if self.agents.nodes[&key.path[0]].parent.as_ref() != Some(&context.source)
            || self.agents.permission_changes.contains_key(&context.source)
        {
            return Err("The originating chat changed.".into());
        }
        for id in &key.path {
            let n = &self.agents.nodes[id];
            if n.stopped
                || n.settled
                || n.failure.is_some()
                || n.launch.is_none()
                || n.result.is_some()
                || self.agents.idle.dormant.contains(id)
                || self.agents.permission_changes.contains_key(id)
                || self.agent_settings(id).permission.rank() > mode.rank()
            {
                return Err("The target or its owner stopped, finished, or changed access.".into());
            }
            let (s, connected, client) =
                self.chat_state(id).ok_or("Worker state is unavailable.")?;
            if !connected || !client || s.error.is_some() || !s.dialogs.is_empty() || s.compacting {
                return Err(
                    "Worker is unavailable or waiting for input. Chat cannot answer approvals."
                        .into(),
                );
            }
        }
        if key.target() == self.agents.active && self.resource_reload.pending()
            || self
                .agents
                .parked
                .get(key.target())
                .is_some_and(|c| c.pending.is_some())
        {
            return Err("Worker resources or session are changing.".into());
        }
        let (s, _, _) = self
            .chat_state(key.target())
            .ok_or("Worker is disconnected.")?;
        if !s.commands.iter().any(|c| c.name == COMMAND) {
            return Err("This Pi worker has not advertised the isolated question adapter.".into());
        }
        let model = format!("{}/{}", s.provider, s.model);
        let node = &self.agents.nodes[key.target()];
        let launch = node.launch.as_ref().ok_or("Worker has not started.")?;
        if s.model.is_empty()
            || s.provider.is_empty()
            || !launch
                .args
                .windows(2)
                .any(|w| w[0] == "--model" && (w[1] == model))
        {
            return Err("The worker’s selected model is unavailable or changed.".into());
        }
        Ok(model)
    }
    pub(super) fn ask_address(&mut self, key: Address, question: &str, workspace: bool) {
        let mut turn = Turn::new(&public_text(question, 2000), workspace, Some(key.clone()));
        turn.tasks.push(key.task.clone());
        let scoped = self
            .agents
            .factory_runs
            .get(&key.run)
            .is_some_and(|c| c.source == self.agents.active);
        let eligible = if scoped {
            self.eligible_question_model(&key)
        } else {
            Err("Only the originating local chat may contact this live attempt.".into())
        };
        let model = match eligible {
            Ok(m) => m,
            Err(reason) => {
                let record = self
                    .public_record(&key)
                    .or_else(|| self.retained_record(&key));
                let excerpt = record.as_ref().and_then(|r| {
                    r.entries
                        .iter()
                        .rev()
                        .find(|e| e.role == "Worker" || e.role == "Saved stage artifact")
                });
                turn.answer = match excerpt {
                    Some(e) => format!(
                        "{reason} Last recorded {} (not a new answer):\n{}",
                        e.role.to_lowercase(),
                        e.text
                    ),
                    None => format!("{reason} No retained response. Nothing was sent."),
                };
                turn.source = "Saved record only · no provider contacted".into();
                self.store_turn(turn);
                return;
            }
        };
        if question.trim().is_empty()
            || question.chars().count() > 2000
            || turn.question != question.trim()
        {
            turn.answer="Question not sent: use at most 2,000 characters and omit credentials or control characters.".into();
            self.store_turn(turn);
            return;
        }
        if self.factory.conversation.pending.len() >= 8
            || self
                .factory
                .conversation
                .pending
                .values()
                .any(|p| p.key == key)
        {
            turn.answer = "Another question is in flight. Nothing else was sent.".into();
            self.store_turn(turn);
            return;
        }
        let nonce = uuid::Uuid::new_v4().to_string();
        let target = key.target();
        let rpc = json!({"type":"prompt","message":format!("/{COMMAND} {nonce}")});
        let client = if target == self.agents.active {
            self.client.as_mut()
        } else {
            self.agents
                .parked
                .get_mut(target)
                .and_then(|c| c.client.as_mut())
        };
        turn.source = format!("Factory → {} · {model}", key.label());
        match client
            .ok_or_else(|| "Worker disconnected.".to_owned())
            .and_then(|c| c.send(rpc))
        {
            Ok(()) => {
                turn.answer =
                    "Delivery requested; no provider answer recorded. Never automatically retried."
                        .into();
                self.factory.conversation.pending.insert(
                    nonce,
                    Pending {
                        key: key.clone(),
                        turn: turn.id.clone(),
                        model,
                        started: Instant::now(),
                        claimed: false,
                    },
                );
            }
            Err(_) => {
                turn.answer = "Delivery failed. No answer recorded; nothing retried.".into();
            }
        }
        self.store_turn(turn);
    }
    pub(super) fn store_turn(&mut self, turn: Turn) {
        self.factory.store.conversations.push(turn);
        self.factory.persist();
    }
    fn update_question(&mut self, p: &Pending, answer: String) {
        if let Some(t) = self
            .factory
            .store
            .conversations
            .turns
            .iter_mut()
            .find(|t| t.id == p.turn && t.address.as_ref() == Some(&p.key))
        {
            t.answer = answer;
            self.factory.persist();
        }
    }
    pub(super) fn expire_factory_questions(&mut self) {
        let stale: Vec<_> = self
            .factory
            .conversation
            .pending
            .iter()
            .filter(|(_, p)| {
                p.started.elapsed() >= TIMEOUT
                    || self.eligible_question_model(&p.key).as_deref() != Ok(p.model.as_str())
            })
            .map(|(k, _)| k.clone())
            .collect();
        for nonce in stale {
            if let Some(p) = self.factory.conversation.pending.remove(&nonce) {
                self.update_question(&p,"Delivery ended: worker no longer eligible or no answer before timeout. Nothing retried.".into())
            }
        }
    }
    pub(in crate::app) fn factory_conversation_rpc(&mut self, r: &Value) -> bool {
        if r["type"] != "extension_ui_request" {
            return false;
        }
        let claim = r["method"] == "input" && r["title"] == "Pui Factory question v1";
        let result = r["method"] == "setStatus" && r["statusKey"] == "pui-factory-answer-v1";
        if !claim && !result {
            return false;
        }
        let payload = if result {
            let text = protocol::string(r, "statusText");
            if text.len() > 40_000 {
                return true;
            }
            serde_json::from_str(text).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let nonce = if claim {
            protocol::string(r, "placeholder")
        } else {
            protocol::string(&payload, "nonce")
        };
        let allowed = self
            .factory
            .conversation
            .pending
            .get(nonce)
            .is_some_and(|p| {
                p.key.target() == self.agents.active
                    && p.started.elapsed() < TIMEOUT
                    && self.eligible_question_model(&p.key).as_deref() == Ok(p.model.as_str())
                    && p.claimed != claim
            });
        if claim {
            let data = if allowed {
                let p = &self.factory.conversation.pending[nonce];
                let turn = self
                    .factory
                    .store
                    .conversations
                    .turns
                    .iter()
                    .find(|t| t.id == p.turn && t.address.as_ref() == Some(&p.key));
                if let (Some(t), Some(record)) = (turn, self.public_record(&p.key)) {
                    let mut record_text = format!(
                        "{}\n{}\nObserved status: {}\n",
                        p.key.label(),
                        record.assignment,
                        record.status
                    );
                    for e in record.entries.iter().rev().take(12).rev() {
                        record_text.push_str(&format!("{}: {}\n", e.role, e.text));
                    }
                    for prior in self
                        .factory
                        .store
                        .conversations
                        .turns
                        .iter()
                        .rev()
                        .filter(|q| q.answered && q.address.as_ref() == Some(&p.key))
                        .take(3)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                    {
                        record_text.push_str(&format!(
                            "\nPrior isolated Q&A (not stage evidence)\nOperator: {}\nAnswer: {}\n",
                            public_text(&prior.question, 240),
                            public_text(&prior.answer, 400)
                        ));
                    }
                    let value = json!({"model":p.model,"question":t.question,"record":public_text(&record_text,8000)});
                    let p = self.factory.conversation.pending.get_mut(nonce).unwrap();
                    p.claimed = true;
                    if let Some(t) = self
                        .factory
                        .store
                        .conversations
                        .turns
                        .iter_mut()
                        .find(|t| t.id == p.turn)
                    {
                        t.answer="Sent to the live worker’s isolated Q&A. No answer recorded yet; never replayed.".into();
                    }
                    self.factory.persist();
                    if self.factory.storage_blocked().is_none() {
                        value
                    } else {
                        Value::Null
                    }
                } else {
                    Value::Null
                }
            } else {
                Value::Null
            };
            self.send(
                json!({"type":"extension_ui_response","id":r["id"],"value":data.to_string()}),
            );
        } else if allowed && let Some(p) = self.factory.conversation.pending.remove(nonce) {
            let text = protocol::string(&payload, "text").trim();
            let success = payload["model"].as_str() == Some(p.model.as_str())
                && payload["failed"] != true
                && !text.is_empty();
            if let Some(t) = self
                .factory
                .store
                .conversations
                .turns
                .iter_mut()
                .find(|t| t.id == p.turn && t.address.as_ref() == Some(&p.key))
            {
                t.answered = success;
            }
            let answer = if success {
                format!(
                    "{}{}",
                    public_text(text, 1800),
                    if payload["truncated"] == true {
                        " [provider limit]"
                    } else {
                        ""
                    }
                )
            } else {
                "The live question failed. No provider answer was recorded.".into()
            };
            self.factory.store.record_audit(
                AuditActor::System,
                if success {
                    "worker_question_answered"
                } else {
                    "worker_question_failed"
                },
                format!("Isolated Q&A · {} · not stage evidence", p.key.label()),
                Some(p.key.run.clone()),
                Some(p.key.task.clone()),
                None,
            );
            self.update_question(&p, answer);
        }
        true
    }
    pub(in crate::app::factory) fn factory_query(&mut self, input: &str) {
        let q = input.trim();
        if q.is_empty() {
            return;
        }
        let q = public_text(q, 2000);
        let lower = q.to_lowercase();
        let mut t = Turn::new(&q, true, None);
        let tokens: Vec<_> = lower
            .split(|c: char| !c.is_alphanumeric() && c != '-')
            .filter(|s| !s.is_empty())
            .collect();
        let has = |words: &[&str]| tokens.iter().any(|w| words.contains(w));
        let ids: Vec<_> = tokens
            .iter()
            .filter(|s| s.starts_with("intent-") || s.starts_with("sf-"))
            .collect();
        let mut tasks: Vec<_> = self
            .factory
            .store
            .intents
            .iter()
            .filter(|i| {
                ids.iter().any(|s| s.eq_ignore_ascii_case(&i.id))
                    || (!i.title.trim().is_empty() && lower.contains(&i.title.to_lowercase()))
            })
            .collect();
        if ids
            .iter()
            .any(|id| !tasks.iter().any(|i| id.eq_ignore_ascii_case(&i.id)))
        {
            t.answer = "Unknown task ID. Choose a task by its exact ID; nothing sent.".into();
        } else if lower.starts_with("create a task:")
            || lower.starts_with("draft a task:")
            || lower.starts_with("change:")
            || lower.starts_with("follow-up:")
        {
            let proposal = q.split_once(':').map_or("", |(_, s)| s.trim());
            if tasks.len() > 1 || proposal.is_empty() {
                t.answer =
                    "Describe one change and at most one source task. No brief changed.".into()
            } else {
                t.tasks = tasks.iter().map(|i| i.id.clone()).collect();
                t.repo = std::fs::canonicalize(
                    tasks
                        .first()
                        .map_or(self.prefs.cwd.as_path(), |i| i.repo.as_path()),
                )
                .ok();
                t.proposal = Some(proposal.to_owned());
                t.answer =
                    "Proposal ready for review. No approved brief changed and no task was queued."
                        .into()
            }
        } else if has(&["worker", "workers", "agent", "agents"]) {
            let all = has(&["all", "every"]) && has(&["active", "running"]);
            if tasks.is_empty() && all {
                tasks = self
                    .factory
                    .store
                    .intents
                    .iter()
                    .filter(|i| i.status == IntentStatus::Running)
                    .collect();
            }
            if all && tasks.is_empty() {
                t.answer = "No active worker. Nothing sent or restarted.".into();
            } else if tasks.is_empty() || (!all && tasks.len() != 1) {
                t.answer="Which task? Include one exact task ID or title, or ask all active workers for an update. Nothing sent.".into();
                t.tasks = tasks.iter().map(|i| i.id.clone()).collect();
            } else {
                let targets: Vec<_> = tasks
                    .iter()
                    .map(|i| {
                        let key = self
                            .factory
                            .store
                            .runs
                            .iter()
                            .find(|r| {
                                Some(&r.id) == i.active_run_id.as_ref() && r.intent_id == i.id
                            })
                            .and_then(|r| self.root_address(r, r.current_stage_idx));
                        (i.id.clone(), key)
                    })
                    .collect();
                for (id, key) in targets {
                    if let Some(key) = key {
                        self.ask_address(key, &q, true)
                    } else {
                        let mut t = Turn::new(&q, true, None);
                        t.tasks.push(id.clone());
                        t.answer = format!(
                            "No live worker for {id}. No worker was contacted or restarted."
                        );
                        self.store_turn(t)
                    }
                }
                return;
            }
        } else if has(&[
            "status",
            "summary",
            "progress",
            "blocked",
            "stuck",
            "waiting",
            "approval",
            "attention",
            "dependencies",
        ]) || !tasks.is_empty()
        {
            let attention = has(&[
                "blocked",
                "stuck",
                "waiting",
                "approval",
                "attention",
                "dependencies",
            ]);
            if tasks.is_empty() {
                tasks = self
                    .factory
                    .store
                    .intents
                    .iter()
                    .filter(|i| {
                        !attention
                            || matches!(i.status, IntentStatus::Failed | IntentStatus::NeedsHuman)
                            || i.waiting_on_tasks()
                    })
                    .collect()
            }
            t.tasks = tasks.iter().take(64).map(|i| i.id.clone()).collect();
            t.answer = tasks
                .iter()
                .take(64)
                .map(|i| {
                    let deps = i
                        .prerequisites
                        .iter()
                        .filter(|l| !l.met)
                        .map(|l| format!("{} → {}", l.source, l.milestone.label()))
                        .collect::<Vec<_>>();
                    let r =
                        self.factory.store.runs.iter().find(|r| {
                            Some(&r.id) == i.active_run_id.as_ref() && r.intent_id == i.id
                        });
                    format!(
                        "{} · {}: {}{}{}",
                        i.id,
                        public_text(&i.title, 100),
                        crate::factory::handoffs::TaskState::of(i.status, r).label(),
                        r.and_then(|r| r.current_capability())
                            .map_or(String::new(), |c| format!(" · {}", c.label())),
                        if deps.is_empty() {
                            String::new()
                        } else {
                            format!(" · waiting for {}", deps.join(", "))
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            if tasks.len() > 64 {
                t.answer.push_str("\n[More tasks omitted]")
            }
            if t.answer.is_empty() {
                t.answer = "No matching tasks in the workspace records.".into()
            }
        } else {
            t.answer="Ask for status or dependencies, ask a worker with its task ID, or write ‘Create a task: …’. Nothing sent.".into()
        }
        self.store_turn(t);
    }
}
