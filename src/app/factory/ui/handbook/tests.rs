use super::*;
use crate::factory::{intent::Intent, orchestrator::build_capability_prompt};

fn frame(
    ctx: &egui::Context,
    app: &mut Pui,
    width: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(width, 940.),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            app.top_bar(ctx);
            app.factory_panel(ctx);
        },
    )
}
fn app(ctx: &egui::Context) -> Pui {
    theme::install(ctx);
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut p = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        crate::Options {
            demo: true,
            ..Default::default()
        },
    );
    p.open_factory();
    p
}
fn text(out: &egui::FullOutput, title: &str) -> Option<egui::Pos2> {
    out.shapes.iter().rev().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.job.text == title => Some(t.pos + t.galley.size() * 0.5),
        _ => None,
    })
}
fn click(ctx: &egui::Context, p: &mut Pui, w: f32, pos: egui::Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            p,
            w,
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
fn choose(ctx: &egui::Context, p: &mut Pui, w: f32, title: &str) {
    let out = frame(ctx, p, w, vec![]);
    let pos = text(&out, title).unwrap_or_else(|| panic!("missing control {title}"));
    click(ctx, p, w, pos);
}
fn choose_toolbar(ctx: &egui::Context, app: &mut Pui, width: f32, label: &'static str) {
    frame(ctx, app, width, vec![]);
    let rect = ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::new(("factory-toolbar", label))))
        .expect("available icon action");
    click(ctx, app, width, rect.center());
}
fn key(k: egui::Key) -> egui::Event {
    egui::Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn factory_settings_pane_keeps_one_breadcrumb_and_restores_the_underlying_page() {
    for width in [1440., 390.] {
        let ctx = egui::Context::default();
        let mut p = app(&ctx);
        p.factory.tab = FactoryTab::Queue;
        p.factory.draft.open = true;
        p.factory.draft.title = "Keep the draft title".into();
        choose_toolbar(&ctx, &mut p, width, "Factory settings");
        let out = frame(&ctx, &mut p, width, vec![]);
        assert_eq!(p.factory.tab, FactoryTab::Context);
        assert_eq!(out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == "Software Factory")).count(), 1);
        assert!(text(&out, "Factory only").is_none());
        assert!(text(&out, "SOFTWARE FACTORY / HANDBOOK").is_none());
        assert!(
            text(&out, "Orchestrator").is_none(),
            "toolbar uses icons only"
        );
        assert_eq!(text(&out, "Intent editor").is_some(), width > 920.);
        frame(&ctx, &mut p, width, vec![key(egui::Key::Escape)]);
        assert_eq!(p.factory.tab, FactoryTab::Queue);
        assert_eq!(p.factory.draft.title, "Keep the draft title");
        assert!(p.factory.draft.open);
    }
}

#[test]
fn run_rules_dropdowns_align_and_keep_review_confirmation() {
    for (width, mode) in [(1400., theme::Theme::Dark), (390., theme::Theme::Light)] {
        let ctx = egui::Context::default();
        let mut p = app(&ctx);
        mode.apply(&ctx);
        p.factory.tab = FactoryTab::Governance;
        let out = frame(&ctx, &mut p, width, vec![]);
        let policy = text(&out, "Review policy for new tasks").unwrap();
        let lanes = text(&out, "Tasks at once").unwrap();
        let retry = text(&out, "Retry limit per task").unwrap();
        assert!(retry.y > lanes.y);
        if width > 920. {
            assert!(
                policy.x > width * 0.5,
                "settings opens in the trailing pane"
            );
            assert!((policy.y - lanes.y).abs() < 2. && lanes.x > policy.x);
        } else {
            assert!(lanes.y > policy.y && lanes.x < width);
        }
        let active_recovery = |label| {
            ctx.data(|data| {
                data.get_temp::<(egui::Rect, bool)>(egui::Id::new(("settings-toggle-rect", label)))
            })
            .unwrap()
            .0
        };
        let disconnect = active_recovery("Restart a disconnected worker");
        let relaunch = active_recovery("Resume eligible tasks on relaunch");
        assert_eq!(disconnect.center().x, relaunch.center().x);
        assert!(disconnect.right() < width && disconnect.center().x > width * 0.65);
        choose(&ctx, &mut p, width, "Gate on Release");
        choose(&ctx, &mut p, width, "Autonomous");
        assert!(board::pending_confirm(&ctx).is_some());
        assert_eq!(
            p.factory.store.policy.default_autonomy,
            AutonomyMode::GateOnRelease
        );
        frame(&ctx, &mut p, width, vec![key(egui::Key::Escape)]);
        assert_eq!(
            p.factory.store.policy.default_autonomy,
            AutonomyMode::GateOnRelease
        );
    }
}

