//! Factory display helpers: board placement that matches run state, launch eligibility,
//! shared icon actions, and Quiet Mac confirmations for consequential Factory actions.
use super::*;
use crate::factory::{intent::Intent, telemetry::AuditEvent};

#[cfg(test)]
mod tests;

/// Run columns on the Factory floor board, in pipeline order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoardColumn {
    Plan,
    Build,
    Verify,
    Approval,
    Releasing,
    Shipped,
    Stopped,
}

impl BoardColumn {
    pub const ALL: [Self; 7] = [
        Self::Plan,
        Self::Build,
        Self::Verify,
        Self::Approval,
        Self::Releasing,
        Self::Shipped,
        Self::Stopped,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Plan => "Understand & plan",
            Self::Build => "Build",
            Self::Verify => "Evaluate & secure",
            Self::Approval => "Needs approval",
            Self::Releasing => "Release & operate",
            Self::Shipped => "Shipped",
            Self::Stopped => "Failed or cancelled",
        }
    }

    /// Capability whose recipe the column's configure button opens. Status-only
    /// columns have no recipe, so their headers stay plain text.
    pub fn recipe(self) -> Option<Capability> {
        match self {
            Self::Plan => Some(Capability::Understand),
            Self::Build => Some(Capability::Build),
            Self::Verify => Some(Capability::Evaluate),
            Self::Releasing => Some(Capability::Release),
            Self::Approval | Self::Shipped | Self::Stopped => None,
        }
    }

    pub fn hue(self, colors: &theme::Palette) -> Color32 {
        match self {
            Self::Plan => colors.accent,
            Self::Build => colors.blue,
            Self::Verify | Self::Approval => colors.amber,
            Self::Releasing => colors.blue,
            Self::Shipped => colors.green,
            Self::Stopped => colors.red,
        }
    }
}

/// Only a finished run is Shipped. A run still in Release or Operate (or finishing its
/// last stage) is active work and must not be presented as delivered.
pub(super) fn board_column(run: &FactoryRun) -> BoardColumn {
    match run.status {
        RunStatus::NeedsHuman => BoardColumn::Approval,
        RunStatus::Shipped => BoardColumn::Shipped,
        RunStatus::Failed | RunStatus::Cancelled => BoardColumn::Stopped,
        RunStatus::Queued => BoardColumn::Plan,
        RunStatus::Running => match run.current_capability() {
            Some(Capability::Understand | Capability::Plan | Capability::Design) => {
                BoardColumn::Plan
            }
            Some(Capability::Build) => BoardColumn::Build,
            Some(Capability::Evaluate | Capability::Secure) => BoardColumn::Verify,
            Some(Capability::Release | Capability::Operate) | None => BoardColumn::Releasing,
        },
    }
}

/// What a not-yet-running intent offers. A Queued intent that already holds an
/// in-memory admission starts automatically; offering Launch would only duplicate it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IntentAction {
    Launch,
    Retry,
    WaitingForLane,
    None,
}

pub(super) fn intent_action(intent: &Intent, admitted: bool) -> IntentAction {
    match intent.status {
        IntentStatus::Draft => IntentAction::Launch,
        IntentStatus::Queued if admitted => IntentAction::WaitingForLane,
        IntentStatus::Queued => IntentAction::Launch,
        IntentStatus::Failed | IntentStatus::Cancelled => IntentAction::Retry,
        IntentStatus::Running | IntentStatus::NeedsHuman | IntentStatus::Shipped => {
            IntentAction::None
        }
    }
}

/// An intent with live work must be cancelled first; removing it would orphan its run.
pub(super) fn intent_removable(intent: &Intent) -> bool {
    !matches!(
        intent.status,
        IntentStatus::Running | IntentStatus::NeedsHuman
    )
}

/// Notice for a launch request, derived from what the runner actually did.
/// `None` means the runner reported the outcome itself (error or held draft).
pub(super) fn launch_outcome(status: Option<IntentStatus>) -> Option<&'static str> {
    match status? {
        IntentStatus::Running | IntentStatus::NeedsHuman => {
            Some("Intent launched in Software Factory.")
        }
        IntentStatus::Queued => Some("Intent queued. It starts when a lane is free."),
        _ => None,
    }
}

