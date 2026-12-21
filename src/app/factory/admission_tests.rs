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
    app.connected = true;
    app.loading_chat = false;
    app.client = Some(rpc::Client::stub());
    app.ensure_agent();
    app
}

fn fixture_task(app: &mut Pui, title: &str) -> String {
    let intent = Intent::new(
        title,
        "Test task handoff",
        PathBuf::from("/fixture/repo"),
        "feature-delivery",
        1,
    );
    let id = intent.id.clone();
    app.factory.store.intents.push(intent);
    id
}
#[test]
fn milestone_handoff_waits_for_all_sources_and_starts_once_with_admission() {
    let mut pui = app();
    let a = fixture_task(&mut pui, "A");
    let b = fixture_task(&mut pui, "B");
    let c = fixture_task(&mut pui, "C");
    pui.connect_factory_tasks(&a, &c, IntentStatus::Shipped.into(), true)
        .unwrap();
    pui.connect_factory_tasks(&b, &c, IntentStatus::Cancelled.into(), true)
        .unwrap();
    pui.start_factory_run_for_intent(&c);
    pui.poll_factory();
    assert!(pui.factory.store.runs.is_empty());
    pui.factory.store.intents[0].status = IntentStatus::Shipped;
    pui.factory.persist();
    pui.poll_factory();
    assert!(pui.factory.store.runs.is_empty());
    pui.factory.store.intents[1].status = IntentStatus::Cancelled;
    pui.factory.persist();
    pui.poll_factory();
    assert_eq!(pui.factory.store.runs.len(), 1);
    assert_eq!(pui.factory.store.runs[0].intent_id, c);
    pui.poll_factory();
    assert_eq!(pui.factory.store.runs.len(), 1);
    assert_eq!(
        pui.factory
            .store
            .audit
            .iter()
            .filter(|e| e.kind == "task_link_met")
            .count(),
        2
    );
}
#[test]
fn link_graph_validates_identity_and_unlink_revokes_auto_start() {
    let mut p = app();
    let a = fixture_task(&mut p, "A");
    let b = fixture_task(&mut p, "B");
    p.connect_factory_tasks(&a, &b, IntentStatus::Running.into(), true)
        .unwrap();
    for (s, t) in [(&a, &b), (&b, &a), (&a, &a)] {
        assert!(
            p.connect_factory_tasks(s, t, IntentStatus::Running.into(), true)
                .is_err()
        );
    }
    assert!(p.factory.admissions.contains_key(&b));
    p.unlink_factory_tasks(&a, &b, IntentStatus::Running.into())
        .unwrap();
    assert!(!p.factory.admissions.contains_key(&b));
    assert!(!p.factory.store.intents[1].auto_handoff);
    p.factory.store.intents[0].status = IntentStatus::Running;
    p.factory.persist();
    p.poll_factory();
    assert!(p.factory.store.runs.is_empty());
}
#[test]
fn already_met_and_reloaded_links_never_mint_new_authority() {
    let mut p = app();
    let a = fixture_task(&mut p, "A");
    let b = fixture_task(&mut p, "B");
    p.factory.store.intents[0].status = IntentStatus::Shipped;
    p.connect_factory_tasks(&a, &b, IntentStatus::Shipped.into(), false)
        .unwrap();
    p.poll_factory();
    assert!(p.factory.store.runs.is_empty());
    assert!(p.factory.store.intents[1].prerequisites[0].met);
    let c = fixture_task(&mut p, "C");
    p.connect_factory_tasks(&a, &c, IntentStatus::Shipped.into(), true)
        .unwrap();
    let dir = std::env::temp_dir().join(format!("pui-factory-links-{}", uuid::Uuid::new_v4()));
    p.factory.store.save_to(&dir).unwrap();
    let mut other = app();
    other.factory.open_store(dir.clone());
    other.poll_factory();
    assert!(other.factory.store.runs.is_empty());
    assert!(other.factory.store.intents[2].prerequisites[0].met);
    assert!(other.factory.admissions.is_empty());
    drop(other);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn admission_requires_a_connected_local_model_and_never_rebinds_an_existing_intent() {
    use crate::app::settings::PermissionMode;
    let mut p = app();
    let source = p.agents.active.clone();
    for invalid in [
        "disconnected",
        "transport",
        "cloud",
        "pending",
        "model",
        "plan",
        "read-only",
        "demo",
    ] {
        let mut p = app();
        let node = p.agents.nodes.get_mut(&source).unwrap();
        match invalid {
            "disconnected" => p.connected = false,
            "transport" => p.client = None,
            "cloud" => node.cloud_host = Some(Default::default()),
            "pending" => p.pending_session = Some("/fixture/other".into()),
            "model" => p.state.provider.clear(),
            "plan" => node.permission = Some(PermissionMode::Plan),
            "read-only" => node.access = "read-only".into(),
            _ => p.demo = true,
        }
        assert!(
            p.admit_factory_intent("blocked", &source).is_err(),
            "{invalid}"
        );
        assert!(p.factory.admissions.is_empty());
    }

    // Unsaved chats can authorize only this RPC session. A fresh local client,
    // even on the same node with the same settings and no saved file, cannot renew it.
    p.admit_factory_intent("queued", &source).unwrap();
    p.client = Some(rpc::Client::stub());
    assert!(p.admit_factory_intent("queued", &source).is_err());
    assert!(p.take_factory_admission("queued").is_err());
    assert!(p.factory.admissions.is_empty());
}

#[test]
fn reused_rpc_session_and_replaced_node_ids_cannot_redeem_queued_admissions() {
    for invalid in ["connection", "file", "session", "roundtrip", "model"] {
        let mut p = app();
        let source = p.agents.active.clone();
        p.state.session_file = Some("/fixture/original.jsonl".into());
        p.state.session_id = Some("original".into());
        let task = fixture_task(&mut p, "Queued");
        p.admit_factory_intent(&task, &source).unwrap();
        p.factory.store.intents[0].status = IntentStatus::Queued;
        match invalid {
            "connection" => p.client = Some(rpc::Client::stub()),
            "file" => p.state.session_file = Some("/fixture/reused.jsonl".into()),
            "session" => p.state.session_id = Some("replacement".into()),
            "model" => p.state.model = "different".into(),
            _ => {
                // Through the same client, switch away and back before the next scheduler tick.
                for path in ["/fixture/other.jsonl", "/fixture/original.jsonl"] {
                    p.client
                        .as_mut()
                        .unwrap()
                        .send(json!({"type":"switch_session", "sessionPath":path}))
                        .unwrap();
                }
            }
        }
        p.poll_factory();
        assert!(p.factory.store.runs.is_empty(), "{invalid}");
        assert_eq!(p.factory.store.intents[0].status, IntentStatus::Draft);
        assert!(p.factory.admissions.is_empty());
        p.poll_factory();
        assert!(p.factory.store.runs.is_empty());
    }
}

#[test]
fn dequeue_and_async_completion_can_only_narrow_the_original_permission_ceiling() {
    use crate::app::settings::PermissionMode;
    let mut p = app();
    let source = p.agents.active.clone();
    p.factory.store.triggers.pr_ci_failures_enabled = true;
    p.factory.store.triggers.pr_auto_launch = true;
    p.agents.nodes.get_mut(&source).unwrap().permission = Some(PermissionMode::Auto);
    let request = p.factory_launch_context(&source).unwrap();
    p.agents.nodes.get_mut(&source).unwrap().permission = Some(PermissionMode::Manual);
    p.notify_factory_pr_signal(Some(&request), &failing_pr(42));
    let id = p.factory.store.intents[0].id.clone();
    p.agents.nodes.get_mut(&source).unwrap().permission = Some(PermissionMode::Bypass);
    assert_eq!(
        p.factory_permission(&p.factory.admissions[&id])
            .unwrap()
            .key(),
        "manual"
    );
    p.agents.nodes.get_mut(&source).unwrap().permission = Some(PermissionMode::DontAsk);
    let context = p.take_factory_admission(&id).unwrap();
    p.agents.nodes.get_mut(&source).unwrap().permission = Some(PermissionMode::Bypass);
    assert_eq!(p.factory_permission(&context).unwrap().key(), "dontAsk");
}

#[test]
fn admission_rejects_another_windows_mirror_and_revokes_tickets_on_lock_release() {
    let dir = std::env::temp_dir().join(format!("pui-admission-owner-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("source.jsonl");
    std::fs::write(&path, "").unwrap();
    let mut p = app();
    let mut other = app();
    for host in [&mut p, &mut other] {
        host.sync = sync::WindowSync::new_at(&host.ctx, false, Some(dir.join("registry")));
        host.state.session_file = Some(path.display().to_string());
    }
    assert!(p.sync.claim(&path).unwrap());
    let source = p.agents.active.clone();
    p.admit_factory_intent("queued", &source).unwrap();
    assert!(!other.sync.claim(&path).unwrap());
    let mirror = other.agents.active.clone();
    assert!(other.admit_factory_intent("mirror", &mirror).is_err());
    p.sync.release(&path);
    assert!(!p.sync.owns(&path));
    assert!(p.take_factory_admission("queued").is_err());
    assert!(p.admit_factory_intent("new", &source).is_err());
    drop((p, other));
    std::fs::remove_dir_all(dir).unwrap();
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
    app.notify_factory_pr_signal(None, &failing_pr(1));
    let draft_id = app.factory.store.intents[0].id.clone();
    app.poll_factory();
    assert!(app.factory.store.runs.is_empty());
    assert_eq!(app.factory.store.intents[0].status, IntentStatus::Draft);

    app.factory.store.triggers.pr_auto_launch = true;
    for number in [2, 3, 3] {
        let origin = app.factory_launch_context(&source).unwrap();
        app.notify_factory_pr_signal(Some(&origin), &failing_pr(number));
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
    let origin = app.factory_launch_context(&app.agents.active).unwrap();
    app.notify_factory_pr_signal(Some(&origin), &failing_pr(1));
    app.poll_factory();
    let run_id = app.factory.store.runs[0].id.clone();
    app.factory.store.runs[0].status = RunStatus::NeedsHuman;
    app.factory.store.intents[0].status = IntentStatus::NeedsHuman;
    app.notify_factory_pr_signal(Some(&origin), &failing_pr(2));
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
