//! No external work: real scheduler + stub Pi RPC, in-memory Factory, no host jobs.
use super::*;
use crate::app::settings::PermissionMode;
mod fences;
#[cfg(unix)]
mod release;

fn fixture() -> Pui {
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(egui::Context::default()),
        crate::Options {
            demo: true,
            ..Default::default()
        },
    );
    app.demo = false;
    app.factory = Factory::default();
    app.agents = Default::default();
    app.state = State {
        provider: "test".into(),
        model: "chosen".into(),
        ..Default::default()
    };
    app.connected = true;
    app.client = Some(rpc::Client::stub());
    let source = app.ensure_agent();
    app.agents.nodes.get_mut(&source).unwrap().permission = Some(PermissionMode::Manual);
    app
}

fn run(app: &mut Pui, capability: Capability) -> String {
    let mut blueprint = crate::factory::intent::builtin_blueprints().remove(0);
    blueprint.capabilities = vec![capability];
    let mut intent = Intent::new(
        "Fixture",
        "One synthetic stage",
        "/fixture/repo".into(),
        &blueprint.id,
        1,
    );
    let mut run = FactoryRun::from_intent(&intent, &blueprint, 2);
    run.status = RunStatus::Running;
    let id = run.id.clone();
    intent.status = IntentStatus::Running;
    intent.active_run_id = Some(id.clone());
    let context = app.factory_launch_context(&app.agents.active).unwrap();
    app.agents.factory_runs.insert(id.clone(), context);
    app.factory.store.intents.push(intent);
    app.factory.store.runs.push(run);
    id
}

fn worker(app: &Pui, id: &str) -> String {
    app.factory
        .store
        .runs
        .iter()
        .find(|r| r.id == id)
        .unwrap()
        .stages[0]
        .agent_id
        .clone()
        .unwrap()
}

#[test]
fn factory_starts_pinned_worker_and_consumes_settled_artifact_without_chat_mail() {
    let mut app = fixture();
    let (client, _, commands) = rpc::Client::stub_with_commands();
    app.client = Some(client);
    let run_id = run(&mut app, Capability::Understand);
    // Navigation to a higher-permission chat with another model cannot lend its
    // model, RPC client, or authority to the original (now parked) source.
    let source = app.agents.active.clone();
    let chat = app.take_chat();
    app.agents.parked.insert(source.clone(), chat);
    app.agents.active.clear();
    let foreground = app.ensure_agent();
    app.agents.nodes.get_mut(&foreground).unwrap().permission = Some(PermissionMode::Bypass);
    app.state.provider = "other".into();
    app.state.model = "another".into();
    app.connected = true;
    let (other_client, _, other_commands) = rpc::Client::stub_with_commands();
    app.client = Some(other_client);
    app.advance_factory_run(&run_id, false);
    let id = worker(&app, &run_id);
    let node = &app.agents.nodes[&id];
    assert!(!node.needs_report);
    assert_eq!(node.parent.as_ref(), Some(&source));
    assert_eq!(
        app.factory_permission(&app.agents.factory_runs[&run_id])
            .unwrap()
            .key(),
        "manual"
    );
    let launch = node.launch.as_ref().expect("scheduler launched the worker");
    assert!(launch.readonly);
    assert!(
        launch
            .args
            .windows(2)
            .any(|a| a == ["--model", "test/chosen"])
    );
    assert!(app.agents.parked[&id].client.is_some());
    assert_eq!(app.factory_worker_live_status(&id), "Connecting");
    let chat = app.agents.parked.get_mut(&id).unwrap();
    chat.state.pending = false;
    chat.connected = true;
    chat.state.messages.push(Message {
        role: "assistant".into(),
        text: "Initial analysis".into(),
        ..Default::default()
    });
    app.poll_factory();
    assert_eq!(
        app.factory.store.runs[0].status,
        RunStatus::Running,
        "partial text is not a terminal signal"
    );
    app.agents.nodes.get_mut(&id).unwrap().settled = true;
    app.poll_other_agents();
    app.poll_background_tasks();
    assert!(
        app.agents.parked[&id].client.is_none(),
        "normal process retirement before Factory poll"
    );
    app.poll_factory();
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Shipped);
    assert_eq!(
        app.factory.store.runs[0].stages[0].artifact,
        "Initial analysis"
    );
    assert_eq!(app.agent_mail_count(), 0);
    assert!(
        commands
            .try_iter()
            .chain(other_commands.try_iter())
            .all(|c| c["type"] != "prompt")
    );
}

