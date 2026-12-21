//! Crash/transport failures are not negative code reviews and must never schedule Build.
use super::*;

#[test]
fn unknown_reviewer_exit_reserves_lane_without_build_retry_or_wrong_handoff() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Evaluate);
    let task_id = app.factory.store.runs[0].intent_id.clone();
    let build = orchestrator::StageExecution {
        status: StageStatus::Passed,
        attempt: 1,
        ..orchestrator::StageExecution::pending(Capability::Build)
    };
    app.factory.store.runs[0].stages.insert(0, build);
    app.factory.store.runs[0].current_stage_idx = 1;
    let t = Intent::new(
        "Follow up",
        "Manual review",
        "/fixture/repo".into(),
        "feature-delivery",
        2,
    );
    let target = t.id.clone();
    app.factory.store.intents.push(t);
    use crate::factory::handoffs::TaskState;
    for state in [TaskState::Interrupted, TaskState::Blocked] {
        app.connect_factory_tasks(&task_id, &target, state, false)
            .unwrap()
    }
    app.launch_capability_agent(&id, 1);
    let aid = app.factory.store.runs[0].stages[1]
        .agent_id
        .clone()
        .unwrap();
    let (client, events) = rpc::Client::stub_with_events();
    app.agents.parked.get_mut(&aid).unwrap().client = Some(client);
    events.send(rpc::Event::Exited).unwrap();
    app.poll_other_agents();
    app.poll_factory();
    let r = &app.factory.store.runs[0];
    assert_eq!(r.current_stage_idx, 1);
    assert_eq!(r.repairs_used, 0);
    assert!(r.review_required && r.unresolved_worker);
    assert_eq!(r.stages[1].status, StageStatus::Failed);
    assert_eq!(app.factory.active_lanes_count(), 1);
    let links = &app.factory.store.intents[1].prerequisites;
    assert!(!links[0].met && links[1].met);
    app.start_factory_run_for_intent(&task_id);
    assert_eq!(app.factory.store.runs.len(), 1);
    assert_eq!(app.agents.nodes.len(), 2);
}

#[test]
fn worker_dispatch_is_fenced_on_disk_even_if_transport_is_never_polled() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Understand);
    let tmp = std::env::temp_dir().join(format!(
        "pui-factory-dispatch-fence-{}",
        uuid::Uuid::new_v4()
    ));
    app.factory.store_dir = Some(tmp.clone());
    app.launch_capability_agent(&id, 0);
    let aid = worker(&app, &id);
    let reloaded = FactoryStore::load_from(&tmp).unwrap();
    let saved = &reloaded.runs[0];
    assert_eq!(saved.status, RunStatus::Running);
    assert_eq!(saved.stages[0].agent_id.as_deref(), Some(aid.as_str()));
    assert!(saved.review_checkpoint.is_none());
    let mut restored = fixture();
    restored.factory.store = reloaded;
    restored.poll_factory();
    assert_eq!(restored.agents.nodes.len(), 1);
    assert!(restored.factory.store.runs[0].unresolved_worker);
    assert!(restored.factory.host_rx.is_empty());
    std::fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn clean_settlement_then_eof_does_not_turn_a_completed_worker_into_repair() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Understand);
    app.launch_capability_agent(&id, 0);
    let aid = worker(&app, &id);
    let (client, events) = rpc::Client::stub_with_events();
    let chat = app.agents.parked.get_mut(&aid).unwrap();
    chat.client = Some(client);
    chat.state.pending = false;
    chat.state.messages.push(Message {
        role: "assistant".into(),
        text: "Final fixture output".into(),
        ..Default::default()
    });
    for ev in [
        rpc::Event::Record(json!({"type":"agent_settled","aborted":false})),
        rpc::Event::Error("Transport closed after the final reply".into()),
        rpc::Event::Exited,
    ] {
        events.send(ev).unwrap();
    }
    app.poll_other_agents();
    app.poll_factory();
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Shipped);
    assert_eq!(
        app.factory.store.runs[0].stages[0].artifact,
        "Final fixture output"
    );
}

#[test]
fn returning_to_build_archives_evidence_without_reusing_old_passes() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Evaluate);
    let r = &mut app.factory.store.runs[0];
    r.evidence.git_candidate = Some(("old-base".into(), "old-tree".into()));
    r.evidence.frozen_checks = Some(vec![]);
    r.evidence.scorecard.quality.status = assurance::GateStatus::Pass;
    r.stages[0].attempt = 2;
    retire_evidence(r);
    assert!(r.evidence.git_candidate.is_none());
    assert!(r.evidence.frozen_checks.is_none());
    assert_eq!(
        r.evidence.scorecard.quality.status,
        assurance::GateStatus::Pending
    );
    assert_eq!(r.evidence_history.len(), 1);
    assert_eq!(r.evidence_history[0].stage, 0);
    assert_eq!(r.evidence_history[0].attempt, 2);
    assert_eq!(
        r.evidence_history[0]
            .evidence
            .git_candidate
            .as_ref()
            .unwrap()
            .1,
        "old-tree"
    );
    assert_eq!(r.id, id);
}
