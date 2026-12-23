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

mod admission;
#[cfg(test)]
mod admission_tests;
mod conversation;
mod demo_desk;
mod inspector;
mod runner;
mod ui;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::app) enum FactoryTab {
    #[default]
    Floor,
    Queue,
    Context,
    Governance,
    Automation,
    Observability,
    DemoTools,
}

impl FactoryTab {
    pub(super) fn is_handbook(self) -> bool {
        !matches!(self, Self::Floor | Self::Queue)
    }
}

#[cfg(test)]
impl FactoryTab {
    pub const ALL: [Self; 7] = [
        Self::Floor,
        Self::Queue,
        Self::Context,
        Self::Governance,
        Self::Automation,
        Self::Observability,
        Self::DemoTools,
    ];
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
            Self::Queued => "Drafts & queued",
            Self::Shipped => "Shipped",
            Self::Failed => "Failed or cancelled",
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
    proposal_origin: Option<String>,
    follow_up_source: Option<String>,
    from_session: bool,
    pub attachments: Vec<crate::factory::attachments::Attachment>,
    attachment_intake: ui::attachments::IntakeState,
    pub design_rules: String,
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
    pub operate_command: String,
    pub error: Option<String>,
    intake_mode: ContextEditorMode,
    /// Past the first step: the drafted fields are shown.
    details: bool,
    /// Text the user had before AI filled the form, for one-step undo.
    before_ai: Option<Box<[String; 7]>>,
    /// Existing unstarted task this form replaces when submitted.
    editing: Option<String>,
    objective_mode: ContextEditorMode,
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
            checks_lines: default_checks.join("\n"),
            ..Default::default()
        };
    }

    fn text_fields(&mut self) -> [&mut String; 7] {
        [
            &mut self.title,
            &mut self.objective,
            &mut self.constraints,
            &mut self.non_goals,
            &mut self.criteria_lines,
            &mut self.checks_lines,
            &mut self.holdout_lines,
        ]
    }

    fn restore_text(&mut self, before: &[String; 7]) {
        for (field, old) in self.text_fields().into_iter().zip(before) {
            field.clone_from(old);
        }
    }

    /// Starting from notes alone uses them as written.
    pub(super) fn adopt_notes(&mut self) {
        let notes = self.raw_intake.trim();
        if self.objective.trim().is_empty() {
            self.objective = notes.to_owned();
        }
        if self.title.trim().is_empty() {
            let line = self
                .objective
                .lines()
                .map(|l| l.trim().trim_start_matches(['#', '-', '*', '>', ' ']))
                .find(|l| !l.is_empty())
                .unwrap_or_default()
                .replace(['*', '`'], "");
            self.title = crate::factory::context::truncate_utf8(&line, 80);
        }
    }

    pub(super) fn has_content(&self) -> bool {
        !self.attachments.is_empty()
            || [
                &self.raw_intake,
                &self.title,
                &self.objective,
                &self.constraints,
                &self.non_goals,
                &self.criteria_lines,
                &self.holdout_lines,
                &self.design_rules,
            ]
            .iter()
            .any(|text| !text.trim().is_empty())
    }

    /// Switching workflow swaps its default checks and keeps everything else.
    fn use_blueprint_checks(&mut self, all: &[crate::factory::intent::Blueprint], next: &str) {
        let of = |id: &str| {
            all.iter()
                .find(|b| b.id == id)
                .map(|b| b.default_checks.clone())
                .unwrap_or_default()
        };
        let old = of(&self.blueprint_id);
        let mut lines: Vec<String> = self
            .checks_lines
            .lines()
            .filter(|l| !old.iter().any(|o| o == l.trim()))
            .map(str::to_owned)
            .collect();
        for check in of(next) {
            if !lines.iter().any(|l| l.trim() == check) {
                lines.push(check);
            }
        }
        self.checks_lines = lines.join("\n");
    }

    /// Explicit ticket selection fills blank fields only; it neither refines nor starts work.
    fn fill_from_ticket(&mut self, ticket: &crate::jira::Ticket, details: &crate::jira::Status) {
        self.trigger_ticket.clone_from(&ticket.key);
        if self.title.trim().is_empty() {
            self.title = if details.summary.trim().is_empty() {
                ticket.key.clone()
            } else {
                format!("{}: {}", ticket.key, details.summary.trim())
            };
        }
        if self.objective.trim().is_empty() {
            self.objective = if details.description.trim().is_empty() {
                details.summary.trim().to_owned()
            } else {
                details.description.trim().to_owned()
            };
        }
    }

    pub fn apply_structured(
        &mut self,
        s: crate::factory::intent::StructuredIntent,
        valid_blueprints: &[crate::factory::intent::Blueprint],
    ) {
        let before = self.text_fields().map(|field| field.clone());
        self.before_ai = before
            .iter()
            .any(|text| !text.trim().is_empty())
            .then(|| Box::new(before));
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

type CandidateChecks = (Vec<CheckEvidence>, DiffSummary, Vec<SecurityFinding>);
#[derive(Clone)]
pub(in crate::app) struct FactoryReleasePlan {
    pub oid: String,
    pub message: String,
    pub target: Option<crate::workspace::push::Snapshot>,
}
pub(in crate::app) enum HostJobResult {
    RecheckReview {
        run_id: String,
        stage_idx: usize,
        checkpoint: Box<crate::factory::orchestrator::ReviewCheckpoint>,
        mode: runner::RecoveryMode,
        result: Result<crate::workspace::factory_candidate::Candidate, String>,
    },
    WorktreeReady {
        run_id: String,
        result: Result<crate::workspace::factory_candidate::Lane, String>,
    },
    CandidateReady {
        run_id: String,
        stage_idx: usize,
        result: Result<crate::workspace::factory_candidate::Candidate, String>,
    },
    ChecksDone {
        run_id: String,
        stage_idx: usize,
        manifest: Vec<(String, String)>,
        result: Result<CandidateChecks, String>,
    },
    ReviewChecked {
        run_id: String,
        stage_idx: usize,
        artifact: String,
        result: Result<(), String>,
    },
    ReleasePlanReady {
        run_id: String,
        stage_idx: usize,
        result: Result<FactoryReleasePlan, String>,
    },
    ReleaseDone {
        run_id: String,
        stage_idx: usize,
        result: Result<String, String>,
    },
    OperateDone {
        run_id: String,
        stage_idx: usize,
        evidence: CheckEvidence,
    },
    JiraPollDone {
        origin: Option<Box<agents::FactoryLaunchContext>>,
        cwd: PathBuf,
        result: Result<Vec<(crate::jira::Ticket, crate::jira::Status)>, String>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum ContextEditorMode {
    #[default]
    Visual,
    Split,
    Markdown,
    Preview,
}

impl ContextEditorMode {
    pub const ALL: [Self; 4] = [Self::Visual, Self::Markdown, Self::Split, Self::Preview];

    pub fn label(self) -> &'static str {
        match self {
            Self::Visual => "Edit",
            Self::Preview => "Preview",
            Self::Split => "Split",
            Self::Markdown => "Markdown",
        }
    }
}

pub(in crate::app) struct Factory {
    pub open: bool,
    /// Chat chosen to own new Factory work. In memory only; `None` means the open chat.
    pub launch_chat: Option<String>,
    /// Stops a run’s host command when the run is cancelled.
    host_cancel: std::collections::BTreeMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    queue_jira: bool,
    loaded_at: Option<std::time::Instant>,
    /// False when the saved records could not be read; saving would overwrite them.
    store_loaded: bool,
    pub tab: FactoryTab,
    pub floor_kanban: bool,
    desk: ui::desk::DeskState,
    handbook: ui::handbook::Handbook,
    pub arch_editor_mode: ContextEditorMode,
    pub policies_editor_mode: ContextEditorMode,
    pub filter: QueueFilter,
    pub search: String,
    pub selected_run: Option<String>,
    pub selected_capability: Capability,
    pub store: FactoryStore,
    pub store_dir: Option<PathBuf>,
    // Process-local authority: a queued intent cannot borrow the next foreground chat's permissions.
    pub(in crate::app) admissions: HashMap<String, agents::FactoryLaunchContext>,
    store_lock: Option<std::fs::File>,
    storage_error: Option<String>,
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
    // None identifies a Jira refresh; stage jobs keep their run identity even if
    // the sender exits without producing a result.
    host_rx: Vec<(Option<String>, Receiver<HostJobResult>)>,
    pub pending_host_runs: std::collections::BTreeSet<String>,
    // Only observations from the managed worker transport; never trust agent text as a usage receipt.
    review_transport_lost: std::collections::BTreeSet<String>,
    pub jira_poll_in_flight: bool,
    pub last_jira_poll: Option<std::time::Instant>,
    pub jira_board_tickets: Vec<(crate::jira::Ticket, crate::jira::Status)>,
    pub jira_board_error: Option<String>,
    /// Transient in-Factory worker inspector target (not persisted).
    pub inspector: Option<inspector::FactoryInspector>,
    conversation: conversation::ConversationUi,
}

impl Default for Factory {
    fn default() -> Self {
        Self {
            launch_chat: None,
            host_cancel: Default::default(),
            queue_jira: false,
            loaded_at: None,
            store_loaded: false,
            open: false,
            tab: FactoryTab::Floor,
            floor_kanban: true,
            desk: ui::desk::DeskState::default(),
            handbook: Default::default(),
            arch_editor_mode: ContextEditorMode::Visual,
            policies_editor_mode: ContextEditorMode::Visual,
            filter: QueueFilter::All,
            search: String::new(),
            selected_run: None,
            selected_capability: Capability::Understand,
            store: FactoryStore::default(),
            store_dir: None,
            admissions: HashMap::new(),
            store_lock: None,
            storage_error: None,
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
            host_rx: Vec::new(),
            pending_host_runs: std::collections::BTreeSet::new(),
            review_transport_lost: Default::default(),
            jira_poll_in_flight: false,
            last_jira_poll: None,
            jira_board_tickets: Vec::new(),
            jira_board_error: None,
            inspector: None,
            conversation: Default::default(),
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
            this.open_store(dir);
            this.loaded_at = Some(std::time::Instant::now());
            this.selected_run = this.store.runs.last().map(|r| r.id.clone());
        } else {
            this.storage_error = Some("Factory storage is unavailable. No work will start.".into());
        }
        this
    }

    fn open_store(&mut self, dir: PathBuf) {
        const FACTORY_LOCK: &str = "a6380613-88ec-48a2-b2a8-ed1d7f9ec570";
        match crate::tasks::store::lock(&dir, FACTORY_LOCK) {
            Ok(lock) => self.store_lock = Some(lock),
            Err(err) => {
                self.storage_error = Some(if err == crate::tasks::store::LOCK_CONFLICT {
                    "Software Factory is running in another Pui window. Manage runs there, or retry after closing that window.".into()
                } else {
                    format!("Cannot open Factory storage: {err}")
                });
            }
        }
        match FactoryStore::load_from(&dir) {
            Ok(store) => {
                self.store = store;
                self.store_loaded = true;
            }
            Err(err) => self.storage_error = Some(err),
        }
        self.store_dir = Some(dir);
    }

    pub(super) fn storage_blocked(&self) -> Option<&str> {
        self.storage_error.as_deref()
    }

    pub fn persist(&mut self) {
        if self.storage_blocked().is_some() {
            return;
        }
        self.store.latch_task_links();
        if let Some(dir) = &self.store_dir
            && let Err(err) = self.store.save_to(dir)
        {
            self.storage_error = Some(format!(
                "Could not save Factory state: {err}. New work is paused to preserve existing records."
            ));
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
            // A run waiting for approval keeps its lane: resuming it must not
            // exceed the limit after another intent has been admitted.
            .filter(|r| {
                r.unresolved_worker
                    || matches!(r.status, RunStatus::Running | RunStatus::NeedsHuman)
            })
            .count()
    }
}

impl Factory {
    pub(super) fn show_task(&mut self, id: &str) {
        self.desk.select_linked_task(id);
        self.tab = FactoryTab::Floor;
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
        self.factory.inspector = None;
        if self.factory.storage_blocked().is_some() {
            return;
        }
        // Ensure repo context entry exists for current workspace (non-mutating on disk).
        let cwd = self.prefs.cwd.clone();
        if !self.demo && self.factory.store.context_for(&cwd).is_none() && cwd.is_dir() {
            let (arch, checks) = context::scan_repository(&cwd);
            let now = crate::factory::now_secs();
            let pack = self.factory.store.context_for_mut(&cwd);
            pack.architecture = arch;
            pack.default_checks = checks;
            pack.last_scanned_at = Some(now);
            // Import repo-supplied settings only on the explicit Load action.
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
        if self.factory.storage_blocked().is_some() {
            self.open_factory();
            return;
        }
        if !cwd.is_dir() {
            self.open_factory();
            self.factory.error = Some(format!(
                "This chat’s folder is unavailable: {}. No intent was created. Restore the folder and try again.",
                cwd.display()
            ));
            return;
        }
        if self.factory.draft.open
            || self.factory.draft.has_content()
            || self.factory.draft.refining_agent.is_some()
        {
            self.open_factory();
            self.factory.tab = FactoryTab::Queue;
            self.factory.draft.open = true;
            self.factory.error = Some("You have an unfinished task draft. Start it, queue it or discard it before sending another chat.".into());
            return;
        }
        let target_repo = cwd;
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
        }

        // Gather rich technical context (messages + modified files + ticket keys)
        // from live state first, falling back to the saved `.jsonl` transcript on disk.
        let live_slice: Option<&[protocol::Message]> = agent_id
            .as_deref()
            .and_then(|aid| {
                if aid == self.agents.active {
                    Some(self.state.messages.as_slice())
                } else {
                    self.agents
                        .parked
                        .get(aid)
                        .map(|c| c.state.messages.as_slice())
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
                    Some(self.state.messages.as_slice())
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
                        .map(|c| c.state.messages.as_slice())
                }
            })
            .filter(|msgs| !msgs.is_empty());

        let digest = if let Some(msgs) = live_slice {
            extract_digest_from_live(msgs)
        } else {
            path.as_deref()
                .map(extract_digest_from_jsonl)
                .unwrap_or_default()
        };

        let (smart_title, objective, intake) =
            summarize_session_for_factory(&title, &target_repo, &digest);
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
        self.factory.draft.title = smart_title;
        self.factory.draft.objective = objective;
        self.factory.draft.raw_intake = intake;
        if let Some(ticket) = digest.detected_ticket {
            self.factory.draft.trigger_ticket = ticket;
        }
        self.factory.draft.from_session = true;
        self.factory.draft.source_session = path.clone();
        self.factory.draft.target_repo = Some(target_repo);
        // A pinned chat stays pinned unless the user ticks the box.
        self.factory.draft.archive_source_session = path
            .as_deref()
            .is_some_and(|path| !self.chat_prefs(path).is_some_and(|meta| meta.pinned));

        self.open_factory();
        self.factory.tab = FactoryTab::Queue;
        if !self.demo && !cfg!(test) {
            // Automatically run our read-only AI Intent Refiner to turn raw session
            // notes into a clean engineering spec, criteria, checks & holdouts.
            self.start_intent_structuring();
        } else {
            self.factory.notice = Some(
                "Session loaded into Intent Studio — click \"✦ Structure with AI\" to expand criteria/checks or launch directly."
                    .into(),
            );
        }
    }

    /// Creates and optionally launches a new Executable Intent from the Intent Studio form.
    pub(in crate::app) fn submit_factory_intent(
        &mut self,
        launch_now: bool,
    ) -> Result<String, String> {
        if self.factory.draft.refining_agent.is_some() {
            return Err(
                "Wait for the AI refiner or cancel it, then review and submit the intent.".into(),
            );
        }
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
        if self.factory.draft.attachment_intake.busy() {
            return Err("Wait for attachment intake before submitting.".into());
        }
        intent.attachments = self.factory.draft.attachments.clone();
        intent.design_rules = self.factory.draft.design_rules.trim().to_owned();
        intent.non_goals = self.factory.draft.non_goals.trim().to_owned();
        intent.risk_tier = self.factory.draft.risk_tier;
        intent.autonomy = self.factory.draft.autonomy;
        intent.max_repairs = self.factory.draft.max_repairs;
        intent.open_pr_on_release = self.factory.draft.open_pr;
        if !self.factory.draft.operate_command.trim().is_empty() {
            intent.operate_command = Some(self.factory.draft.operate_command.trim().to_owned());
        }
        if !self.factory.draft.trigger_ticket.trim().is_empty() {
            intent.trigger =
                TriggerSource::Ticket(self.factory.draft.trigger_ticket.trim().to_owned());
        }
        intent.budget_usd = self
            .factory
            .draft
            .budget_usd
            .trim()
            .parse::<f64>()
            .map_err(|_| "Enter a numeric budget between $0.10 and $500.00.".to_owned())?;
        if self.factory.store.blueprint(&intent.blueprint_id).is_none() {
            return Err(
                "This blueprint is no longer available. Select another before submitting.".into(),
            );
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
        // Record source kind, not a potentially confidential intake transcript or session path.
        intent.from_session = self.factory.draft.from_session;
        if let Some(source) = &self.factory.draft.follow_up_source {
            let repo = self
                .factory
                .draft
                .target_repo
                .as_deref()
                .ok_or("Source repository unavailable.")?;
            if !repo.is_dir()
                || std::fs::canonicalize(&intent.repo).ok().as_deref() != Some(repo)
                || !self.factory.store.intents.iter().any(|i| {
                    &i.id == source && std::fs::canonicalize(&i.repo).ok().as_deref() == Some(repo)
                })
            {
                return Err("The follow-up source or repository changed. Nothing queued.".into());
            }
            intent.follow_up_of = Some(source.clone());
        }
        if let Some(origin) = &self.factory.draft.proposal_origin {
            let turn = self
                .factory
                .store
                .conversations
                .turns
                .iter()
                .find(|t| &t.id == origin && t.created_task.is_none() && t.proposal.is_some())
                .ok_or("This proposal was already submitted or is no longer available.")?;
            if turn.tasks.len() > 1
                || turn.repo.is_none()
                || std::fs::canonicalize(&intent.repo).ok() != turn.repo
                || turn.tasks.iter().any(|id| {
                    !self
                        .factory
                        .store
                        .intents
                        .iter()
                        .any(|i| &i.id == id && std::fs::canonicalize(&i.repo).ok() == turn.repo)
                })
            {
                return Err(
                    "The proposal’s source repository or task changed. Nothing queued.".into(),
                );
            }
            intent.follow_up_of = turn.tasks.first().cloned();
        }
        let source = self.factory_launch_source();
        if self.factory.store.intents.iter().any(|i| i.id == intent.id) {
            return Err("Task identity collision. Submit again to generate a new task ID.".into());
        }
        if let Some(old) = &self.factory.draft.editing
            && !self
                .factory
                .store
                .intents
                .iter()
                .any(|i| i.id == *old && i.active_run_id.is_none() && board_editable(i.status))
        {
            self.factory.draft.editing = None;
            return Err("The original task has started or was removed, so it can’t be replaced. Submit again to add this as a separate task.".into());
        }
        self.admit_factory_intent(&intent.id, &source)?;
        if let Err(e) = crate::factory::attachments::save_originals(
            self.factory.store_dir.as_deref(),
            &mut intent,
        ) {
            self.factory.admissions.remove(&intent.id);
            return Err(e);
        }
        intent.status = IntentStatus::Queued;
        let replaced = self.factory.draft.editing.clone().and_then(|old| {
            let at = self.factory.store.intents.iter().position(|i| {
                i.id == old && i.active_run_id.is_none() && board_editable(i.status)
            })?;
            self.factory.admissions.remove(&old);
            Some((at, self.factory.store.intents.remove(at)))
        });
        let id = intent.id.clone();
        let title = intent.title.clone();
        let previous_audit = self.factory.store.audit.clone();
        self.factory.store.insert_new_intent(intent);
        if let Some(origin) = self.factory.draft.proposal_origin.as_ref()
            && let Some(turn) = self
                .factory
                .store
                .conversations
                .turns
                .iter_mut()
                .find(|t| &t.id == origin)
        {
            turn.created_task = Some(id.clone());
        }
        self.factory.store.record_audit(
            AuditActor::Human,
            "intent_created",
            format!("Queued executable intent \"{title}\""),
            None,
            Some(id.clone()),
            None,
        );
        // Persist before discarding the form or archiving a source chat. A failed
        // write must not launch a worker or hide the only durable copy of the input.
        self.factory.persist();
        if let Some(reason) = self.factory.storage_blocked().map(str::to_owned) {
            self.factory.admissions.remove(&id);
            self.factory.store.intents.retain(|i| i.id != id);
            if let Some((at, old)) = replaced {
                self.factory.store.intents.insert(at, old);
            }
            self.factory.store.audit = previous_audit;
            if let Some(t) = self
                .factory
                .store
                .conversations
                .turns
                .iter_mut()
                .find(|t| t.created_task.as_ref() == Some(&id))
            {
                t.created_task = None;
            }
            if !self.factory.draft.attachments.is_empty()
                && let Some(dir) = &self.factory.store_dir
            {
                crate::factory::attachments::remove_originals(dir, &id)
                    .map_err(|e| format!("{reason} {e}"))?;
            }
            return Err(reason);
        }
        let source_to_archive = self
            .factory
            .draft
            .archive_source_session
            .then(|| self.factory.draft.source_session.clone())
            .flatten();
        if let Some((_, old)) = &replaced
            && !old.attachments.is_empty()
            && let Some(dir) = &self.factory.store_dir
        {
            let _ = crate::factory::attachments::remove_originals(dir, &old.id);
        }
        // The chosen chat applied to this task only.
        self.factory.launch_chat = None;
        // Submitted: an empty closed form cannot come back as “Continue draft”.
        let archive = std::mem::take(&mut self.factory.draft);
        self.factory.draft.archive_source_session = archive.archive_source_session;
        self.factory.draft.attachments.clear();
        self.factory.draft.attachment_intake = Default::default();
        self.factory.draft.source_session = None;
        self.factory.draft.target_repo = None;
        self.factory.draft.archive_source_session = false;
        if let Some(session_path) = source_to_archive {
            self.set_pinned(&session_path, false);
            let key = self.chat_prefs_path(&session_path);
            self.prefs.chats.entry(key).or_default().archived = true;
        }
        if launch_now {
            self.start_factory_run_for_intent(&id);
        }
        self.factory.persist();
        self.factory.desk.select_linked_task(&id);
        self.factory.tab = FactoryTab::Floor;
        Ok(id)
    }
}

fn board_editable(status: IntentStatus) -> bool {
    matches!(status, IntentStatus::Draft | IntentStatus::Queued)
}

#[derive(Default)]
struct SessionDigest {
    messages: Vec<(String, String)>,
    touched_files: Vec<String>,
    detected_ticket: Option<String>,
}

fn push_unique_str(vec: &mut Vec<String>, val: &str, max: usize) {
    let s = val.trim();
    if !s.is_empty() && vec.len() < max && !vec.iter().any(|x| x == s) {
        vec.push(s.to_owned());
    }
}

fn detect_ticket_or_pr(text: &str) -> Option<String> {
    for tok in text.split(|c: char| c.is_whitespace() || "<>\"'`()[]{}".contains(c)) {
        if (tok.starts_with("https://github.com/")
            && (tok.contains("/issues/") || tok.contains("/pull/")))
            || tok.contains(".atlassian.net/browse/")
        {
            return Some(tok.trim_end_matches(['.', ',', ';', ':']).to_owned());
        }
        // Match Jira keys like ALTM-15402 or PROJ-123
        if let Some((prefix, num)) = tok.trim_matches(['.', ',', ';', ':']).split_once('-')
            && (2..=10).contains(&prefix.len())
            && prefix.bytes().all(|b| b.is_ascii_uppercase())
            && (2..=7).contains(&num.len())
            && num.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(format!("{prefix}-{num}"));
        }
    }
    None
}

fn is_low_signal_chat_filler(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.len() < 14
        || matches!(
            lower.as_str(),
            "ok" | "okay"
                | "yes"
                | "no"
                | "thanks"
                | "thank you"
                | "go ahead"
                | "do it"
                | "continue"
        )
}

fn extract_digest_from_live(messages: &[protocol::Message]) -> SessionDigest {
    let mut digest = SessionDigest::default();
    for m in messages {
        if matches!(m.role.as_str(), "user" | "assistant") && !m.text.trim().is_empty() {
            if digest.detected_ticket.is_none() {
                digest.detected_ticket = detect_ticket_or_pr(&m.text);
            }
            digest.messages.push((m.role.clone(), m.text.clone()));
        }
        for t in &m.tools {
            if matches!(t.name.as_str(), "edit" | "write") && !t.path.trim().is_empty() {
                push_unique_str(&mut digest.touched_files, &t.path, 20);
            }
        }
    }
    digest
}

fn extract_digest_from_jsonl(path: &Path) -> SessionDigest {
    let Ok(file) = std::fs::File::open(path) else {
        return SessionDigest::default();
    };
    let mut reader = std::io::BufReader::new(file);
    let mut line = String::new();
    let mut digest = SessionDigest::default();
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
                    if digest.detected_ticket.is_none() {
                        digest.detected_ticket = detect_ticket_or_pr(&text);
                    }
                    digest.messages.push((role.to_owned(), text));
                }
                if let Some(arr) = msg.get("content").and_then(|c| c.as_array()) {
                    for item in arr {
                        if item.get("type").and_then(|t| t.as_str()) == Some("toolCall")
                            && let Some(tname) = item.get("name").and_then(|n| n.as_str())
                            && matches!(tname, "edit" | "write")
                            && let Some(p) = item
                                .get("arguments")
                                .and_then(|a| a.get("path"))
                                .and_then(|p| p.as_str())
                        {
                            push_unique_str(&mut digest.touched_files, p, 20);
                        }
                    }
                }
            }
        }
        line.clear();
        if digest.messages.len() >= 180 {
            break;
        }
    }
    digest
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

