//! Only in-memory, owner-bound queue admissions may start work. A persisted
//! intent is a work description, not permission to launch another process.
use super::*;
use crate::factory::handoffs::TaskState;

impl Pui {
    pub(super) fn admit_factory_intent(&mut self, id: &str, source: &str) -> Result<(), String> {
        if let Some(reason) = self.factory.storage_blocked() {
            return Err(reason.to_string());
        }
        if let Some(existing) = self.factory.admissions.get(id) {
            // Re-admitting is not an opportunity to exchange owners or renew an expired ticket.
            if existing.source != source {
                return Err("This Factory intent belongs to a different originating chat.".into());
            }
            self.factory_permission(existing)?;
        } else {
            let context = self.factory_launch_context(source)?;
            self.factory.admissions.insert(id.to_owned(), context);
        }
        Ok(())
    }

    pub(super) fn take_factory_admission(
        &mut self,
        id: &str,
    ) -> Result<agents::FactoryLaunchContext, String> {
        let mut context = self.factory.admissions.remove(id).ok_or(
            "Review and launch this intent again; its original session is no longer available.",
        )?;
        self.narrow_factory_permission(&mut context)?;
        Ok(context)
    }

    /// Connect without launching. Explicit auto-start is bound to a live session;
    /// a restored link or a met milestone is not permission to start a process.
    pub(super) fn connect_factory_tasks(
        &mut self,
        source: &str,
        target: &str,
        milestone: TaskState,
        auto: bool,
    ) -> Result<(), String> {
        if let Some(reason) = self.factory.storage_blocked() {
            return Err(reason.to_owned());
        }
        self.factory
            .store
            .validate_task_link(source, target, milestone)?;
        if auto && !self.demo {
            if let Some(context) = self.factory.admissions.get(target) {
                self.factory_permission(context)?;
            } else {
                let origin = self.ensure_agent();
                self.admit_factory_intent(target, &origin)?;
            }
        } else {
            self.factory.admissions.remove(target);
        }
        self.factory
            .store
            .connect_tasks(source, target, milestone, auto)?;
        self.factory.persist();
        if let Some(reason) = self.factory.storage_blocked().map(str::to_owned) {
            self.factory.admissions.remove(target);
            return Err(reason);
        }
        Ok(())
    }
    pub(super) fn unlink_factory_tasks(
        &mut self,
        source: &str,
        target: &str,
        milestone: TaskState,
    ) -> Result<(), String> {
        if let Some(reason) = self.factory.storage_blocked() {
            return Err(reason.to_owned());
        }
        self.factory.store.unlink_tasks(source, target, milestone)?;
        self.factory.admissions.remove(target);
        self.factory.persist();
        self.factory
            .storage_blocked()
            .map_or(Ok(()), |e| Err(e.to_owned()))
    }
    pub(super) fn hold_factory_draft(&mut self, id: &str, reason: String) {
        self.factory.admissions.remove(id);
        if let Some(intent) = self
            .factory
            .store
            .intents
            .iter_mut()
            .find(|intent| intent.id == id)
        {
            intent.status = IntentStatus::Draft;
        }
        self.factory.error = Some(reason);
        self.factory.persist();
    }
}
