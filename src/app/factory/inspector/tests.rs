//! No external work: stub Pi RPC, in-memory Factory store, no host jobs or provider calls.
use super::*;
use crate::app::settings::PermissionMode;
use crate::factory::intent::{Capability, Intent, IntentStatus};
use crate::factory::orchestrator::FactoryRun;

pub(in crate::app::factory) fn fixture() -> Pui {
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
    app.factory.open = true;
    app
}

pub(in crate::app::factory) fn stage_run(app: &mut Pui) -> (String, String) {
    let mut blueprint = crate::factory::intent::builtin_blueprints().remove(0);
    blueprint.capabilities = vec![Capability::Understand];
    let mut intent = Intent::new(
        "Webhook retries",
        "Synthetic",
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
    app.advance_factory_run(&id, false);
    let aid = app.factory.store.runs[0].stages[0]
        .agent_id
        .clone()
        .expect("stage worker");
    (id, aid)
}

fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(t) => out.push((
            t.galley.job.text.clone(),
            egui::Rect::from_min_size(t.pos, t.galley.size()),
        )),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

fn frame(
    ctx: &egui::Context,
    app: &mut Pui,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 2600.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            app.top_bar(ctx);
            app.factory_panel(ctx);
        },
    );
    let mut found = Vec::new();
    for s in &out.shapes {
        texts(&s.shape, &mut found);
    }
    found
}

fn click(ctx: &egui::Context, app: &mut Pui, label: &str) -> Vec<(String, egui::Rect)> {
    let shown = frame(ctx, app, Vec::new());
    let pos = shown
        .iter()
        .find(|(t, _)| t == label)
        .unwrap_or_else(|| {
            panic!(
                "{label:?} not rendered: {:?}",
                shown.iter().map(|t| &t.0).collect::<Vec<_>>()
            )
        })
        .1
        .center();
    click_at(ctx, app, pos)
}

fn click_at(ctx: &egui::Context, app: &mut Pui, pos: egui::Pos2) -> Vec<(String, egui::Rect)> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(ctx, app, vec![egui::Event::PointerMoved(pos), button(true)]);
    frame(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), button(false)],
    );
    frame(ctx, app, Vec::new())
}

fn has(shown: &[(String, egui::Rect)], needle: &str) -> bool {
    shown.iter().any(|(t, _)| t.contains(needle))
}

#[test]
fn stage_inspect_stays_in_factory_and_renders_styled_task_and_output() {
    for mode in [theme::Theme::Light, theme::Theme::Dark] {
        let mut app = fixture();
        let ctx = app.ctx.clone();
        theme::install(&ctx);
        mode.apply(&ctx);
        let root = app.agents.active.clone();
        let (run_id, aid) = stage_run(&mut app);
        app.agents
            .nodes
            .get_mut(&aid)
            .unwrap()
            .task
            .push_str("\nPRIVATE_BOOTSTRAP_DO_NOT_DISPLAY");
        app.agents
            .parked
            .get_mut(&aid)
            .unwrap()
            .state
            .messages
            .push(protocol::Message {
                role: "assistant".into(),
                text: "### Findings\n\n- **Retry** budget is unbounded.".into(),
                tools: vec![protocol::Tool {
                    name: "read".into(),
                    finished: true,
                    output: "PRIVATE_TOOL_OUTPUT_DO_NOT_DISPLAY".into(),
                    ..Default::default()
                }],
                ..Default::default()
            });
        app.factory.floor_kanban = false;
        app.factory.selected_run = Some(run_id.clone());
        app.factory.draft.raw_intake = "keep me".into();

        let _ = frame(&ctx, &mut app, Vec::new());
        let inspect_pos = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("factory-step-inspect-rect")))
            .expect("inspect worker icon button")
            .center();
        for pressed in [true, false] {
            let _ = frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::PointerMoved(inspect_pos),
                    egui::Event::PointerButton {
                        pos: inspect_pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let shown = frame(&ctx, &mut app, Vec::new());
        assert!(
            app.factory.open,
            "Inspect must keep Software Factory open ({mode:?})"
        );
        assert!(
            !app.background_tasks.open,
            "no foreground Background tasks pane"
        );
        assert_eq!(app.agents.active, root, "inspection never switches chats");
        let inspector = app.factory.inspector.as_ref().expect("inspector opened");
        assert_eq!(inspector.agent_id, aid);
        assert!(has(&shown, "Worker output"));
        assert!(
            has(&shown, "Connecting"),
            "actual live status shown: {shown:?}"
        );
        assert!(
            shown
                .iter()
                .any(|(t, r)| t == "Webhook retries" && r.left() > 900.)
                && shown
                    .iter()
                    .any(|(t, r)| t == "Webhook retries" && r.left() < 600.)
                && !has(&shown, "PRIVATE_BOOTSTRAP_DO_NOT_DISPLAY"),
            "Public assignment is styled in the right pane alongside its source task; the full worker prompt is never rendered: {shown:?}"
        );
        assert!(
            shown.iter().any(|(t, _)| t == "Findings"),
            "output heading styled"
        );
        assert!(
            !has(&shown, "### Findings") && !has(&shown, "# Webhook retries"),
            "no raw Markdown"
        );
        assert!(has(&shown, "Cancel run…"));
        assert!(has(&shown, "read 1 file"));
        for forbidden in [
            "Tool call",
            "Tool result",
            "PRIVATE_TOOL_OUTPUT_DO_NOT_DISPLAY",
            "Ask a question",
            "Request a change",
            "Message Factory…",
        ] {
            assert!(
                !has(&shown, forbidden),
                "unexpected worker-view content: {forbidden}"
            );
        }

        let close_pos = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("factory-drawer-close-rect")))
            .expect("drawer close button")
            .center();
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::PointerMoved(close_pos),
                    egui::Event::PointerButton {
                        pos: close_pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.factory.inspector.is_none());
        assert!(app.factory.open);
        assert_eq!(app.factory.tab, FactoryTab::Floor);
        assert_eq!(app.factory.selected_run.as_deref(), Some(run_id.as_str()));
        assert_eq!(app.factory.draft.raw_intake, "keep me");
        assert!(!app.agents.nodes[&aid].stopped, "Back never stops work");
    }
}

