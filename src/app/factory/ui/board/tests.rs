use super::*;
use crate::factory::{
    intent::{Blueprint, builtin_blueprints},
    telemetry::AuditActor,
};
use std::path::PathBuf;

fn run_at(cap_idx: usize, status: RunStatus) -> FactoryRun {
    let intent = Intent::new(
        "Ship it",
        "Objective",
        PathBuf::from("/fixture"),
        "feature-delivery",
        1,
    );
    let bp: Blueprint = builtin_blueprints()
        .into_iter()
        .find(|b| b.capabilities.contains(&Capability::Operate))
        .unwrap_or_else(|| {
            let mut bp = builtin_blueprints().remove(0);
            bp.capabilities = Capability::ALL.to_vec();
            bp
        });
    let mut run = FactoryRun::from_intent(&intent, &bp, 1);
    run.status = status;
    run.current_stage_idx = cap_idx;
    run
}

fn stage_index(run: &FactoryRun, cap: Capability) -> usize {
    run.stages.iter().position(|s| s.capability == cap).unwrap()
}

#[test]
fn active_release_and_operate_runs_are_never_shown_as_shipped() {
    let probe = run_at(0, RunStatus::Running);
    for cap in [Capability::Release, Capability::Operate] {
        if !probe.stages.iter().any(|s| s.capability == cap) {
            continue;
        }
        let run = run_at(stage_index(&probe, cap), RunStatus::Running);
        assert_eq!(board_column(&run), BoardColumn::Releasing, "{cap:?}");
    }
    // Past the last stage but not yet marked Shipped is still active work.
    let finishing = run_at(probe.stages.len(), RunStatus::Running);
    assert_eq!(board_column(&finishing), BoardColumn::Releasing);
    assert_eq!(
        board_column(&run_at(probe.stages.len(), RunStatus::Shipped)),
        BoardColumn::Shipped
    );
    assert_eq!(
        board_column(&run_at(0, RunStatus::NeedsHuman)),
        BoardColumn::Approval
    );
    assert_eq!(
        board_column(&run_at(0, RunStatus::Cancelled)),
        BoardColumn::Stopped
    );
    assert_eq!(
        board_column(&run_at(0, RunStatus::Queued)),
        BoardColumn::Plan
    );
}

#[test]
fn only_capability_columns_offer_a_configure_action() {
    assert!(BoardColumn::Approval.recipe().is_none());
    assert!(BoardColumn::Shipped.recipe().is_none());
    assert!(BoardColumn::Stopped.recipe().is_none());
    assert_eq!(BoardColumn::Releasing.recipe(), Some(Capability::Release));
    assert_ne!(BoardColumn::Releasing.title(), BoardColumn::Shipped.title());
}

#[test]
fn admitted_queued_intents_do_not_offer_a_duplicate_launch() {
    let mut intent = Intent::new("t", "o", PathBuf::from("/fixture"), "feature-delivery", 1);
    intent.status = IntentStatus::Draft;
    assert_eq!(intent_action(&intent, false), IntentAction::Launch);
    intent.status = IntentStatus::Queued;
    assert_eq!(intent_action(&intent, true), IntentAction::WaitingForLane);
    assert_eq!(intent_action(&intent, false), IntentAction::Launch);
    for status in [
        IntentStatus::Running,
        IntentStatus::NeedsHuman,
        IntentStatus::Shipped,
    ] {
        intent.status = status;
        assert_eq!(intent_action(&intent, false), IntentAction::None);
        assert_eq!(intent_removable(&intent), status == IntentStatus::Shipped);
    }
    intent.status = IntentStatus::Cancelled;
    assert_eq!(intent_action(&intent, false), IntentAction::Retry);
}

#[test]
fn launch_notice_follows_the_runner_outcome() {
    assert!(
        launch_outcome(Some(IntentStatus::Running))
            .unwrap()
            .contains("launched")
    );
    assert!(
        launch_outcome(Some(IntentStatus::Queued))
            .unwrap()
            .contains("queued")
    );
    assert_eq!(launch_outcome(Some(IntentStatus::Draft)), None);
    assert_eq!(launch_outcome(Some(IntentStatus::Failed)), None);
    assert_eq!(launch_outcome(None), None);
}

