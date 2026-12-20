//! Software Factory application controller — owns durable store, live runner channels,
//! UI tab/selection state, and integration with Pui's sidebar, navigation, and Pi RPC workers.
use super::*;
use crate::factory::{
    FactoryStore,
    assurance::{CheckEvidence, DiffSummary, SecurityFinding},
    context,
    intent::{
        AcceptanceCriterion, AutonomyMode, Capability, Intent, IntentStatus, RiskTier,
        TriggerSource,
    },
    orchestrator::RunStatus,
    telemetry::AuditActor,
};
use std::{collections::HashMap, path::Path};

mod runner;
mod ui;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::app) enum FactoryTab {
    #[default]
    Floor,
    Queue,
    Context,
    Governance,
    Observability,
}

impl FactoryTab {
    pub const ALL: [Self; 5] = [
        Self::Floor,
        Self::Queue,
        Self::Context,
        Self::Governance,
        Self::Observability,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Floor => "Factory floor",
            Self::Queue => "Intent queue",
            Self::Context => "Context & capabilities",
            Self::Governance => "Governance & assurance",
            Self::Observability => "Observability & audit",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum QueueFilter {
    #[default]
    All,
    NeedsHuman,
    Running,
    Queued,
    Shipped,
    Failed,
}

impl QueueFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::NeedsHuman,
        Self::Running,
        Self::Queued,
        Self::Shipped,
        Self::Failed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::NeedsHuman => "Needs human",
            Self::Running => "Running",
            Self::Queued => "Queued",
            Self::Shipped => "Shipped",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct IntentDraft {
    pub open: bool,
    pub raw_intake: String,
    pub refining_agent: Option<String>,
    pub source_session: Option<PathBuf>,
    pub target_repo: Option<PathBuf>,
    pub archive_source_session: bool,
    pub title: String,
    pub objective: String,
    pub constraints: String,
    pub non_goals: String,
    pub criteria_lines: String,
    pub checks_lines: String,
    pub holdout_lines: String,
    pub blueprint_id: String,
    pub risk_tier: RiskTier,
    pub autonomy: AutonomyMode,
    pub trigger_ticket: String,
    pub budget_usd: String,
    pub max_repairs: u8,
    pub open_pr: bool,
    pub enable_autofix: bool,
    pub operate_command: String,
    pub error: Option<String>,
}

impl IntentDraft {
    pub fn reset(
        &mut self,
        default_autonomy: AutonomyMode,
        default_budget: f64,
        default_checks: &[String],
    ) {
        *self = Self {
            open: true,
            blueprint_id: "feature-delivery".into(),
            risk_tier: RiskTier::Medium,
            autonomy: default_autonomy,
            budget_usd: format!("{default_budget:.2}"),
            max_repairs: 2,
            open_pr: true,
            enable_autofix: false,
            checks_lines: default_checks.join("\n"),
            ..Default::default()
        };
    }

    pub fn apply_structured(
        &mut self,
        s: crate::factory::intent::StructuredIntent,
        valid_blueprints: &[crate::factory::intent::Blueprint],
    ) {
        if !s.title.trim().is_empty() {
            self.title = s.title.trim().to_owned();
        }
        if !s.objective.trim().is_empty() {
            self.objective = s.objective.trim().to_owned();
        }
        if !s.constraints.trim().is_empty() {
            self.constraints = s.constraints.trim().to_owned();
        }
        if !s.non_goals.trim().is_empty() {
            self.non_goals = s.non_goals.trim().to_owned();
        }
        if let Some(bp_id) = s.blueprint_id.as_deref()
            && let Some(bp) = valid_blueprints.iter().find(|b| b.id == bp_id)
        {
            self.blueprint_id = bp.id.clone();
            self.risk_tier = bp.default_risk;
            self.autonomy = bp.default_autonomy;
        }
        if let Some(risk) = s.risk_tier {
            self.risk_tier = risk;
        }
        if let Some(ticket) = s.trigger_ticket.filter(|t| !t.trim().is_empty()) {
            self.trigger_ticket = ticket.trim().to_owned();
        }
        if !s.acceptance_criteria.is_empty() {
            self.criteria_lines = s
                .acceptance_criteria
                .into_iter()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
        if !s.frozen_checks.is_empty() {
            self.checks_lines = s
                .frozen_checks
                .into_iter()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
        if !s.holdout_scenarios.is_empty() {
            self.holdout_lines = s
                .holdout_scenarios
                .into_iter()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
        self.error = None;
    }
}

#[derive(Default)]
pub(in crate::app) struct AdrDraft {
    pub title: String,
    pub rationale: String,
}

#[derive(Default)]
pub(in crate::app) struct ServiceDraft {
    pub name: String,
    pub owner: String,
    pub path_prefix: String,
    pub runbook: String,
}

#[derive(Default)]
pub(in crate::app) struct BlueprintDraft {
    pub open: bool,
    pub editing_id: Option<String>,
    pub name: String,
    pub description: String,
    pub capabilities: Vec<Capability>,
    pub default_risk: RiskTier,
    pub default_autonomy: AutonomyMode,
    pub default_checks_lines: String,
    pub error: Option<String>,
}

impl BlueprintDraft {
    pub fn new_blank(&mut self, default_autonomy: AutonomyMode) {
        *self = Self {
            open: true,
            editing_id: None,
            capabilities: vec![
                Capability::Understand,
                Capability::Build,
                Capability::Evaluate,
                Capability::Secure,
                Capability::Release,
            ],
            default_risk: RiskTier::Medium,
            default_autonomy,
            ..Default::default()
        };
    }

    pub fn load_existing(&mut self, bp: &crate::factory::intent::Blueprint, duplicate: bool) {
        *self = Self {
            open: true,
            editing_id: (!duplicate && !bp.builtin).then(|| bp.id.clone()),
            name: if duplicate {
                format!("{} (Copy)", bp.name)
            } else {
                bp.name.clone()
            },
            description: bp.description.clone(),
            capabilities: bp.capabilities.clone(),
            default_risk: bp.default_risk,
            default_autonomy: bp.default_autonomy,
            default_checks_lines: bp.default_checks.join("\n"),
            error: None,
        };
    }
}

pub(in crate::app) enum HostJobResult {
    WorktreeReady {
        run_id: String,
        result: Result<(PathBuf, String), String>,
    },
    ChecksDone {
        run_id: String,
        stage_idx: usize,
        checks: Vec<CheckEvidence>,
        diff: DiffSummary,
        findings: Vec<SecurityFinding>,
    },
    ReleaseDone {
        run_id: String,
        stage_idx: usize,
        result: Result<(String, Option<String>), String>,
    },
    OperateDone {
        run_id: String,
        stage_idx: usize,
        evidence: CheckEvidence,
    },
    JiraPollDone {
        cwd: PathBuf,
        result: Result<Vec<(crate::jira::Ticket, crate::jira::Status)>, String>,
    },
}

pub(in crate::app) struct Factory {
    pub open: bool,
    pub tab: FactoryTab,
    pub floor_kanban: bool,
    pub filter: QueueFilter,
    pub search: String,
    pub selected_run: Option<String>,
    pub selected_capability: Capability,
    pub store: FactoryStore,
    pub store_dir: Option<PathBuf>,
    pub draft: IntentDraft,
    pub blueprint_draft: BlueprintDraft,
    pub adr_draft: AdrDraft,
    pub service_draft: ServiceDraft,
    pub new_protected_glob: String,
    pub new_trigger_filter: String,
    pub new_trigger_blueprint: String,
    pub gate_note_inputs: HashMap<String, String>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub audit_filter: String,
    pub exported_report_path: Option<PathBuf>,
    pub host_rx: Vec<Receiver<HostJobResult>>,
    pub pending_host_runs: std::collections::BTreeSet<String>,
    pub jira_poll_in_flight: bool,
    pub last_jira_poll: Option<std::time::Instant>,
    pub jira_board_tickets: Vec<(crate::jira::Ticket, crate::jira::Status)>,
    pub jira_board_error: Option<String>,
}

impl Default for Factory {
    fn default() -> Self {
        Self {
            open: false,
            tab: FactoryTab::Floor,
            floor_kanban: true,
            filter: QueueFilter::All,
            search: String::new(),
            selected_run: None,
            selected_capability: Capability::Understand,
            store: FactoryStore::default(),
            store_dir: None,
            draft: IntentDraft::default(),
            blueprint_draft: BlueprintDraft::default(),
            adr_draft: AdrDraft::default(),
            service_draft: ServiceDraft::default(),
            new_protected_glob: String::new(),
            new_trigger_filter: String::new(),
            new_trigger_blueprint: "bug-incident".into(),
            gate_note_inputs: HashMap::new(),
            notice: None,
            error: None,
            audit_filter: String::new(),
            exported_report_path: None,
            host_rx: Vec::new(),
            pending_host_runs: std::collections::BTreeSet::new(),
            jira_poll_in_flight: false,
            last_jira_poll: None,
            jira_board_tickets: Vec::new(),
            jira_board_error: None,
        }
    }
}

impl Factory {
    pub fn load(demo: bool, cwd: &Path) -> Self {
        let mut this = Self::default();
        if demo || cfg!(test) {
            if demo {
                this.store = FactoryStore::demo(cwd.to_path_buf());
                this.selected_run = this.store.runs.first().map(|r| r.id.clone());
            }
            return this;
        }
        if let Some(dir) = crate::factory::default_store_dir() {
            this.store = FactoryStore::load_from(&dir);
            this.store_dir = Some(dir);
            this.selected_run = this.store.runs.last().map(|r| r.id.clone());
        }
        this
    }

    pub fn persist(&mut self) {
        if let Some(dir) = &self.store_dir
            && let Err(err) = self.store.save_to(dir)
        {
            self.error = Some(err);
        }
    }

    pub fn needs_human_count(&self) -> usize {
        self.store
            .runs
            .iter()
            .filter(|r| r.status == RunStatus::NeedsHuman)
            .count()
    }

    pub fn active_lanes_count(&self) -> usize {
        self.store
            .runs
            .iter()
            .filter(|r| r.status == RunStatus::Running)
            .count()
    }
}

impl Pui {
    pub(super) fn open_factory(&mut self) {
        self.settings_open = false;
        self.search_open = false;
        self.kanban.open = false;
        self.automation.open = false;
        self.tasks.open = false;
        self.files.close();
        self.inspector_panel = false;
        self.background_tasks.open = false;
        self.pr_pane.close();
        self.factory.open = true;
        // Ensure repo context entry exists for current workspace (non-mutating on disk).
        let cwd = self.prefs.cwd.clone();
        if !self.demo && self.factory.store.context_for(&cwd).is_none() && cwd.is_dir() {
            let (arch, checks) = context::scan_repository(&cwd);
            let now = crate::factory::now_secs();
            let pack = self.factory.store.context_for_mut(&cwd);
            pack.architecture = arch;
            pack.default_checks = checks;
            pack.last_scanned_at = Some(now);
            let _ = pack.load_from_repo(&cwd);
            let _ = self.factory.store.load_blueprints_from_repo(&cwd);
            self.factory.persist();
        }
        if !self.demo
            && self.factory.jira_board_tickets.is_empty()
            && !self.factory.jira_poll_in_flight
        {
            self.trigger_jira_poll_now();
        }
    }

    /// Extracts real conversation context from a sidebar session (live or saved `.jsonl`)
    /// and opens Software Factory → Intent Studio pre-populated so the user can review,
    /// structure with AI, and optionally archive the original session when submitted.
    pub(in crate::app) fn send_session_to_factory(
        &mut self,
        title: String,
        cwd: PathBuf,
        path: Option<PathBuf>,
        agent_id: Option<String>,
    ) {
        let target_repo = if cwd.is_dir() {
            cwd
        } else {
            self.prefs.cwd.clone()
        };
        if !self.demo
            && self.factory.store.context_for(&target_repo).is_none()
            && target_repo.is_dir()
        {
            let (arch, checks) = context::scan_repository(&target_repo);
            let now = crate::factory::now_secs();
            let pack = self.factory.store.context_for_mut(&target_repo);
            pack.architecture = arch;
            pack.default_checks = checks;
            pack.last_scanned_at = Some(now);
            let _ = pack.load_from_repo(&target_repo);
        }

        // Gather messages from live active/parked state first, else read from `.jsonl` on disk.
        let live_messages: Option<Vec<(String, String)>> = agent_id
            .as_deref()
            .and_then(|aid| {
                if aid == self.agents.active {
                    Some(&self.state.messages)
                } else {
                    self.agents.parked.get(aid).map(|c| &c.state.messages)
                }
            })
            .or_else(|| {
                let p = path.as_deref()?;
                if self
                    .state
                    .session_file
                    .as_deref()
                    .is_some_and(|sf| sidebar_tree::same_path(Path::new(sf), p))
                {
                    Some(&self.state.messages)
                } else {
                    self.agents
                        .parked
                        .values()
                        .find(|c| {
                            c.state
                                .session_file
                                .as_deref()
                                .is_some_and(|sf| sidebar_tree::same_path(Path::new(sf), p))
                        })
                        .map(|c| &c.state.messages)
                }
            })
            .filter(|msgs| !msgs.is_empty())
            .map(|msgs| {
                msgs.iter()
                    .filter(|m| {
                        matches!(m.role.as_str(), "user" | "assistant") && !m.text.trim().is_empty()
                    })
                    .map(|m| (m.role.clone(), m.text.clone()))
                    .collect()
            });

        let messages = live_messages.unwrap_or_else(|| {
            path.as_deref()
                .map(extract_session_excerpt_from_jsonl)
                .unwrap_or_default()
        });

        let (objective, intake) = summarize_session_for_factory(&title, &messages);
        let default_autonomy = self.factory.store.policy.default_autonomy;
        let default_budget = self.factory.store.policy.default_run_budget_usd;
        let default_checks = self
            .factory
            .store
            .context_for(&target_repo)
            .map(|c| c.default_checks.clone())
            .unwrap_or_default();

        self.factory
            .draft
            .reset(default_autonomy, default_budget, &default_checks);
        self.factory.draft.title = title.trim().to_owned();
        self.factory.draft.objective = objective;
        self.factory.draft.raw_intake = intake;
        self.factory.draft.source_session = path.clone();
        self.factory.draft.target_repo = Some(target_repo);
        self.factory.draft.archive_source_session = path.is_some();

        self.open_factory();
        self.factory.tab = FactoryTab::Queue;
        self.factory.notice = Some(
            "Session loaded into Intent Studio — click \"✦ Structure with AI\" to expand criteria/checks or launch directly."
                .into(),
        );
    }

    /// Creates and optionally launches a new Executable Intent from the Intent Studio form.
    pub(in crate::app) fn submit_factory_intent(
        &mut self,
        launch_now: bool,
    ) -> Result<String, String> {
        let now = crate::factory::now_secs();
        let cwd = self
            .factory
            .draft
            .target_repo
            .clone()
            .unwrap_or_else(|| self.prefs.cwd.clone());
        let blueprint_id = if self.factory.draft.blueprint_id.is_empty() {
            "feature-delivery".to_owned()
        } else {
            self.factory.draft.blueprint_id.clone()
        };
        let mut intent = Intent::new(
            self.factory.draft.title.trim(),
            self.factory.draft.objective.trim(),
            cwd,
            blueprint_id,
            now,
        );
        intent.constraints = self.factory.draft.constraints.trim().to_owned();
        intent.non_goals = self.factory.draft.non_goals.trim().to_owned();
        intent.risk_tier = self.factory.draft.risk_tier;
        intent.autonomy = self.factory.draft.autonomy;
        intent.max_repairs = self.factory.draft.max_repairs;
        intent.open_pr_on_release = self.factory.draft.open_pr;
        intent.enable_pr_autofix = self.factory.draft.enable_autofix;
        if !self.factory.draft.operate_command.trim().is_empty() {
            intent.operate_command = Some(self.factory.draft.operate_command.trim().to_owned());
        }
        if !self.factory.draft.trigger_ticket.trim().is_empty() {
            intent.trigger =
                TriggerSource::Ticket(self.factory.draft.trigger_ticket.trim().to_owned());
        }
        if let Ok(b) = self.factory.draft.budget_usd.trim().parse::<f64>() {
            intent.budget_usd = b;
        }
        let mut idx = 1usize;
        for line in self.factory.draft.criteria_lines.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                intent.acceptance_criteria.push(AcceptanceCriterion::new(
                    format!("AC-{idx}"),
                    trimmed,
                    None,
                ));
                idx += 1;
            }
        }
        for line in self.factory.draft.checks_lines.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                intent.acceptance_criteria.push(AcceptanceCriterion::new(
                    format!("CHK-{idx}"),
                    format!("Executable check: {trimmed}"),
                    Some(trimmed.to_owned()),
                ));
                idx += 1;
            }
        }
        for line in self.factory.draft.holdout_lines.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                let mut c = AcceptanceCriterion::new(format!("HOLD-{idx}"), trimmed, None);
                c.holdout = true;
                intent.acceptance_criteria.push(c);
                idx += 1;
            }
        }
        intent.validate()?;
        intent.status = IntentStatus::Queued;
        let id = intent.id.clone();
        let title = intent.title.clone();
        self.factory.store.intents.insert(0, intent);
        self.factory.store.record_audit(
            AuditActor::Human,
            "intent_created",
            format!("Queued executable intent \"{title}\""),
            None,
            Some(id.clone()),
            None,
        );
        let source_to_archive = self
            .factory
            .draft
            .archive_source_session
            .then(|| self.factory.draft.source_session.clone())
            .flatten();
        self.factory.draft.open = false;
        self.factory.draft.error = None;
        self.factory.draft.source_session = None;
        self.factory.draft.target_repo = None;
        self.factory.draft.archive_source_session = false;
        if let Some(session_path) = source_to_archive {
            let key = self.chat_prefs_path(&session_path);
            let meta = self.prefs.chats.entry(key).or_default();
            meta.archived = true;
            meta.pinned = false;
        }
        if launch_now {
            self.start_factory_run_for_intent(&id);
        }
        self.factory.persist();
        Ok(id)
    }
}