#[test]
fn refiner_inspect_stays_in_factory_preserves_draft_and_cancels_only_its_worker() {
    let mut app = fixture();
    let ctx = app.ctx.clone();
    theme::install(&ctx);
    let root = app.agents.active.clone();
    app.factory.tab = FactoryTab::Queue;
    app.factory.draft.reset(
        crate::factory::intent::AutonomyMode::GateOnRelease,
        8.0,
        &[],
    );
    app.factory.draft.raw_intake = "Add idempotency keys".into();
    app.factory.draft.title = "Draft title".into();
    app.start_intent_structuring();
    let aid = app
        .factory
        .draft
        .refining_agent
        .clone()
        .expect("refiner launched");

    let shown = click(&ctx, &mut app, "Inspect worker");
    assert!(app.factory.open && !app.background_tasks.open);
    assert_eq!(app.agents.active, root);
    assert!(matches!(
        app.factory.inspector.as_ref().unwrap().owner,
        FactoryWorkerOwner::Refiner
    ));
    assert!(has(&shown, "AI intent refiner"));
    assert!(
        has(&shown, "No output yet"),
        "useful empty state: {shown:?}"
    );

    click(&ctx, &mut app, "Cancel structuring");
    assert!(app.agents.nodes[&aid].stopped);
    assert!(app.factory.draft.refining_agent.is_none());
    assert_eq!(app.factory.draft.title, "Draft title", "draft preserved");
    let shown = frame(&ctx, &mut app, Vec::new());
    assert!(has(&shown, "Stopped"));
    assert!(!has(&shown, "Cancel structuring"));
    let close_pos = ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("factory-drawer-close-rect")))
        .expect("drawer close button")
        .center();
    for pressed in [true, false] {
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(close_pos),
                egui::Event::PointerButton {
                    pos: close_pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(app.factory.tab, FactoryTab::Queue);
    assert!(app.factory.draft.open);
}

#[test]
fn waiting_worker_can_be_answered_only_explicitly_and_never_routes() {
    let mut app = fixture();
    let ctx = app.ctx.clone();
    theme::install(&ctx);
    let (run_id, aid) = stage_run(&mut app);
    let dialog = json!({"type":"extension_ui_request","method":"confirm","id":"perm-1",
        "title":"Allow bash?","message":"Run a command\n{\"command\":\"ls\"}\n\nApprove this call only."});
    app.agents
        .parked
        .get_mut(&aid)
        .unwrap()
        .state
        .dialogs
        .push_back(dialog);
    app.open_factory_inspector(
        FactoryWorkerOwner::Stage {
            run_id: run_id.clone(),
            stage_idx: 0,
        },
        aid.clone(),
    );
    let shown = frame(&ctx, &mut app, Vec::new());
    assert!(has(&shown, "Waiting for input"));
    assert!(
        has(&shown, "Waiting for approval: Allow bash?"),
        "{shown:?}"
    );
    assert!(has(&shown, "Use Cancel run to stop it safely"));
    assert!(has(&shown, "Allow once") && has(&shown, "Deny"));
    assert!(!has(&shown, "Always allow"), "scope is the request's own");
    assert_eq!(
        app.agents.parked[&aid].state.dialogs.len(),
        1,
        "showing the request answers nothing"
    );

    // Stage Cancel uses a Quiet Mac confirmation; declining keeps the run.
    click(&ctx, &mut app, "Cancel run…");
    assert!(app.factory.inspector.as_ref().unwrap().confirm_cancel);
    let shown = click(&ctx, &mut app, "Keep running");
    assert!(!app.factory.inspector.as_ref().unwrap().confirm_cancel);
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Running);
    assert!(has(&shown, "Worker output"));
    click(&ctx, &mut app, "Cancel run…");
    click(&ctx, &mut app, "Cancel run");
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Cancelled);
    assert!(app.agents.nodes[&aid].stopped);

    // Queued: no live process yet.
    app.agents.nodes.get_mut(&aid).unwrap().stopped = false;
    app.agents.nodes.get_mut(&aid).unwrap().launch = None;
    app.agents
        .parked
        .get_mut(&aid)
        .unwrap()
        .state
        .dialogs
        .clear();
    let shown = frame(&ctx, &mut app, Vec::new());
    assert!(
        has(&shown, "Queued · waiting for a worker slot"),
        "{shown:?}"
    );
    assert!(has(&shown, "Output appears here once the worker starts"));
    assert!(
        !has(&shown, "Cancel run…"),
        "cancelled run cannot be cancelled again"
    );

    // Ownership change/missing worker: unavailable, never another worker's content.
    app.agents.nodes.get_mut(&aid).unwrap().factory_owner = Some(FactoryWorkerOwner::Refiner);
    let shown = frame(&ctx, &mut app, Vec::new());
    assert!(has(&shown, "This worker is no longer available."));
    assert!(!has(&shown, "Pui Software Factory"), "no task leaked");
    app.factory.inspector = None;
    app.open_factory_inspector(
        FactoryWorkerOwner::Stage {
            run_id,
            stage_idx: 0,
        },
        aid,
    );
    assert!(
        app.factory.inspector.is_none(),
        "non-owned worker is never opened"
    );
    assert!(app.factory.error.is_some());
}