#[test]
fn audit_filter_searches_the_whole_log_before_limiting() {
    let mut store = crate::factory::FactoryStore::default();
    store.record_audit(
        AuditActor::Human,
        "gate_approved",
        "Approved the needle",
        None,
        None,
        None,
    );
    for i in 0..200 {
        store.record_audit(
            AuditActor::System,
            "tick",
            format!("noise {i}"),
            None,
            None,
            None,
        );
    }
    let hits = recent_audit(&store.audit, "needle", 120);
    assert_eq!(hits.len(), 1);
    assert_eq!(recent_audit(&store.audit, "", 120).len(), 120);
    assert_eq!(recent_audit(&store.audit, "", 120)[0].summary, "noise 199");
    assert_eq!(recent_audit(&store.audit, "human", 120).len(), 1);
    let report = telemetry::export_audit_markdown(&[], &[], &store.audit, 203);
    assert!(report.contains("201 retained events"));
    assert!(
        report.contains("Approved the needle"),
        "export includes events outside the visible rows"
    );
}

fn demo_app(ctx: &egui::Context) -> Pui {
    theme::install(ctx);
    Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        crate::Options {
            demo: true,
            ..Default::default()
        },
    )
}

fn frame(ctx: &egui::Context, app: &mut Pui, events: Vec<egui::Event>) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1280.0, 900.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| app.factory_panel(ctx),
    )
}

fn click(ctx: &egui::Context, app: &mut Pui, pos: egui::Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn removing_an_intent_asks_first_and_cancel_keeps_it() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    app.open_factory();
    app.factory.tab = FactoryTab::Queue;
    let removable = app
        .factory
        .store
        .intents
        .iter()
        .find(|i| intent_removable(i))
        .unwrap()
        .clone();
    let before = app.factory.store.intents.len();
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![]);
    }
    let out = frame(&ctx, &mut app, vec![]);
    let removes = out
        .shapes
        .iter()
        .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == "Remove"))
        .count();
    assert_eq!(removes, before, "every queue row names its remove action");
    // Running/awaiting-approval intents render a disabled remove action.
    let live = app
        .factory
        .store
        .intents
        .iter()
        .filter(|i| !intent_removable(i))
        .count();
    assert!(live > 0);

    request_confirm(
        &ctx,
        FactoryConfirm::RemoveIntent {
            id: removable.id.clone(),
            title: removable.title.clone(),
        },
    );
    frame(&ctx, &mut app, vec![]);
    assert!(
        pending_confirm(&ctx).is_some(),
        "confirmation is shown, nothing removed yet"
    );
    assert_eq!(app.factory.store.intents.len(), before);
    frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
    frame(&ctx, &mut app, vec![]);
    assert!(pending_confirm(&ctx).is_none());
    assert_eq!(app.factory.store.intents.len(), before, "Escape cancels");

    app.apply_factory_confirm(FactoryConfirm::RemoveIntent {
        id: removable.id.clone(),
        title: removable.title.clone(),
    });
    assert_eq!(app.factory.store.intents.len(), before - 1);
    assert!(
        app.factory
            .store
            .audit
            .iter()
            .any(|e| e.kind == "intent_removed")
    );
}

#[test]
fn a_live_intent_cannot_be_removed_even_if_a_stale_confirm_arrives() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    let live = app
        .factory
        .store
        .intents
        .iter()
        .find(|i| !intent_removable(i))
        .unwrap()
        .clone();
    let before = app.factory.store.intents.len();
    app.apply_factory_confirm(FactoryConfirm::RemoveIntent {
        id: live.id,
        title: live.title,
    });
    assert_eq!(app.factory.store.intents.len(), before);
    assert!(app.factory.error.is_some());
}