#[test]
fn factory_slot_holds_until_capacity_is_free_and_rechecks_permissions() {
    let mut app = fixture();
    app.prefs.agent_concurrency = 1;
    let first = run(&mut app, Capability::Understand);
    app.launch_capability_agent(&first, 0);
    let second = run(&mut app, Capability::Build);
    app.launch_capability_agent(&second, 0);
    let id = worker(&app, &second);
    assert!(app.factory_worker_live_status(&id).starts_with("Queued"));
    assert!(app.agents.parked[&id].client.is_none());
    assert_eq!(app.agent_settings(&id).permission.key(), "manual");
    let blocker = worker(&app, &first);
    app.stop_agent_tree(&blocker);
    app.start_waiting_agents();
    assert!(app.agents.parked[&id].client.is_some());
    let third = run(&mut app, Capability::Understand);
    app.launch_capability_agent(&third, 0);
    let blocked = worker(&app, &third);
    app.stop_agent_tree(&id);
    let source = app.agents.active.clone();
    app.agents.nodes.get_mut(&source).unwrap().permission = Some(PermissionMode::Plan);
    app.start_waiting_agents();
    assert!(app.agents.parked[&blocked].client.is_none());
    assert!(app.agents.nodes[&blocked].stopped);
    app.poll_factory();
    assert!(
        app.factory
            .store
            .runs
            .iter()
            .all(|r| r.status == RunStatus::Failed)
    );
}

#[test]
fn stale_jira_poll_keeps_board_data_but_can_only_create_a_draft() {
    let mut app = fixture();
    let config = &mut app.factory.store.triggers.jira;
    config.enabled = true;
    config.auto_launch = true;
    config.project_key = "QA".into();
    let origin = app.factory_launch_context(&app.agents.active).unwrap();
    app.client = Some(rpc::Client::stub());
    app.handle_factory_host_result(HostJobResult::JiraPollDone {
        cwd: "/fixture/repo".into(),
        origin: Some(Box::new(origin)),
        result: Ok(vec![(
            crate::jira::Ticket {
                key: "QA-1".into(),
                url: "https://example.invalid/QA-1".into(),
            },
            crate::jira::Status {
                summary: "A stale query".into(),
                status: "In Progress".into(),
                ..Default::default()
            },
        )]),
    });
    assert_eq!(app.factory.jira_board_tickets.len(), 1);
    assert_eq!(app.factory.store.intents[0].status, IntentStatus::Draft);
    assert!(app.factory.admissions.is_empty());
    app.poll_factory();
    assert!(app.factory.store.runs.is_empty());
}

#[test]
fn changed_source_model_is_not_a_new_stage_launch_authority() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Understand);
    app.state.model = "another".into();
    app.advance_factory_run(&id, false);
    assert!(app.factory.store.runs[0].stages[0].agent_id.is_none());
    assert!(
        app.factory.store.runs[0]
            .error
            .as_deref()
            .unwrap()
            .contains("No model was substituted")
    );
    assert_eq!(app.agents.nodes.len(), 1);
    assert!(app.factory.host_rx.is_empty());
}

#[test]
fn saturated_stage_dequeue_checks_pinned_transport_source_and_current_assignment() {
    for invalid in [
        "disconnect",
        "replacement",
        "session",
        "model",
        "run removed",
        "cancelled",
        "stage reassigned",
        "permission",
        "storage",
    ] {
        let mut app = fixture();
        app.prefs.agent_concurrency = 1;
        let first = run(&mut app, Capability::Understand);
        app.launch_capability_agent(&first, 0);
        let blocker = worker(&app, &first);
        assert!(app.agents.nodes[&blocker].launch.is_some());
        let second = run(&mut app, Capability::Build);
        app.launch_capability_agent(&second, 0);
        let queued = worker(&app, &second);
        assert!(app.agents.nodes[&queued].launch.is_none());
        match invalid {
            "disconnect" => app.connected = false,
            "replacement" => app.client = Some(rpc::Client::stub()),
            "session" => app.state.session_id = Some("reused".into()),
            "model" => app.state.model = "another".into(),
            "run removed" => {
                app.agents.factory_runs.remove(&second);
            }
            "cancelled" => app.factory.store.runs[1].status = RunStatus::Cancelled,
            "stage reassigned" => {
                app.factory.store.runs[1].stages[0].agent_id = Some(blocker.clone())
            }
            "permission" => {
                app.agents
                    .nodes
                    .get_mut(&app.agents.active)
                    .unwrap()
                    .permission = Some(PermissionMode::DontAsk)
            }
            _ => app.factory.storage_error = Some("Failed to save".into()),
        }
        app.stop_agent_tree(&blocker);
        app.start_waiting_agents();
        let node = &app.agents.nodes[&queued];
        assert!(
            node.launch.is_none() && node.stopped && node.failure.is_some(),
            "{invalid}"
        );
        assert!(app.agents.parked[&queued].client.is_none());
    }
}