/// Newest-first audit events matching `query`, searched across the whole retained log
/// before the display limit is applied.
pub(super) fn recent_audit<'a>(
    events: &'a [AuditEvent],
    query: &str,
    limit: usize,
) -> Vec<&'a AuditEvent> {
    let q = query.trim().to_ascii_lowercase();
    events
        .iter()
        .rev()
        .filter(|ev| {
            q.is_empty()
                || ev.summary.to_ascii_lowercase().contains(&q)
                || ev.kind.to_ascii_lowercase().contains(&q)
                || ev.actor.label().to_ascii_lowercase().contains(&q)
                || ev
                    .capability
                    .is_some_and(|c| c.label().to_ascii_lowercase().contains(&q))
        })
        .take(limit)
        .collect()
}

/// Shared 24px icon action: tooltip title/detail, accessible label, keyboard focus
/// (Enter/Space) and disabled semantics with an explanation on hover.
pub(super) fn icon_action(
    ui: &mut egui::Ui,
    icon: Icon,
    title: &str,
    detail: &str,
    enabled: bool,
) -> egui::Response {
    let disabled_tip = if detail.is_empty() { title } else { detail };
    icons::action(ui, icon, title, detail, enabled).on_disabled_hover_text(disabled_tip)
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum FactoryConfirm {
    RemoveIntent { id: String, title: String },
    DeleteBlueprint { id: String, name: String },
    CancelRun { id: String, title: String },
    ScanRepository(PathBuf),
    LoadRepository(PathBuf),
}

impl FactoryConfirm {
    fn tab(&self) -> FactoryTab {
        match self {
            Self::RemoveIntent { .. } => FactoryTab::Queue,
            Self::CancelRun { .. } => FactoryTab::Floor,
            Self::ScanRepository(_) | Self::LoadRepository(_) | Self::DeleteBlueprint { .. } => {
                FactoryTab::Context
            }
        }
    }
}

fn confirm_id() -> egui::Id {
    egui::Id::new("factory-confirm")
}

pub(super) fn request_confirm(ctx: &egui::Context, confirm: FactoryConfirm) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(confirm_id(), (confirm, frame)));
}

#[cfg(test)]
pub(super) fn pending_confirm(ctx: &egui::Context) -> Option<FactoryConfirm> {
    ctx.data(|d| d.get_temp::<(FactoryConfirm, u64)>(confirm_id()))
        .map(|(c, _)| c)
}

fn clear_confirm(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<(FactoryConfirm, u64)>(confirm_id()));
}

