use super::*;
use crate::factory::triggers::PrFailureSignal;

fn app() -> Pui {
    let ctx = egui::Context::default();
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx),
        Options::default(),
    );
    app.state.provider = "test".into();
    app.state.model = "fixture".into();
    app.ensure_agent();
    app
}

fn failing_pr(number: u64) -> PrFailureSignal {
    PrFailureSignal {
        repo: "fixture/repo".into(),
        number,
        url: format!("https://github.com/fixture/repo/pull/{number}"),
        cwd: PathBuf::from("/fixture/repo"),
        head_branch: format!("feature-{number}"),
        failed_checks: vec!["unit tests".into()],
        has_conflict: false,
        changes_requested: false,
        fingerprint: "unit tests failed".into(),
    }
}

#[test]
fn auto_launch_off_survives_scheduler_ticks_and_capacity_is_shared_with_manual_launch() {
    let mut app = app();
    app.factory.store.policy.max_concurrent_lanes = 1;
    app.factory.store.triggers.pr_ci_failures_enabled = true;
    let source = app.agents.active.clone();
    app.notify_factory_pr_signal(&source, &failing_pr(1));
    let draft_id = app.factory.store.intents[0].id.clone();
    app.poll_factory();
    assert!(app.factory.store.runs.is_empty());
    assert_eq!(app.factory.store.intents[0].status, IntentStatus::Draft);

    app.factory.store.triggers.pr_auto_launch = true;
    for number in [2, 3, 3] {
        app.notify_factory_pr_signal(&source, &failing_pr(number));
    }
    assert_eq!(app.factory.store.intents.len(), 3);
    app.poll_factory();
    assert_eq!(app.factory.active_lanes_count(), 1);
    let active = app.factory.store.runs[0].intent_id.clone();
    app.start_factory_run_for_intent(&active);
    app.start_factory_run_for_intent(&draft_id);
    app.poll_factory();
    assert_eq!(app.factory.store.runs.len(), 1);
    assert_eq!(
        app.factory
            .store
            .intents
            .iter()
            .filter(|i| i.status == IntentStatus::Queued)
            .count(),
        2
    );
    assert!(
        app.factory
            .store
            .intents
            .iter()
            .filter(|i| i.status == IntentStatus::Queued)
            .all(|i| i.active_run_id.is_none())
    );
}

#[test]
fn waiting_for_approval_reserves_its_lane_until_cancelled() {
    let mut app = app();
    app.factory.store.policy.max_concurrent_lanes = 1;
    app.factory.store.triggers.pr_ci_failures_enabled = true;
    app.factory.store.triggers.pr_auto_launch = true;
    let source = app.agents.active.clone();
    app.notify_factory_pr_signal(&source, &failing_pr(1));
    app.poll_factory();
    let run_id = app.factory.store.runs[0].id.clone();
    app.factory.store.runs[0].status = RunStatus::NeedsHuman;
    app.factory.store.intents[0].status = IntentStatus::NeedsHuman;
    app.notify_factory_pr_signal(&source, &failing_pr(2));
    app.poll_factory();
    assert_eq!(app.factory.active_lanes_count(), 1);
    assert_eq!(app.factory.store.runs.len(), 1);
    app.cancel_factory_run(&run_id);
    app.poll_factory();
    assert_eq!(app.factory.store.runs.len(), 2);
    assert_ne!(app.factory.store.runs[0].id, run_id);
    assert_eq!(app.factory.active_lanes_count(), 1);
}

#[test]
fn missing_chat_folder_preserves_the_current_draft_and_never_substitutes_the_active_repo() {
    let mut app = app();
    app.demo = true;
    app.factory.draft.title = "Keep this draft".into();
    let missing = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    app.send_session_to_factory("Unavailable checkout".into(), missing.clone(), None, None);
    assert!(app.factory.open);
    assert!(
        app.factory
            .error
            .as_deref()
            .unwrap()
            .contains(missing.to_str().unwrap())
    );
    assert_eq!(app.factory.draft.title, "Keep this draft");
    assert!(app.factory.store.intents.is_empty());
    assert!(app.factory.draft.refining_agent.is_none());
}

#[test]
fn persisted_queue_requires_fresh_authority_and_other_windows_cannot_overwrite_store() {
    let dir = std::env::temp_dir().join(format!("pui-factory-admission-{}", uuid::Uuid::new_v4()));
    let mut first = Factory::default();
    first.open_store(dir.clone());
    let mut intent = Intent::new("Original", "Review changes", dir.clone(), "bug-incident", 1);
    intent.status = IntentStatus::Queued;
    first.store.intents.push(intent);
    first.persist();
    let original = std::fs::read(dir.join("state.json")).unwrap();
    let mut second = Factory::default();
    second.open_store(dir.clone());
    assert!(
        second
            .storage_blocked()
            .unwrap()
            .contains("another Pui window")
    );
    second.store.intents.clear();
    second.persist();
    assert_eq!(std::fs::read(dir.join("state.json")).unwrap(), original);
    drop(first);
    drop(second);

    let mut app = app();
    app.factory.open_store(dir.clone());
    app.poll_factory();
    assert_eq!(app.factory.store.intents[0].status, IntentStatus::Draft);
    assert!(app.factory.store.runs.is_empty());
    drop(app);
    let path = dir.join("state.json");
    std::fs::write(&path, b"not json").unwrap();
    let mut factory = Factory::default();
    factory.open_store(dir.clone());
    assert!(factory.storage_blocked().is_some());
    factory.persist();
    assert_eq!(std::fs::read(&path).unwrap(), b"not json");
    drop(factory);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_budget_or_missing_blueprint_never_queues_or_substitutes_a_run() {
    let mut app = app();
    app.factory
        .draft
        .reset(AutonomyMode::GateOnRelease, 1.0, &[]);
    app.factory.draft.title = "Fixture".into();
    app.factory.draft.objective = "Test validation".into();
    app.factory.draft.budget_usd = "oops".into();
    assert!(
        app.submit_factory_intent(false)
            .unwrap_err()
            .contains("budget")
    );
    assert!(app.factory.store.intents.is_empty());
    assert!(app.factory.draft.open);
    app.factory.draft.budget_usd = "2".into();
    let id = app.submit_factory_intent(false).unwrap();
    app.factory.store.intents[0].blueprint_id = "deleted".into();
    app.poll_factory();
    assert_eq!(app.factory.store.intents[0].id, id);
    assert_eq!(app.factory.store.intents[0].status, IntentStatus::Failed);
    assert!(app.factory.store.runs.is_empty());
    assert!(app.factory.error.as_deref().unwrap().contains("deleted"));
}
