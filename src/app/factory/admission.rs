//! Only in-memory, owner-bound queue admissions may start work. A persisted
//! intent is a work description, not permission to launch another process.
use super::*;

impl Pui {
    pub(super) fn admit_factory_intent(&mut self, id: &str, source: &str) -> Result<(), String> {
        if let Some(reason) = self.factory.storage_blocked() {
            return Err(reason.to_string());
        }
        if !self.factory.admissions.contains_key(id) {
            let context = self.factory_launch_context(source)?;
            self.factory.admissions.insert(id.to_owned(), context);
        }
        Ok(())
    }

    pub(super) fn take_factory_admission(
        &mut self,
        id: &str,
    ) -> Result<agents::FactoryLaunchContext, String> {
        let context = self.factory.admissions.remove(id).ok_or(
            "Review and launch this intent again; its original session is no longer available.",
        )?;
        self.factory_permission(&context)?;
        Ok(context)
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