fn extract_session_excerpt_from_jsonl(path: &Path) -> Vec<(String, String)> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut reader = std::io::BufReader::new(file);
    let mut line = String::new();
    let mut out = Vec::new();
    while std::io::BufRead::read_line(&mut reader, &mut line).unwrap_or(0) > 0 {
        let trimmed = line.trim();
        if trimmed.starts_with('{')
            && let Ok(val) = serde_json::from_str::<Value>(trimmed)
        {
            let msg = val.get("message").unwrap_or(&val);
            let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("");
            if matches!(role, "user" | "assistant") {
                let text = extract_message_text(msg);
                if !text.trim().is_empty() {
                    out.push((role.to_owned(), text));
                }
            }
        }
        line.clear();
        if out.len() >= 120 {
            break;
        }
    }
    out
}

fn extract_message_text(msg: &Value) -> String {
    if let Some(s) = msg.get("text").and_then(|t| t.as_str()) {
        return s.to_owned();
    }
    if let Some(s) = msg.get("content").and_then(|c| c.as_str()) {
        return s.to_owned();
    }
    if let Some(arr) = msg.get("content").and_then(|c| c.as_array()) {
        let mut parts = Vec::new();
        for item in arr {
            if item.get("type").and_then(|t| t.as_str()) == Some("text")
                && let Some(t) = item.get("text").and_then(|t| t.as_str())
            {
                parts.push(t);
            }
        }
        return parts.join("\n");
    }
    String::new()
}

