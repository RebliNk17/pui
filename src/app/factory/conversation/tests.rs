//! Real native controller/adapter protocol exercised with managed workers and stub transports only.
use super::*;
use crate::app::factory::inspector::tests::{fixture, stage_run};
use crate::factory::attachments;

fn live() -> (
    Pui,
    Address,
    std::sync::mpsc::Sender<rpc::Event>,
    std::sync::mpsc::Receiver<Value>,
) {
    let mut a = fixture();
    let (_, id) = stage_run(&mut a);
    let key = a.root_address(&a.factory.store.runs[0], 0).unwrap();
    let (client, events, commands) = rpc::Client::stub_with_commands();
    let c = a.agents.parked.get_mut(&id).unwrap();
    c.client = Some(client);
    c.connected = true;
    c.state.provider = "test".into();
    c.state.model = "chosen".into();
    c.state.commands.push(protocol::SlashCommand {
        name: "pui-factory-question-v1".into(),
        description: None,
    });
    (a, key, events, commands)
}
fn claim(nonce: &str) -> Value {
    json!({"type":"extension_ui_request","method":"input","title":"Pui Factory question v1","id":"claim-fixture","placeholder":nonce})
}
fn reply(nonce: &str, text: &str) -> Value {
    json!({"type":"extension_ui_request","method":"setStatus","statusKey":"pui-factory-answer-v1","statusText":json!({"nonce":nonce,"model":"test/chosen","text":text}).to_string()})
}
fn next_nonce(commands: &std::sync::mpsc::Receiver<Value>) -> String {
    let cmd = commands.try_recv().expect("explicit command");
    assert_eq!(cmd["type"], "prompt");
    cmd["message"]
        .as_str()
        .unwrap()
        .strip_prefix("/pui-factory-question-v1 ")
        .unwrap()
        .to_owned()
}