#[test]
fn queued_refiner_cannot_borrow_a_replacement_connection_in_an_unsaved_chat() {
    let mut app = fixture();
    app.prefs.agent_concurrency = 1;
    let first = run(&mut app, Capability::Understand);
    app.launch_capability_agent(&first, 0);
    let blocker = worker(&app, &first);
    app.factory.draft.raw_intake = "Synthetic intake".into();
    app.start_intent_structuring();
    let queued = app.factory.draft.refining_agent.clone().unwrap();
    assert!(app.agents.nodes[&queued].launch.is_none());
    app.client = Some(rpc::Client::stub());
    app.stop_agent_tree(&blocker);
    app.start_waiting_agents();
    assert!(app.agents.nodes[&queued].stopped);
    assert!(
        app.agents.nodes[&queued].launch.is_none() && app.agents.parked[&queued].client.is_none()
    );
}

#[test]
fn factory_gate_denies_missing_conflicting_or_wrong_verdict() {
    for (cap, text) in [
        (Capability::Evaluate, ""),
        (Capability::Evaluate, "All fine."),
        (Capability::Secure, "VERDICT: PASS"),
        (
            Capability::Secure,
            "SECURITY_VERDICT: FAIL\nSECURITY_VERDICT: PASS",
        ),
    ] {
        let mut app = fixture();
        let id = run(&mut app, cap);
        app.launch_capability_agent(&id, 0);
        let aid = worker(&app, &id);
        let chat = app.agents.parked.get_mut(&aid).unwrap();
        chat.state.pending = false;
        chat.state.messages.push(Message {
            role: "assistant".into(),
            text: text.into(),
            ..Default::default()
        });
        app.agents.nodes.get_mut(&aid).unwrap().settled = true;
        app.poll_factory();
        assert_eq!(app.factory.store.runs[0].status, RunStatus::NeedsHuman);
        assert_eq!(app.factory.store.runs[0].current_stage_idx, 0);
    }
    assert!(explicit_pass("Evidence follows.\nVERDICT: PASS", "VERDICT"));
    for (artifact, reason) in [
        ("No final line", "did not report a verdict"),
        ("SECURITY_VERDICT: FAIL", "reported a failing verdict"),
        (
            "SECURITY_VERDICT: FAIL\nSECURITY_VERDICT: PASS",
            "more than one verdict",
        ),
        ("SECURITY_VERDICT: MAYBE", "unrecognized format"),
    ] {
        assert!(
            verdict_review_reason(Capability::Secure, artifact)
                .unwrap()
                .contains(reason)
        );
        assert!(!explicit_pass(artifact, "SECURITY_VERDICT"));
    }
    assert_eq!(
        verdict_review_reason(Capability::Secure, "SECURITY_VERDICT: PASS"),
        None
    );
}

#[test]
fn failed_security_intake_can_retry_but_cannot_be_approved_or_skip_to_build() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Secure);
    app.factory.store.runs[0]
        .stages
        .push(orchestrator::StageExecution::pending(Capability::Build));
    app.launch_capability_agent(&id, 0);
    let first = worker(&app, &id);
    let chat = app.agents.parked.get_mut(&first).unwrap();
    chat.state.pending = false;
    chat.state.messages.push(Message {
        role: "assistant".into(),
        text: "The evidence page required sign-in.\nSECURITY_VERDICT: FAIL".into(),
        ..Default::default()
    });
    app.agents.nodes.get_mut(&first).unwrap().settled = true;
    app.poll_factory();
    assert!(app.factory.store.runs[0].failed_review());
    app.approve_factory_gate(&id, true, "Ignore this".into());
    app.request_factory_revision(&id, "Skip the intake".into());
    assert!(app.factory.store.runs[0].failed_review());
    assert_eq!(app.factory.store.runs[0].current_stage_idx, 0);

    app.retry_factory_review(&id, "Sign-in is complete; read the original page.");
    let retried = &app.factory.store.runs[0];
    assert_eq!(retried.current_stage_idx, 0);
    assert_eq!(retried.stages[1].status, StageStatus::Pending);
    assert_ne!(retried.stages[0].agent_id.as_deref(), Some(first.as_str()));
    assert_eq!(retried.gate_history[0].approved, Some(false));
    assert!(
        retried
            .revision_feedback
            .as_deref()
            .unwrap()
            .contains("Sign-in is complete")
    );
    assert!(
        retried
            .revision_feedback
            .as_deref()
            .unwrap()
            .contains("required sign-in")
    );
}