#[test]
fn stale_confirmation_is_dropped_after_leaving_its_tab() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    app.open_factory();
    app.factory.tab = FactoryTab::Context;
    frame(&ctx, &mut app, vec![]);
    request_confirm(
        &ctx,
        FactoryConfirm::ScanRepository(app.factory_context_repo()),
    );
    frame(&ctx, &mut app, vec![]);
    assert!(pending_confirm(&ctx).is_some());
    app.factory.tab = FactoryTab::Queue;
    frame(&ctx, &mut app, vec![]);
    app.factory.tab = FactoryTab::Context;
    frame(&ctx, &mut app, vec![]);
    assert!(pending_confirm(&ctx).is_none(), "does not reappear later");
}

#[test]
fn board_column_configure_button_is_keyboard_operable_and_opens_the_recipe() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    app.open_factory();
    app.factory.tab = FactoryTab::Floor;
    app.factory.desk.board = true;
    app.factory.floor_kanban = true;
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![]);
    }
    let title = "Configure Build recipe";
    let rect = icons::action_rect(&ctx, title).expect("configure action is drawn");
    assert!(icons::action_rect(&ctx, "Configure Release recipe").is_some());
    // Status-only columns have no configure action.
    assert!(icons::action_rect(&ctx, "Configure Operate recipe").is_none());
    // Keyboard: Tab to the action, then Enter activates it.
    let mut focused = false;
    for _ in 0..400 {
        frame(&ctx, &mut app, vec![key(egui::Key::Tab)]);
        let on_target = ctx
            .memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|r| r.rect == rect);
        if on_target {
            focused = true;
            break;
        }
    }
    assert!(focused, "configure action is reachable with Tab");
    frame(&ctx, &mut app, vec![key(egui::Key::Enter)]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.factory.tab, FactoryTab::Context);
    assert_eq!(app.factory.selected_capability, Capability::Build);

    // Pointer click works too.
    app.factory.tab = FactoryTab::Floor;
    app.factory.selected_capability = Capability::Understand;
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![]);
    }
    let rect = icons::action_rect(&ctx, title).unwrap();
    click(&ctx, &mut app, rect.center());
    assert_eq!(app.factory.tab, FactoryTab::Context);
    assert_eq!(app.factory.selected_capability, Capability::Build);
}

#[test]
fn blueprint_edit_actions_are_disabled_while_a_blueprint_is_open() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    app.open_factory();
    app.factory.tab = FactoryTab::Context;
    let builtin = app.factory.store.blueprints[0].clone();
    app.factory.blueprint_draft.load_existing(&builtin, true);
    app.factory.blueprint_draft.name = "Unsaved work".into();
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![]);
    }
    let title = format!("Duplicate {}", builtin.name);
    let rect = icons::action_rect(&ctx, &title).expect("duplicate action drawn");
    click(&ctx, &mut app, rect.center());
    assert_eq!(
        app.factory.blueprint_draft.name, "Unsaved work",
        "disabled action is inert"
    );
}

#[test]
fn new_intent_keeps_an_open_draft() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    app.open_factory();
    app.factory
        .draft
        .reset(AutonomyMode::GateOnRelease, 8.0, &[]);
    app.factory.draft.title = "Keep me".into();
    app.factory.tab = FactoryTab::Floor;
    let out = frame(&ctx, &mut app, vec![]);
    let pos = crate::app::files::tests::text(&out, "Continue draft");
    click(&ctx, &mut app, pos);
    assert_eq!(app.factory.tab, FactoryTab::Queue);
    assert_eq!(app.factory.draft.title, "Keep me");
}