#[test]
fn exact_worker_rendezvous_real_rpc_routes_only_public_record_and_never_verifies() {
    let (mut a, key, events, commands) = live();
    let root = a.agents.active.clone();
    let id = key.target();
    a.factory.store.runs[0].stages[0].capability = Capability::Evaluate;
    let mut h = AcceptanceCriterion::new("hold", "HIDDEN_HOLDOUT", None);
    h.holdout = true;
    a.factory.store.intents[0].acceptance_criteria.push(h);
    let state = &mut a.agents.parked.get_mut(id).unwrap().state;
    for role in ["system", "developer", "user"] {
        state.messages.push(protocol::Message {
            role: role.into(),
            text: "HIDDEN_INTERNAL".into(),
            ..Default::default()
        });
    }
    state.messages.push(protocol::Message {
        role: "assistant".into(),
        thinking: "HIDDEN_REASONING".into(),
        text: "Public findings".into(),
        tools: vec![protocol::Tool {
            name: "read".into(),
            args: "HIDDEN_ARGUMENT".into(),
            finished: true,
            output: "HIDDEN_TOOL_BODY".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    a.factory_query(&format!("Ask worker {} about the findings", key.task));
    let nonce = next_nonce(&commands);
    assert_eq!(nonce.len(), 36);
    assert_eq!(a.factory.conversation.pending.len(), 1);
    assert!(
        a.factory_conversation_rpc(&claim(&nonce)),
        "wrong foreground agent cannot claim a worker ticket"
    );
    assert!(!a.factory.conversation.pending[&nonce].claimed);
    events.send(rpc::Event::Record(claim(&nonce))).unwrap();
    a.poll_other_agents();
    assert_eq!(a.agents.active, root);
    let cmd = commands
        .try_iter()
        .find(|c| c["type"] == "extension_ui_response")
        .expect("adapter got its question");
    let data: Value = serde_json::from_str(cmd["value"].as_str().unwrap()).unwrap();
    assert_eq!(data["model"], "test/chosen");
    assert!(data["record"].as_str().unwrap().contains("Public findings"));
    assert!(!data.to_string().contains("HIDDEN_"));
    assert!(
        data["record"]
            .as_str()
            .unwrap()
            .contains("Tool result: read · completed")
    );
    events.send(rpc::Event::Record(claim(&nonce))).unwrap();
    a.poll_other_agents();
    assert!(
        commands
            .try_iter()
            .any(|c| c["type"] == "extension_ui_response" && c["value"] == "null")
    );
    events
        .send(rpc::Event::Record(reply(
            &nonce,
            "Independent question answer",
        )))
        .unwrap();
    a.poll_other_agents();
    let t = a.factory.store.conversations.turns.last().unwrap();
    assert!(t.answered);
    assert_eq!(t.answer, "Independent question answer");
    assert_eq!(t.address.as_ref(), Some(&key));
    assert!(t.workspace);
    assert!(a.factory.conversation.pending.is_empty());
    events
        .send(rpc::Event::Record(reply(&nonce, "duplicate")))
        .unwrap();
    a.poll_other_agents();
    assert_eq!(
        a.factory.store.conversations.turns.last().unwrap().answer,
        "Independent question answer"
    );
    a.poll_factory();
    let stage = &a.factory.store.runs[0].stages[0];
    assert_eq!(stage.status, StageStatus::Running);
    assert!(stage.artifact.is_empty());
    assert!(
        !a.agents.parked[id]
            .state
            .messages
            .iter()
            .any(|m| m.text.contains("Independent question answer"))
    );
    assert!(a.factory.store.runs[0].pending_gate.is_none());
}
#[test]
fn changed_attempt_permissions_dialogs_and_dead_nodes_never_retarget_or_revive() {
    let (mut a, key, events, commands) = live();
    let id = key.target().to_string();
    a.ask_address(key.clone(), "Progress?", false);
    let nonce = next_nonce(&commands);
    events.send(rpc::Event::Record(claim(&nonce))).unwrap();
    a.poll_other_agents();
    let _ = commands.try_iter().count();
    a.factory.store.runs[0].stages[0].attempt += 1;
    events
        .send(rpc::Event::Record(reply(&nonce, "STALE_WRONG_ANSWER")))
        .unwrap();
    a.poll_other_agents();
    a.expire_factory_questions();
    assert!(a.factory.conversation.pending.is_empty());
    assert!(
        !serde_json::to_string(&a.factory.store.conversations)
            .unwrap()
            .contains("STALE_WRONG_ANSWER")
    );
    a.ask_address(key.clone(), "After retry?", false);
    assert!(commands.try_recv().is_err());
    a.factory.store.runs[0].stages[0].attempt = key.attempt;
    a.agents.nodes.get_mut(&a.agents.active).unwrap().permission =
        Some(settings::PermissionMode::Plan);
    a.ask_address(key.clone(), "After revoke?", false);
    assert!(commands.try_recv().is_err());
    a.agents.nodes.get_mut(&a.agents.active).unwrap().permission =
        Some(settings::PermissionMode::Manual);
    a.agents
        .parked
        .get_mut(&id)
        .unwrap()
        .state
        .dialogs
        .push_back(json!({"title":"Allow release?"}));
    a.ask_address(key.clone(), "Approve?", false);
    assert!(commands.try_recv().is_err());
    assert_eq!(a.agents.parked[&id].state.dialogs.len(), 1);
    a.agents.parked.get_mut(&id).unwrap().state.dialogs.clear();
    a.agents.parked.get_mut(&id).unwrap().client = None;
    a.agents.idle.dormant.insert(id.clone());
    a.ask_address(key, "Wake?", false);
    assert!(a.agents.parked[&id].client.is_none());
    assert!(a.agents.idle.dormant.contains(&id));
    assert!(
        a.factory
            .store
            .conversations
            .turns
            .last()
            .unwrap()
            .source
            .contains("Saved record")
    );
}
#[test]
fn same_named_descendants_require_each_parent_edge_and_saved_attempts_stay_distinct() {
    let (mut a, key, _, _) = live();
    let root = key.target().to_string();
    a.ultracode_ready = true;
    a.agents.nodes.get_mut(&root).unwrap().access = "workspace".into();
    a.agents.nodes.get_mut(&root).unwrap().permission = Some(settings::PermissionMode::Manual);
    let mut children = vec![];
    for detail in ["packages reviewed", "checks examined"] {
        let result=a.agent_control(&root,&json!({"action":"spawn_background","name":"same name","task":detail,"access":"read-only"})).unwrap();
        let id = result["agent_id"].as_str().unwrap().to_owned();
        let mut child = key.clone();
        child.path.push(id.clone());
        a.agents
            .parked
            .get_mut(&id)
            .unwrap()
            .state
            .messages
            .push(protocol::Message {
                role: "assistant".into(),
                text: detail.into(),
                ..Default::default()
            });
        children.push(child);
    }
    a.capture_factory_conversations();
    for (i, child) in children.iter().enumerate() {
        let rec = a.factory.store.conversations.record(child).unwrap();
        assert_eq!(rec.name, "same name");
        assert_eq!(
            rec.entries[0].text,
            ["packages reviewed", "checks examined"][i]
        );
    }
    let stale = &children[0];
    let id = stale.target();
    a.agents.nodes.get_mut(id).unwrap().parent = Some(a.agents.active.clone());
    assert!(!a.owns_address(stale));
    a.agents
        .parked
        .get_mut(id)
        .unwrap()
        .state
        .messages
        .push(protocol::Message {
            role: "assistant".into(),
            text: "OTHER_OWNER".into(),
            ..Default::default()
        });
    a.open_address(stale.clone());
    let snap = a.factory_inspector_snapshot().unwrap();
    assert_eq!(snap.entries[0].text, "packages reviewed");
    assert!(!snap.can_cancel);
    assert_eq!(snap.phase, super::super::inspector::Phase::Retained);
    a.factory.store.runs[0].stages[0].attempt += 1;
    let now = a.root_address(&a.factory.store.runs[0], 0).unwrap();
    assert_ne!(now, key);
    assert!(!a.owns_address(&key));
    let raw = serde_json::to_string(&a.factory.store).unwrap();
    let restored: FactoryStore = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        restored
            .conversations
            .record(stale)
            .unwrap()
            .address
            .attempt,
        key.attempt
    );
    assert!(!raw.contains("OTHER_OWNER"));
}
#[test]
fn proposals_keep_repository_verified_originals_rules_and_review_before_fresh_admission() {
    let (mut a, key, _, _) = live();
    let dir = std::env::temp_dir().join(format!("pui-factory-proposal-{}", uuid::Uuid::new_v4()));
    let repo = dir.join("source");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir(dir.join("store")).unwrap();
    a.factory.store_dir = Some(dir.join("store"));
    a.factory.store.runs[0].repo = repo.clone();
    let i = &mut a.factory.store.intents[0];
    i.repo = repo.clone();
    i.design_rules = "Use native controls".into();
    i.non_goals = "Do not deploy".into();
    i.constraints = "Offline only".into();
    attachments::add_bytes(
        &mut i.attachments,
        "PRD.md",
        (&b"original bytes"[..]).into(),
    )
    .unwrap();
    attachments::save_originals(a.factory.store_dir.as_deref(), i).unwrap();
    a.factory_query(&format!(
        "Create a task: Review focus order for {}",
        key.task
    ));
    let id = a
        .factory
        .store
        .conversations
        .turns
        .last()
        .unwrap()
        .id
        .clone();
    a.factory.draft.open = true;
    a.factory.draft.title = "kept".into();
    assert!(a.review_chat_proposal(&id).is_err());
    assert_eq!(a.factory.draft.title, "kept");
    // Closing keeps the text, so it still must not be replaced.
    a.factory.draft.open = false;
    assert!(a.review_chat_proposal(&id).is_err());
    a.factory.draft = Default::default();
    a.review_chat_proposal(&id).unwrap();
    assert_eq!(a.factory.store.intents.len(), 1);
    let d = &a.factory.draft;
    assert_eq!(
        d.target_repo.as_deref(),
        Some(repo.canonicalize().unwrap().as_path())
    );
    assert_eq!(d.constraints, "Offline only");
    assert_eq!(d.non_goals, "Do not deploy");
    assert_eq!(d.design_rules, "Use native controls");
    assert_eq!(d.attachments[0].preview(), Some("original bytes"));
    assert_eq!(d.objective, format!("Review focus order for {}", key.task));
    assert!(!d.open_pr && d.holdout_lines.is_empty() && d.operate_command.is_empty());
    a.factory.draft.criteria_lines = "Focus sequence exercised".into();
    let new = a.submit_factory_intent(false).unwrap();
    assert_ne!(new, key.task);
    let reopened = FactoryStore::load_from(a.factory.store_dir.as_ref().unwrap()).unwrap();
    assert_eq!(
        reopened
            .conversations
            .turns
            .last()
            .unwrap()
            .created_task
            .as_ref(),
        Some(&new)
    );
    assert_eq!(
        reopened
            .intents
            .iter()
            .find(|i| i.id == key.task)
            .unwrap()
            .objective,
        "Synthetic"
    );
    assert_eq!(reopened.runs.len(), 1);
    assert_eq!(
        reopened
            .intents
            .iter()
            .find(|i| i.id == new)
            .unwrap()
            .follow_up_of
            .as_ref(),
        Some(&key.task)
    );
    assert!(a.review_chat_proposal(&id).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn workspace_clarifies_unknown_and_ambiguous_targets_and_reports_real_dependencies() {
    let (mut a, key, _, commands) = live();
    a.factory_query("Create a task: review the navigation");
    assert!(commands.try_recv().is_err());
    assert_eq!(a.factory.store.intents.len(), 1);
    assert_eq!(
        a.factory
            .store
            .conversations
            .turns
            .last()
            .unwrap()
            .proposal
            .as_deref(),
        Some("review the navigation")
    );
    let mut other = a.factory.store.intents[0].clone();
    other.id = "intent-another".into();
    other.active_run_id = None;
    other.status = IntentStatus::Draft;
    other
        .prerequisites
        .push(crate::factory::handoffs::TaskLink {
            source: key.task.clone(),
            milestone: IntentStatus::Shipped.into(),
            met: false,
        });
    a.factory.store.intents.push(other);
    for q in [
        "Ask worker intent-not-real for status",
        "Ask worker Webhook retries for an update",
    ] {
        a.factory_query(q);
        assert!(commands.try_recv().is_err());
    }
    a.factory_query("What's blocked?");
    let t = a.factory.store.conversations.turns.last().unwrap();
    assert!(t.answer.contains("intent-another"));
    assert!(t.answer.contains(&key.task));
    assert!(t.answer.contains("waiting for"));
    assert!(commands.try_recv().is_err());
}

#[test]
fn public_text_keeps_security_and_task_prose_while_redacting_real_secrets_in_place() {
    let prose = "Audited task-desk, flask-cors, and risk-level checks. Fixed password hashing and API key validation for Wiz CVE findings.";
    assert_eq!(public_text(prose, 500), prose);

    let with_thinking = "<thinking>private chain of thought</thinking> Public summary ready.";
    assert_eq!(public_text(with_thinking, 500), "Public summary ready.");

    let with_secrets = "Found ghp_1234567890abcdefghij123456 and AKIAIOSFODNN7EXAMPLE and sk-ant-api03-abcdefghijklmnop123456 and Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig and api_key=my_secret_value_12345 in fixture.";
    let cleaned = public_text(with_secrets, 500);
    assert!(cleaned.starts_with("Found [REDACTED]"));
    assert!(cleaned.ends_with("in fixture."));
    assert!(!cleaned.contains("ghp_123456"));
    assert!(!cleaned.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!cleaned.contains("sk-ant-api03"));
    assert!(!cleaned.contains("eyJhbGci"));
    assert!(!cleaned.contains("my_secret_value_12345"));

    let with_pem = "Header\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\nFooter";
    let cleaned_pem = public_text(with_pem, 500);
    assert!(cleaned_pem.contains("Header"));
    assert!(cleaned_pem.contains("[REDACTED PRIVATE KEY]"));
    assert!(cleaned_pem.contains("Footer"));
    assert!(!cleaned_pem.contains("MIIEpAIBAAKCAQEA"));
}