fn summarize_session_for_factory(
    title: &str,
    repo: &Path,
    digest: &SessionDigest,
) -> (String, String, String) {
    let clean_title = title.trim();
    if digest.messages.is_empty() {
        let t = if clean_title.is_empty() {
            "New factory task".to_owned()
        } else {
            clean_title.to_owned()
        };
        return (
            t.clone(),
            t.clone(),
            format!("Repository: {}\nGoal: {t}", repo.display()),
        );
    }

    let substantive_users: Vec<&str> = digest
        .messages
        .iter()
        .filter(|(r, _)| r == "user")
        .map(|(_, t)| t.trim())
        .filter(|t| {
            !is_low_signal_chat_filler(t)
                && !t.starts_with("The conversation history before this point")
        })
        .collect();
    let latest_assistant = digest
        .messages
        .iter()
        .rev()
        .find(|(r, _)| r == "assistant")
        .map(|(_, t)| t.trim())
        .filter(|t| !t.is_empty());

    let smart_title = if let Some(ticket) = &digest.detected_ticket
        && !clean_title.contains(ticket.as_str())
        && !ticket.starts_with("https://")
    {
        format!("{ticket}: {clean_title}")
    } else {
        clean_title.to_owned()
    };

    let mut objective = String::new();
    if let Some(last_req) = substantive_users.last() {
        objective.push_str(&crate::factory::context::truncate_utf8(last_req, 650));
    } else if let Some(first_user) = digest
        .messages
        .iter()
        .find(|(r, _)| r == "user")
        .map(|(_, t)| t.trim())
    {
        objective.push_str(&crate::factory::context::truncate_utf8(first_user, 650));
    } else {
        objective.push_str(clean_title);
    }
    if let Some(reply) = latest_assistant {
        objective.push_str("\n\nLatest findings / context:\n");
        objective.push_str(&crate::factory::context::truncate_utf8(reply, 600));
    }
    if !digest.touched_files.is_empty() {
        objective.push_str(&format!(
            "\n\nRelevant files already touched: {}",
            digest.touched_files.join(", ")
        ));
    }

    let mut intake = format!(
        "Repository: {}\nOriginal chat title: {}\n",
        repo.display(),
        clean_title
    );
    if let Some(ticket) = &digest.detected_ticket {
        intake.push_str(&format!("Referenced ticket/PR: {ticket}\n"));
    }
    if !digest.touched_files.is_empty() {
        intake.push_str(&format!(
            "Files already edited in chat: {}\n",
            digest.touched_files.join(", ")
        ));
    }
    if !substantive_users.is_empty() {
        intake.push_str("\nKey user requirements (most recent last):\n");
        let start = substantive_users.len().saturating_sub(4);
        for req in &substantive_users[start..] {
            intake.push_str(&format!(
                "- {}\n",
                crate::factory::context::truncate_utf8(req, 420)
            ));
        }
    }
    if let Some(reply) = latest_assistant {
        intake.push_str("\nLatest assistant technical summary / open items:\n");
        intake.push_str(&crate::factory::context::truncate_utf8(reply, 1200));
    }
    intake.push_str(
        "\n\nSynthesize this into a concrete, self-contained engineering specification (ignore casual chat phrasing; focus on the actual remaining work, files, and verifiable checks).",
    );
    (smart_title, objective, intake)
}