#[test]
fn demo_blocks_repository_and_report_file_io() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    let dir = std::env::temp_dir().join(format!("pui-factory-demo-io-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(app.factory_file_io_blocked().is_some());
    assert!(!app.save_factory_context_to_repo(&dir, 1));
    assert!(
        !dir.join(".pui").exists(),
        "demo never writes into a repository"
    );
    assert!(!app.load_factory_context_from_repo(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn context_import_needs_confirmation_for_the_displayed_repository() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    app.open_factory();
    app.demo = false;
    app.factory.tab = FactoryTab::Context;
    let repo = std::env::temp_dir().join(format!("pui-context-import-{}", uuid::Uuid::new_v4()));
    let dir = repo.join(".pui/factory");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("architecture.md"), "From repo").unwrap();
    app.factory.draft.target_repo = Some(repo.clone());
    app.factory.draft.open = true;
    app.factory.store.context_for_mut(&repo).architecture = "Local edits".into();
    frame(&ctx, &mut app, vec![]);
    let out = frame(&ctx, &mut app, vec![]);
    let notes = crate::app::files::tests::text(&out, "Repository notes");
    click(&ctx, &mut app, notes);
    for _ in 0..12 {
        frame(&ctx, &mut app, vec![]);
    }
    let out = frame(&ctx, &mut app, vec![]);
    let pos = crate::app::files::tests::text(&out, "Load from repo…");
    click(&ctx, &mut app, pos);
    let target = FactoryConfirm::LoadRepository(repo.clone());
    assert_eq!(pending_confirm(&ctx), Some(target.clone()));
    frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
    assert!(pending_confirm(&ctx).is_none());
    assert_eq!(
        app.factory.store.context_for(&repo).unwrap().architecture,
        "Local edits"
    );
    app.factory.draft.target_repo = None;
    app.apply_factory_confirm(target.clone());
    assert_eq!(
        app.factory.store.context_for(&repo).unwrap().architecture,
        "Local edits"
    );
    app.factory.draft.target_repo = Some(repo.clone());
    std::fs::write(dir.join("context.json"), "bad JSON").unwrap();
    app.apply_factory_confirm(target.clone());
    assert_eq!(
        app.factory.store.context_for(&repo).unwrap().architecture,
        "Local edits"
    );
    std::fs::write(dir.join("context.json"), "{}").unwrap();
    app.apply_factory_confirm(target);
    assert_eq!(
        app.factory.store.context_for(&repo).unwrap().architecture,
        "From repo"
    );
    std::fs::remove_dir_all(repo).unwrap();
}

#[test]
fn context_import_reports_a_partial_blueprint_failure() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        crate::Options::default(),
    );
    let dir = std::env::temp_dir().join(format!("pui-factory-partial-{}", uuid::Uuid::new_v4()));
    let factory_dir = dir.join(".pui").join("factory");
    std::fs::create_dir_all(&factory_dir).unwrap();
    std::fs::write(factory_dir.join("architecture.md"), "# Arch").unwrap();
    std::fs::write(factory_dir.join("blueprints.json"), "{ not json").unwrap();
    assert!(app.load_factory_context_from_repo(&dir));
    let err = app.factory.error.clone().unwrap();
    assert!(err.contains("blueprints could not be loaded"), "{err}");
    assert!(
        app.factory.notice.is_none(),
        "no success notice for a partial import"
    );
    assert_eq!(
        app.factory.store.context_for(&dir).unwrap().architecture,
        "# Arch"
    );

    // Export: blueprints path blocked by a directory -> partial export, not success.
    std::fs::remove_file(factory_dir.join("blueprints.json")).unwrap();
    std::fs::create_dir_all(factory_dir.join("blueprints.json")).unwrap();
    assert!(app.save_factory_context_to_repo(&dir, 2));
    let err = app.factory.error.clone().unwrap();
    assert!(err.contains("blueprints were not saved"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn queue_rows_share_one_width_and_their_actions_one_column() {
    let ctx = egui::Context::default();
    let mut app = demo_app(&ctx);
    app.open_factory();
    app.factory.tab = FactoryTab::Queue;
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![]);
    }
    let out = frame(&ctx, &mut app, vec![]);
    let xs: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "Remove" => Some(t.pos.x),
            _ => None,
        })
        .collect();
    assert!(xs.len() > 2);
    assert!(xs.iter().all(|x| (x - xs[0]).abs() < 0.5), "{xs:?}");
}

#[test]
fn a_task_can_start_from_notes_alone() {
    let mut draft = IntentDraft {
        raw_intake: "## Stop **endless** retries\n\nCap them at six.".into(),
        ..Default::default()
    };
    draft.adopt_notes();
    assert_eq!(draft.title, "Stop endless retries");
    assert_eq!(draft.objective, draft.raw_intake);
}
