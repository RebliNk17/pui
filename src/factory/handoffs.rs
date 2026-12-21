//! Durable, one-shot milestones. A satisfied dependency is not launch authority:
//! only the controller can admit work, and admissions never survive a restart.
use super::{FactoryStore, intent::IntentStatus, orchestrator::FactoryRun, telemetry::AuditActor};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLink {
    pub source: String,
    pub milestone: TaskState,
    #[serde(default)]
    pub met: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Draft,
    Queued,
    Running,
    NeedsHuman,
    Interrupted,
    Blocked,
    Failed,
    Shipped,
    Cancelled,
}
pub const MILESTONES: [TaskState; 7] = [
    TaskState::Shipped,
    TaskState::NeedsHuman,
    TaskState::Running,
    TaskState::Interrupted,
    TaskState::Blocked,
    TaskState::Failed,
    TaskState::Cancelled,
];
impl TaskState {
    pub fn of(status: IntentStatus, run: Option<&FactoryRun>) -> Self {
        match status {
            IntentStatus::Draft => Self::Draft,
            IntentStatus::Queued => Self::Queued,
            IntentStatus::Running => Self::Running,
            IntentStatus::NeedsHuman => Self::NeedsHuman,
            IntentStatus::Shipped => Self::Shipped,
            IntentStatus::Cancelled => Self::Cancelled,
            IntentStatus::Failed
                if run.is_some_and(|r| {
                    r.review_checkpoint
                        .as_ref()
                        .is_some_and(|cp| cp.interrupted)
                }) =>
            {
                Self::Interrupted
            }
            IntentStatus::Failed if run.is_some_and(|r| r.review_required) => Self::Blocked,
            IntentStatus::Failed => Self::Failed,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Queued => "Queued",
            Self::Running => "In progress",
            Self::NeedsHuman => "Needs approval",
            Self::Interrupted => "Interrupted",
            Self::Blocked => "Review needed",
            Self::Failed => "Failed",
            Self::Shipped => "Shipped",
            Self::Cancelled => "Stopped",
        }
    }
}
impl From<IntentStatus> for TaskState {
    fn from(value: IntentStatus) -> Self {
        Self::of(value, None)
    }
}

impl FactoryStore {
    pub fn validate_task_link(
        &self,
        source: &str,
        target: &str,
        milestone: TaskState,
    ) -> Result<(), String> {
        if source == target {
            return Err("A task cannot wait for itself.".into());
        }
        if !MILESTONES.contains(&milestone) {
            return Err("Choose a run milestone.".into());
        }
        if !self.intents.iter().any(|t| t.id == source) {
            return Err("The source task no longer exists.".into());
        }
        let task = self
            .intents
            .iter()
            .find(|t| t.id == target)
            .ok_or("The receiving task no longer exists.")?;
        if !matches!(task.status, IntentStatus::Draft | IntentStatus::Queued)
            || task.active_run_id.is_some()
        {
            return Err("Only a task that has not started can gain prerequisites.".into());
        }
        if task
            .prerequisites
            .iter()
            .any(|l| l.source == source && l.milestone == milestone)
        {
            return Err("This task connection already exists.".into());
        }
        let by_id: HashMap<_, _> = self.intents.iter().map(|t| (t.id.as_str(), t)).collect();
        let mut pending = vec![source];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if id == target {
                return Err("This connection would create a task cycle.".into());
            }
            if seen.insert(id)
                && let Some(t) = by_id.get(id)
            {
                pending.extend(t.prerequisites.iter().map(|l| l.source.as_str()));
            }
        }
        Ok(())
    }
    pub fn connect_tasks(
        &mut self,
        source: &str,
        target: &str,
        milestone: TaskState,
        auto: bool,
    ) -> Result<(), String> {
        self.validate_task_link(source, target, milestone)?;
        let src = self.intents.iter().find(|t| t.id == source).unwrap();
        let run = self
            .runs
            .iter()
            .find(|r| Some(&r.id) == src.active_run_id.as_ref() && r.intent_id == src.id);
        let met = TaskState::of(src.status, run) == milestone;
        let target_task = self.intents.iter_mut().find(|t| t.id == target).unwrap();
        target_task.prerequisites.push(TaskLink {
            source: source.into(),
            milestone,
            met,
        });
        target_task.auto_handoff = auto;
        target_task.status = if auto {
            IntentStatus::Queued
        } else {
            IntentStatus::Draft
        };
        self.record_audit(
            AuditActor::Human,
            "task_link_created",
            format!(
                "Wait for {source} to reach {} ({}, {}).",
                milestone.label(),
                if met { "already met" } else { "pending" },
                if auto { "auto-start" } else { "manual start" }
            ),
            None,
            Some(target.into()),
            None,
        );
        Ok(())
    }
    pub fn unlink_tasks(
        &mut self,
        source: &str,
        target: &str,
        milestone: TaskState,
    ) -> Result<(), String> {
        let task = self
            .intents
            .iter_mut()
            .find(|t| t.id == target)
            .ok_or("The receiving task no longer exists.")?;
        if !matches!(task.status, IntentStatus::Draft | IntentStatus::Queued)
            || task.active_run_id.is_some()
        {
            return Err("The receiving task has already started.".into());
        }
        let pos = task
            .prerequisites
            .iter()
            .position(|l| l.source == source && l.milestone == milestone)
            .ok_or("The connection no longer exists.")?;
        task.prerequisites.remove(pos);
        task.auto_handoff = false;
        task.status = IntentStatus::Draft;
        self.record_audit(
            AuditActor::Human,
            "task_link_removed",
            format!(
                "Removed prerequisite {source}: {}; manual start required.",
                milestone.label()
            ),
            None,
            Some(target.into()),
            None,
        );
        Ok(())
    }
    /// Latch only the currently observed milestone; do not infer old transitions from
    /// timestamps or run history. An already latched prerequisite is never fired twice.
    pub fn latch_task_links(&mut self) {
        if !self
            .intents
            .iter()
            .any(|t| t.prerequisites.iter().any(|l| !l.met))
        {
            return;
        }
        let runs: HashMap<_, _> = self.runs.iter().map(|r| (r.id.as_str(), r)).collect();
        let statuses: HashMap<_, _> = self
            .intents
            .iter()
            .map(|t| {
                (
                    t.id.clone(),
                    TaskState::of(
                        t.status,
                        t.active_run_id
                            .as_deref()
                            .and_then(|id| runs.get(id).copied())
                            .filter(|r| r.intent_id == t.id),
                    ),
                )
            })
            .collect();
        let mut events = Vec::new();
        for t in &mut self.intents {
            for l in &mut t.prerequisites {
                if !l.met && statuses.get(&l.source) == Some(&l.milestone) {
                    l.met = true;
                    events.push((
                        t.id.clone(),
                        format!(
                            "Prerequisite met: {} reached {}.",
                            l.source,
                            l.milestone.label()
                        ),
                    ));
                }
            }
        }
        for (id, msg) in events {
            self.record_audit(
                AuditActor::System,
                "task_link_met",
                msg,
                None,
                Some(id),
                None,
            )
        }
    }
}