#[test]
fn chat_header_and_narrow_keyboard_back_preserve_the_task_and_factories_draft() {
    let mut app = fixture();
    let ctx = app.ctx.clone();
    theme::install(&ctx);
    let (_, aid) = stage_run(&mut app);
    let root = app.agents.active.clone();
    frame(&ctx, &mut app, vec![]);
    let rect = ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::new(("factory-toolbar", "Orchestrator"))))
        .unwrap();
    let shown = click_at(&ctx, &mut app, rect.center());
    assert!(has(&shown, "Factory orchestrator"));
    assert!(
        ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("factory-step-inspect-rect")))
            .is_some(),
        "step inspect icon button must remain visible alongside orchestrator"
    );
    let task = app.factory.desk.selected.clone();
    app.factory.draft.title = "untouched".into();
    let key = app.root_address(&app.factory.store.runs[0], 0).unwrap();
    app.open_address(key);
    let narrow = |app: &mut Pui, events| {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(390., 844.),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.factory_panel(ctx),
        );
        let mut out = Vec::new();
        for s in &output.shapes {
            texts(&s.shape, &mut out)
        }
        out
    };
    let shown = narrow(&mut app, vec![]);
    assert!(has(&shown, "Worker output"));
    assert!(!has(&shown, "Message Factory…"));
    assert!(
        !has(&shown, "Connect tasks…") && !shown.iter().any(|(t, _)| t == "Software Factory"),
        "narrow view does not leave underlying task actions active"
    );
    let shown = narrow(
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.factory.inspector.is_none() && !has(&shown, "Worker output"));
    assert!(has(&shown, "Tasks") || has(&shown, "Webhook retries"));
    assert_eq!(app.factory.desk.selected, task);
    assert_eq!(app.factory.draft.title, "untouched");
    assert_eq!(app.agents.active, root);
    assert!(!app.agents.nodes[&aid].stopped);
}

#[test]
fn inspector_markdown_drops_internal_and_local_links() {
    let open = |url: &str| egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab(url));
    let mut commands = vec![
        open("#agent/agent-1"),
        open("#agent/agent-2"),
        open("#terminal/term-1"),
        open("file:///etc/passwd"),
        open("src/main.rs"),
        open("http://localhost:3000"),
        open("https://github.com/a/b/pull/1"),
        open("mailto:dev@example.com"),
    ];
    retain_external_links(&mut commands, 1);
    let urls: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            egui::OutputCommand::OpenUrl(u) => Some(u.url.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        urls,
        [
            "#agent/agent-1",
            "https://github.com/a/b/pull/1",
            "mailto:dev@example.com"
        ]
    );
    let (preview, truncated) = task_preview(&format!("```bash\n{}\n", "x\n".repeat(900)));
    assert!(truncated && preview.matches("```").count() % 2 == 0);
}