#[test]
fn chapters_and_keyboard_switch_are_scoped_and_guarded_in_dark_and_narrow_light() {
    for (width, mode) in [(1200., theme::Theme::Dark), (390., theme::Theme::Light)] {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        mode.apply(&ctx);
        choose_toolbar(&ctx, &mut app, width, "Factory settings");
        for (tab, label, _) in CHAPTERS {
            if app.factory.tab != tab {
                choose(&ctx, &mut app, width, label);
            }
            let out = frame(&ctx, &mut app, width, vec![]);
            assert_eq!(app.factory.tab, tab);
            assert!(text(&out, "Ask Factory").is_some());
            assert!(text(&out, "Workspace audit").is_none());
            for (_, l, _) in CHAPTERS {
                let pos = text(&out, l).expect("chapter link");
                assert!(pos.x > 0. && pos.x < width, "{l}: {pos:?}");
            }
        }
        choose(&ctx, &mut app, width, "Run rules");
        let audit = app.factory.store.audit.len();
        let rect = ctx
            .data(|d| {
                d.get_temp::<(egui::Rect, bool)>(egui::Id::new((
                    "settings-toggle-rect",
                    "Restart a disconnected worker",
                )))
            })
            .unwrap()
            .0;
        let mut focus = false;
        for _ in 0..90 {
            frame(&ctx, &mut app, width, vec![key(egui::Key::Tab)]);
            if ctx
                .memory(|m| m.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|r| r.rect == rect)
            {
                focus = true;
                break;
            }
        }
        assert!(focus, "keyboard can reach the actual themed switch");
        frame(&ctx, &mut app, width, vec![key(egui::Key::Space)]);
        assert!(board::pending_confirm(&ctx).is_some());
        assert!(!app.factory.store.policy.auto_restart_readonly_worker);
        frame(&ctx, &mut app, width, vec![key(egui::Key::Escape)]);
        assert_eq!(app.factory.store.audit.len(), audit);
        // Let the modal release its input layer before clicking the underlying switch again.
        frame(&ctx, &mut app, width, vec![]);
        frame(&ctx, &mut app, width, vec![]);
        let rect = ctx
            .data(|d| {
                d.get_temp::<(egui::Rect, bool)>(egui::Id::new((
                    "settings-toggle-rect",
                    "Restart a disconnected worker",
                )))
            })
            .unwrap()
            .0;
        click(&ctx, &mut app, width, rect.center());
        assert!(
            board::pending_confirm(&ctx).is_some(),
            "pointer reaches switch after cancellation"
        );
        choose(&ctx, &mut app, width, "Apply setting");
        assert!(app.factory.store.policy.auto_restart_readonly_worker);
        assert_eq!(app.factory.store.audit.len(), audit + 1);
        choose_toolbar(&ctx, &mut app, width, "Close Factory settings");
        assert_eq!(app.factory.tab, FactoryTab::Floor);
        assert!(!app.settings_open);
    }
}
#[test]
fn ask_jira_previews_cancel_apply_stale_and_reload_without_success_on_noop() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.factory.tab = FactoryTab::Automation;
    let s = &mut app.factory.store;
    s.triggers.jira.enabled = false;
    s.triggers.jira.auto_launch = false;
    let audit = s.audit.len();
    let w = 1200.;
    choose(&ctx, &mut app, w, "Ask Factory");
    choose(&ctx, &mut app, w, "Turn Jira watching on");
    assert!(!app.factory.store.triggers.jira.enabled);
    choose(&ctx, &mut app, w, "Cancel");
    assert_eq!(app.factory.store.audit.len(), audit);
    choose(&ctx, &mut app, w, "Turn Jira watching on");
    choose(&ctx, &mut app, w, "Apply change");
    assert!(app.factory.store.triggers.jira.enabled);
    let out = frame(&ctx, &mut app, w, vec![]);
    assert_eq!(
        suggestions(FactoryTab::Automation, &mut app.factory.store),
        vec!["Turn Jira watching off"]
    );
    assert!(text(&out, "Turn Jira watching off").is_some());
    choose(&ctx, &mut app, w, "Turn Jira watching off");
    let stale = app.factory.handbook.proposal.clone().unwrap();
    app.request_setting(&ctx, Change::Toggle(Flag::Watch, false));
    app.apply_setting(stale);
    assert_eq!(app.factory.store.audit.len(), audit + 2);
    assert!(app.factory.handbook.proposal.is_none());
    assert!(
        Change::Toggle(Flag::Watch, false)
            .preview(&mut app.factory.store)
            .is_none()
    );
    assert!(parse_request("Disable approvals").is_none());
    let mut restored: FactoryStore =
        serde_json::from_slice(&serde_json::to_vec(&app.factory.store).unwrap()).unwrap();
    assert_eq!(
        suggestions(FactoryTab::Automation, &mut restored),
        vec!["Turn Jira watching on"]
    );
    // Existing setups can auto-start matching work. Ask must use the same confirmation as the manual switch.
    app.factory.store.triggers.jira.auto_launch = true;
    choose(&ctx, &mut app, w, "Turn Jira watching on");
    choose(&ctx, &mut app, w, "Apply change");
    assert!(board::pending_confirm(&ctx).is_some());
    frame(&ctx, &mut app, w, vec![key(egui::Key::Escape)]);
    assert!(!app.factory.store.triggers.jira.enabled);
}
#[test]
fn rich_brief_edit_format_preview_snapshot_restore_and_legacy_roundtrip() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.factory.tab = FactoryTab::Context;
    let w = 1200.;
    app.factory.store.default_worker_brief = "Handbook edit target".into();
    choose(&ctx, &mut app, w, "Handbook edit target");
    let select_all = egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    frame(
        &ctx,
        &mut app,
        w,
        vec![
            select_all.clone(),
            egui::Event::Text("Follow Collection contracts".into()),
        ],
    );
    frame(&ctx, &mut app, w, vec![select_all]);
    choose(&ctx, &mut app, w, "B");
    assert_eq!(
        app.factory.store.default_worker_brief,
        "**Follow Collection contracts**"
    );
    frame(
        &ctx,
        &mut app,
        w,
        vec![egui::Event::Key {
            key: egui::Key::I,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
    );
    assert_eq!(
        app.factory.store.default_worker_brief,
        "***Follow Collection contracts***"
    );
    choose(&ctx, &mut app, w, "Preview");
    assert_eq!(app.factory.handbook.brief_mode, ContextEditorMode::Preview);
    frame(
        &ctx,
        &mut app,
        w,
        vec![egui::Event::Text("do not edit in preview".into())],
    );
    let dir = std::env::temp_dir().join(format!("pui-handbook-{}", uuid::Uuid::new_v4()));
    let task = Intent::new(
        "New",
        "Describe the change",
        dir.clone(),
        "feature-delivery",
        1,
    );
    let legacy = serde_json::to_value(&task).unwrap();
    assert!(legacy.get("factory_default_brief").is_none());
    app.factory.store.insert_new_intent(task.clone());
    let before = app.factory.store.default_worker_brief.clone();
    choose(&ctx, &mut app, w, "Restore default…");
    assert_eq!(app.factory.store.default_worker_brief, before);
    frame(&ctx, &mut app, w, vec![key(egui::Key::Escape)]);
    assert_eq!(app.factory.store.default_worker_brief, before);
    choose(&ctx, &mut app, w, "Restore default…");
    choose(&ctx, &mut app, w, "Restore default");
    assert_eq!(
        app.factory.store.default_worker_brief,
        context::default_worker_brief()
    );
    app.factory.store.save_to(&dir).unwrap();
    let mut loaded = FactoryStore::load_from(&dir).unwrap();
    let intent = &loaded.intents[0];
    assert_eq!(
        intent.factory_default_brief.as_deref(),
        Some(before.as_str())
    );
    let run = FactoryRun::from_intent(intent, loaded.blueprint("feature-delivery").unwrap(), 1);
    for cap in Capability::ALL {
        let q = build_capability_prompt(intent, &run, cap, "");
        assert!(q.contains(&before));
        assert!(!q.contains("Keep changes reviewable"));
    }
    loaded.default_worker_brief.clear();
    loaded.insert_new_intent(task);
    assert_eq!(loaded.intents[0].factory_default_brief.as_deref(), Some(""));
    let old:FactoryStore=serde_json::from_value(serde_json::json!({"intents":[legacy],"policy":{"max_concurrent_lanes":5},"default_worker_brief":""})).unwrap();
    assert!(old.intents[0].factory_default_brief.is_none());
    assert!(old.default_worker_brief.is_empty());
    assert_eq!(old.policy.max_concurrent_lanes, 5);
    let legacy: FactoryStore=serde_json::from_str(r#"{"policy":{"max_concurrent_lanes":3},"triggers":{"jira":{"enabled":true,"auto_launch":false}}}"#).unwrap();
    assert_eq!(legacy.policy.max_concurrent_lanes, 3);
    assert_eq!(legacy.default_worker_brief, context::default_worker_brief());
    assert!(legacy.triggers.jira.enabled && !legacy.triggers.jira.auto_launch);
    assert!(!legacy.policy.auto_restart_readonly_worker && !legacy.policy.recover_on_relaunch);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn proposals_are_deduplicated_revalidated_and_bounded() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let s = &mut app.factory.store;
    let p = parse_request(ADD_INSTRUCTION).unwrap().preview(s).unwrap();
    s.default_worker_brief.push_str("\nOther edit.");
    assert!(!p.fresh(s));
    let n = s.audit.len();
    app.apply_setting(p);
    assert_eq!(app.factory.store.audit.len(), n);
    app.request_setting(&ctx, parse_request(ADD_INSTRUCTION).unwrap());
    let s = &mut app.factory.store;
    assert!(!suggestions(FactoryTab::Context, s).contains(&ADD_INSTRUCTION));
    assert!(
        Change::Append("SUMMARIZE ANY open decisions AT handoff!".into())
            .preview(s)
            .is_none()
    );
    assert_eq!(s.audit.len(), n + 1);
    assert!(!s.audit.last().unwrap().summary.contains("decisions"));
    s.triggers.jira.enabled = false;
    s.triggers.jira.auto_launch = false;
    let draft_only = Change::Toggle(Flag::Watch, true).preview(s).unwrap();
    s.triggers.jira.auto_launch = true;
    assert!(
        !draft_only.fresh(s),
        "preview invalidated when delivery changes to auto-start"
    );
    assert!(parse_request("run 7 tasks at once").is_none());
    assert!(parse_request("retry interrupted work 4 times").is_none());
    app.request_setting(&ctx, parse_request("Retry interrupted work once").unwrap());
    assert_eq!(app.factory.store.policy.recovery_retry_limit, 1);
    assert!(
        suggestions(FactoryTab::Governance, &mut app.factory.store)
            .contains(&"Retry interrupted work twice")
    );
    app.factory.storage_error = Some("locked".into());
    let n = app.factory.store.audit.len();
    app.request_setting(&ctx, Change::Lanes(6));
    assert_eq!(n, app.factory.store.audit.len());
    assert_ne!(app.factory.store.policy.max_concurrent_lanes, 6);
}
#[test]
fn demo_reset_cancels_and_never_applies_to_a_live_factory() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.factory.tab = FactoryTab::DemoTools;
    app.factory.store.default_worker_brief = "fixture edit".into();
    choose(&ctx, &mut app, 700., "Reset demo…");
    assert_eq!(
        board::pending_confirm(&ctx),
        Some(FactoryConfirm::ResetDemo)
    );
    frame(&ctx, &mut app, 700., vec![key(egui::Key::Escape)]);
    assert_eq!(app.factory.store.default_worker_brief, "fixture edit");
    app.demo = false;
    app.apply_factory_confirm(FactoryConfirm::ResetDemo);
    assert_eq!(app.factory.store.default_worker_brief, "fixture edit");
    app.demo = true;
    app.apply_factory_confirm(FactoryConfirm::ResetDemo);
    assert_eq!(
        app.factory.store.default_worker_brief,
        context::default_worker_brief()
    );
    assert_eq!(app.factory.tab, FactoryTab::Floor);
    assert!(app.factory.open);
}
#[test]
fn stage_starters_reach_context_even_after_large_architecture_notes() {
    let repo = std::path::Path::new("/fixture");
    let mut p = context::ContextPack::for_repo(repo);
    p.architecture = "topology ".repeat(1400);
    for cap in Capability::ALL {
        let output = p.compile_prompt_bundle(cap, 4500);
        assert!(output.contains(context::starter_stage(cap)));
        assert!(output.chars().count() <= 4500);
    }
    let original = "custom legacy stage guidance";
    p.capability_recipes
        .get_mut(&Capability::Plan)
        .unwrap()
        .instructions = original.into();
    let json = serde_json::to_vec(&p).unwrap();
    let p: context::ContextPack = serde_json::from_slice(&json).unwrap();
    assert!(
        p.compile_prompt_bundle(Capability::Plan, 4500)
            .contains(original)
    );
}