impl Pui {
    /// Repository and file exports are disabled in the demo so previews never
    /// write to, or import from, a real checkout.
    pub(super) fn factory_file_io_blocked(&self) -> Option<&'static str> {
        self.demo
            .then_some("Unavailable in the demo workspace. Open a real workspace to use files.")
    }

    /// Shows the pending Factory confirmation. A confirmation left behind (tab change or
    /// Factory closed) is dropped instead of reappearing later.
    pub(super) fn render_factory_confirm(&mut self, ctx: &egui::Context) {
        let Some((confirm, last)) = ctx.data(|d| d.get_temp::<(FactoryConfirm, u64)>(confirm_id()))
        else {
            return;
        };
        let frame = ctx.cumulative_frame_nr();
        if last.saturating_add(1) < frame || self.factory.tab != confirm.tab() {
            clear_confirm(ctx);
            return;
        }
        ctx.data_mut(|d| d.insert_temp(confirm_id(), (confirm.clone(), frame)));
        let (title, description, cancel, action, note) = match &confirm {
            FactoryConfirm::RemoveIntent { title, .. } => (
                "Remove intent?",
                format!(
                    "\u{201c}{title}\u{201d} will be removed from the intent queue. Its audit history is kept."
                ),
                "Cancel",
                "Remove intent",
                None,
            ),
            FactoryConfirm::DeleteBlueprint { id, name } => {
                let users = self.blueprint_users(id);
                (
                    "Delete blueprint?",
                    format!("\u{201c}{name}\u{201d} will be deleted from this Mac. Copies already saved in .pui/factory/ are not changed."),
                    "Cancel",
                    "Delete blueprint",
                    (users > 0).then(|| format!(
                        "{users} intent(s) or trigger(s) use this blueprint. They cannot start until you choose another blueprint."
                    )),
                )
            }
            FactoryConfirm::CancelRun { title, .. } => (
                "Cancel this run?",
                format!(
                    "Stop further stages of \u{201c}{title}\u{201d} and cancel its active worker? A host command already running may still finish. Its worktree and any pull request are kept."
                ),
                "Keep running",
                "Cancel run",
                None,
            ),
            FactoryConfirm::LoadRepository(cwd) => (
                "Replace local context from the repository?",
                format!(
                    "Load .pui/factory/ from {}? Supplied files replace your local architecture, policies and stage settings. Custom blueprints with matching IDs are updated.",
                    cwd.display()
                ),
                "Keep local context",
                "Load from repo",
                None,
            ),
            FactoryConfirm::ScanRepository(cwd) => (
                "Replace the architecture text?",
                format!(
                    "Scanning {} replaces your architecture summary and, if detected, your default checks.",
                    cwd.display()
                ),
                "Cancel",
                "Scan and replace",
                None,
            ),
        };
        let choice = confirmations::Dialog::new(
            "factory-confirm-dialog",
            title,
            &description,
            cancel,
            action,
        )
        .width(380.0)
        .show(ctx, |ui| {
            if let Some(note) = &note {
                confirmations::note(ui, note);
            }
        });
        match choice {
            Some(confirmations::Choice::Confirm) => {
                clear_confirm(ctx);
                self.apply_factory_confirm(confirm);
            }
            Some(confirmations::Choice::Cancel) => clear_confirm(ctx),
            None => {}
        }
    }

    pub(super) fn apply_factory_confirm(&mut self, confirm: FactoryConfirm) {
        match confirm {
            FactoryConfirm::RemoveIntent { id, title } => {
                let Some(intent) = self.factory.store.intents.iter().find(|i| i.id == id) else {
                    return;
                };
                if !intent_removable(intent) {
                    self.factory.error =
                        Some("Cancel this intent's run before removing it.".into());
                    return;
                }
                self.factory.admissions.remove(&id);
                self.factory.store.intents.retain(|i| i.id != id);
                self.factory.store.record_audit(
                    AuditActor::Human,
                    "intent_removed",
                    format!("Removed intent \"{title}\""),
                    None,
                    Some(id),
                    None,
                );
                self.factory.notice = Some(format!("Removed \u{201c}{title}\u{201d}."));
                self.factory.persist();
            }
            FactoryConfirm::DeleteBlueprint { id, name } => {
                if self.factory.store.delete_custom_blueprint(&id) {
                    if self.factory.blueprint_draft.editing_id.as_deref() == Some(id.as_str()) {
                        self.factory.blueprint_draft.open = false;
                    }
                    self.factory.notice =
                        Some(format!("Deleted blueprint \u{201c}{name}\u{201d}."));
                    self.factory.persist();
                }
            }
            FactoryConfirm::CancelRun { id, .. } => self.cancel_factory_run(&id),
            FactoryConfirm::ScanRepository(cwd) if self.factory_context_repo() == cwd => {
                self.scan_factory_repository(&cwd, crate::factory::now_secs());
            }
            FactoryConfirm::LoadRepository(cwd) if self.factory_context_repo() == cwd => {
                if self.load_factory_context_from_repo(&cwd) {
                    self.factory.persist();
                }
            }
            FactoryConfirm::LoadRepository(_) | FactoryConfirm::ScanRepository(_) => {
                self.factory.error =
                    Some("The context folder changed. Nothing was replaced.".into());
            }
        }
    }

    pub(super) fn scan_factory_repository(&mut self, cwd: &std::path::Path, now: u64) {
        if self.factory_file_io_blocked().is_some() || !cwd.is_dir() {
            self.factory.error = Some("This repository is unavailable for scanning.".into());
            return;
        }
        let (arch, checks) = context::scan_repository(cwd);
        let found_checks = !checks.is_empty();
        let pack = self.factory.store.context_for_mut(cwd);
        pack.architecture = arch;
        if found_checks {
            pack.default_checks = checks;
        }
        pack.last_scanned_at = Some(now);
        self.factory.notice = Some(if found_checks {
            "Scanned the repository: updated the architecture summary and default checks.".into()
        } else {
            "Scanned the repository: updated the architecture summary. No default checks were found, so the existing ones were kept.".into()
        });
        self.factory.persist();
    }

    /// Import from `.pui/factory/`. A blueprint failure after the context import is
    /// reported as a partial import, never as success. Returns whether state changed.
    pub(super) fn load_factory_context_from_repo(&mut self, cwd: &std::path::Path) -> bool {
        if let Some(reason) = self.factory_file_io_blocked() {
            self.factory.error = Some(reason.into());
            return false;
        }
        self.factory.notice = None;
        self.factory.error = None;
        match self.factory.store.context_for_mut(cwd).load_from_repo(cwd) {
            Ok(false) => {
                self.factory.notice = Some(
                    "This repository has no .pui/factory/ folder yet. Nothing was loaded.".into(),
                );
                false
            }
            Err(e) => {
                self.factory.error = Some(format!("Could not load context: {e}"));
                false
            }
            Ok(true) => {
                match self.factory.store.load_blueprints_from_repo(cwd) {
                    Ok(0) => {
                        self.factory.notice =
                            Some("Loaded shared context from .pui/factory/.".into())
                    }
                    Ok(n) => {
                        self.factory.notice = Some(format!(
                            "Loaded shared context and {n} custom blueprint(s) from .pui/factory/."
                        ))
                    }
                    Err(e) => {
                        self.factory.error = Some(format!(
                            "Loaded shared context, but blueprints could not be loaded: {e}"
                        ))
                    }
                }
                true
            }
        }
    }

    /// Export to `.pui/factory/`. Reports a partial export if blueprints fail after the
    /// context was written. Returns whether stored state changed.
    pub(super) fn save_factory_context_to_repo(&mut self, cwd: &std::path::Path, now: u64) -> bool {
        if let Some(reason) = self.factory_file_io_blocked() {
            self.factory.error = Some(reason.into());
            return false;
        }
        self.factory.notice = None;
        self.factory.error = None;
        match self
            .factory
            .store
            .context_for_mut(cwd)
            .save_to_repo(cwd, now)
        {
            Err(e) => {
                self.factory.error = Some(format!("Could not save context: {e}"));
                false
            }
            Ok(dir) => {
                match self.factory.store.save_blueprints_to_repo(cwd) {
                    Ok(_) => {
                        self.factory.notice = Some(format!(
                            "Saved shared context and custom blueprints to {}.",
                            dir.display()
                        ))
                    }
                    Err(e) => {
                        self.factory.error = Some(format!(
                            "Saved shared context to {}, but blueprints were not saved: {e}",
                            dir.display()
                        ))
                    }
                }
                true
            }
        }
    }

    fn blueprint_users(&self, id: &str) -> usize {
        let store = &self.factory.store;
        let intents = store
            .intents
            .iter()
            .filter(|i| {
                i.blueprint_id == id
                    && !matches!(i.status, IntentStatus::Shipped | IntentStatus::Cancelled)
            })
            .count();
        let triggers = usize::from(store.triggers.pr_blueprint_id == id)
            + usize::from(store.triggers.jira.blueprint_id == id)
            + store
                .triggers
                .scheduled_rules
                .iter()
                .filter(|r| r.blueprint_id == id)
                .count();
        intents + triggers
    }
}