#[test]
fn factory_does_not_read_stop_or_replay_stale_workers_or_late_host_results() {
    for restart in [false, true] {
        let mut app = fixture();
        let id = run(&mut app, Capability::Secure);
        let root = app.agents.active.clone();
        let stage = &mut app.factory.store.runs[0].stages[0];
        stage.status = StageStatus::Running;
        stage.agent_id = Some(root.clone());
        if restart {
            app.agents.factory_runs.clear();
        }
        app.state.messages.push(Message {
            role: "assistant".into(),
            text: "SECURITY_VERDICT: PASS".into(),
            ..Default::default()
        });
        app.poll_factory();
        assert_eq!(app.factory.store.runs[0].status, RunStatus::Failed);
        assert!(app.factory.store.runs[0].stages[0].artifact.is_empty());
        assert_eq!(app.agents.nodes.len(), 1);
        // Simulate cancellation of an in-flight host operation on a historical ID.
        app.factory.store.runs[0].status = RunStatus::Running;
        app.factory.pending_host_runs.insert(id.clone());
        app.cancel_factory_run(&id);
        app.handle_factory_host_result(HostJobResult::WorktreeReady {
            run_id: id,
            result: Err("stale result".into()),
        });
        assert_eq!(app.factory.store.runs[0].status, RunStatus::Cancelled);
        assert!(app.factory.store.runs[0].worktree.is_none());
        assert!(!app.agents.nodes[&root].stopped);
    }
}

#[test]
fn missing_host_result_releases_only_its_lane_and_never_replays_an_unknown_action() {
    let mut app = fixture();
    let lost = run(&mut app, Capability::Release);
    let other = run(&mut app, Capability::Evaluate);
    let (tx, rx) = mpsc::channel();
    let (_still_running, other_rx) = mpsc::channel();
    app.factory
        .pending_host_runs
        .extend([lost.clone(), other.clone()]);
    app.factory.host_rx.push((Some(lost.clone()), rx));
    app.factory.host_rx.push((Some(other.clone()), other_rx));
    drop(tx);
    let (jira_tx, jira_rx) = mpsc::channel();
    app.factory.jira_poll_in_flight = true;
    app.factory.host_rx.push((None, jira_rx));
    drop(jira_tx);
    app.poll_factory();
    app.poll_factory();
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Failed);
    assert!(
        app.factory.store.runs[0]
            .error
            .as_ref()
            .unwrap()
            .contains("outcome is unknown")
    );
    assert_eq!(app.factory.store.runs[1].status, RunStatus::Running);
    assert!(!app.factory.pending_host_runs.contains(&lost));
    assert!(app.factory.pending_host_runs.contains(&other));
    assert_eq!(app.factory.host_rx.len(), 1);
    assert!(!app.factory.jira_poll_in_flight);
    assert!(app.factory.jira_board_error.is_some());
    assert_eq!(app.agents.nodes.len(), 1);
}

#[test]
fn factory_disconnect_before_settle_does_not_accept_partial_verdict() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Secure);
    app.launch_capability_agent(&id, 0);
    let aid = worker(&app, &id);
    let (client, events) = rpc::Client::stub_with_events();
    let chat = app.agents.parked.get_mut(&aid).unwrap();
    chat.client = Some(client);
    chat.state.messages.push(Message {
        role: "assistant".into(),
        text: "SECURITY_VERDICT: PASS".into(),
        ..Default::default()
    });
    events.send(rpc::Event::Exited).unwrap();
    app.poll_other_agents();
    app.poll_background_tasks();
    app.poll_factory();
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Failed);
    assert!(app.factory.store.runs[0].review_required);
    assert!(app.factory.store.runs[0].stages[0].artifact.is_empty());
    assert_eq!(app.factory.store.runs[0].repairs_used, 0);
    assert!(
        app.factory.store.runs[0].stages[0]
            .error
            .as_deref()
            .unwrap()
            .contains("disconnected")
    );
}