fn summarize_session_for_factory(title: &str, messages: &[(String, String)]) -> (String, String) {
    if messages.is_empty() {
        return (
            title.trim().to_owned(),
            format!(
                "Promote session \"{}\" into a Software Factory intent.",
                title.trim()
            ),
        );
    }
    let user_prompts: Vec<&str> = messages
        .iter()
        .filter(|(r, _)| r == "user")
        .map(|(_, t)| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    let latest_assistant = messages
        .iter()
        .rev()
        .find(|(r, _)| r == "assistant")
        .map(|(_, t)| t.trim())
        .filter(|t| !t.is_empty());

    let mut objective = String::new();
    if let Some(first_user) = user_prompts.first() {
        objective.push_str(&crate::factory::context::truncate_utf8(first_user, 700));
    } else {
        objective.push_str(title.trim());
    }
    if user_prompts.len() > 1
        && let Some(last_user) = user_prompts.last()
    {
        objective.push_str("\n\nLatest request:\n");
        objective.push_str(&crate::factory::context::truncate_utf8(last_user, 450));
    }

    let mut intake = format!("Promoted from chat session: \"{}\"\n", title.trim());
    if !user_prompts.is_empty() {
        intake.push_str("\nUser prompts:\n");
        for p in user_prompts.iter().take(4) {
            intake.push_str(&format!(
                "- {}\n",
                crate::factory::context::truncate_utf8(p, 400)
            ));
        }
    }
    if let Some(reply) = latest_assistant {
        intake.push_str("\nLatest assistant context:\n");
        intake.push_str(&crate::factory::context::truncate_utf8(reply, 900));
    }
    (objective, intake)
}