#[test]
fn factory_missing_authority_at_human_gate_is_terminal_not_replayed() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Operate);
    app.factory.store.intents[0].operate_command = Some("fixture-only".into());
    app.advance_factory_run(&id, true);
    assert!(app.factory_host_consent_pending(&id));
    app.agents.factory_runs.clear();
    app.poll_factory();
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Failed);
    assert!(app.factory.store.runs[0].pending_gate.is_none());
    assert!(app.factory.host_rx.is_empty());
}

#[test]
fn factory_cannot_route_a_recipe_to_a_different_provider() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Understand);
    let error = app
        .spawn_factory_worker(
            FactoryWorkerOwner::Stage {
                run_id: id,
                stage_idx: 0,
            },
            "Fixture",
            "No substitution",
            "read-only",
            Path::new("/fixture/repo"),
            Some("other/provider".into()),
        )
        .unwrap_err();
    assert!(error.contains("No model was substituted"));
    assert_eq!(app.agents.nodes.len(), 1);
}

#[test]
fn mismatched_stage_policy_cannot_start_a_worker_or_host_action() {
    use crate::factory::governance::PermissionScope;
    for (cap, scope) in [
        (Capability::Build, PermissionScope::ReadOnly),
        (Capability::Evaluate, PermissionScope::WorktreeWrite),
        (Capability::Release, PermissionScope::ReadOnly),
    ] {
        let mut app = fixture();
        let id = run(&mut app, cap);
        app.factory
            .store
            .policy
            .capability_permissions
            .insert(cap, scope);
        app.advance_factory_run(&id, true);
        assert_eq!(app.factory.store.runs[0].status, RunStatus::Failed);
        assert!(
            app.factory.store.runs[0]
                .error
                .as_ref()
                .unwrap()
                .contains("configured permissions")
        );
        assert_eq!(app.agents.nodes.len(), 1);
        assert!(app.factory.host_rx.is_empty());
    }
}

#[test]
fn factory_host_approval_is_separate_scoped_and_one_use() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Operate);
    app.factory.store.intents[0].operate_command = Some("fixture-original".into());
    app.advance_factory_run(&id, true); // even an approved stage gate is not shell consent
    assert!(app.factory_host_consent_pending(&id));
    assert_eq!(app.factory.store.runs[0].status, RunStatus::NeedsHuman);
    app.factory.store.intents[0].operate_command = Some("fixture-changed".into());
    app.approve_factory_gate(&id, false, String::new());
    assert!(
        app.factory.store.runs[0]
            .pending_gate
            .as_ref()
            .unwrap()
            .reason
            .contains("fixture-changed")
    );
    assert!(app.factory_host_consent_pending(&id));
    app.approve_factory_gate(&id, false, String::new());
    assert!(!app.factory_host_consent_pending(&id));
    assert!(
        app.factory.host_rx.is_empty(),
        "no host shell runs in tests"
    );
}

#[test]
fn factory_refiner_requires_explicit_model_and_uses_target_repo() {
    let mut app = fixture();
    app.factory.draft.target_repo = Some("/fixture/other-repo".into());
    app.factory.draft.raw_intake = "Make a synthetic intent".into();
    app.state.provider.clear();
    app.start_intent_structuring();
    assert!(app.factory.draft.refining_agent.is_none());
    assert!(
        app.factory
            .draft
            .error
            .as_deref()
            .unwrap()
            .contains("provider/model")
    );
    app.state.provider = "test".into();
    app.start_intent_structuring();
    let id = app.factory.draft.refining_agent.as_deref().unwrap();
    assert!(app.owns_factory_worker(id, &FactoryWorkerOwner::Refiner));
    assert_eq!(app.agents.nodes[id].cwd, Path::new("/fixture/other-repo"));
    let original = id.to_owned();
    assert!(
        app.submit_factory_intent(true)
            .unwrap_err()
            .contains("refiner")
    );
    app.send_session_to_factory("Another chat".into(), std::env::temp_dir(), None, None);
    assert_eq!(app.factory.draft.raw_intake, "Make a synthetic intent");
    assert_eq!(app.factory.draft.refining_agent.as_ref(), Some(&original));
    assert!(app.factory.draft.open);
    assert!(app.factory.store.runs.is_empty());
    app.cancel_intent_structuring();
}
