//! Interact with the real task desk; test the selected intent, not a renderer surrogate.
use super::*;
fn frame(ctx: &egui::Context, app: &mut Pui, w: f32, events: Vec<egui::Event>) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(w, 1000.),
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
fn pos(out: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
    out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.job.text == text => Some(t.pos + t.galley.size() * 0.5),
        _ => None,
    })
}
fn click(ctx: &egui::Context, app: &mut Pui, w: f32, text: &str) {
    let out = frame(ctx, app, w, vec![]);
    let p = pos(&out, text).unwrap_or_else(|| panic!("Missing {text:?}"));
    click_at(ctx, app, w, p);
}
fn click_at(ctx: &egui::Context, app: &mut Pui, w: f32, p: egui::Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            w,
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}
#[test]
fn native_task_selection_renders_only_the_matching_intent_and_preserves_narrow_list() {
    for (w, mode) in [(1220., theme::Theme::Dark), (390., theme::Theme::Light)] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut p = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            crate::Options {
                demo: true,
                ..Default::default()
            },
        );
        p.open_factory();
        mode.apply(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.);
        let i = Intent::new(
            "Unique draft",
            "Only this draft objective",
            "/fixture".into(),
            "feature-delivery",
            1,
        );
        let id = i.id.clone();
        p.factory.store.intents.push(i);
        frame(&ctx, &mut p, w, vec![]);
        click(&ctx, &mut p, w, "Unique draft");
        let out = frame(&ctx, &mut p, w, vec![]);
        assert_eq!(p.factory.desk.selected.as_ref(), Some(&id));
        assert!(p.factory.selected_run.is_none());
        assert!(pos(&out, "Only this draft objective").is_some());
        assert!(pos(&out, "No run evidence for this task yet.").is_some());
        if w < 720. {
            click(&ctx, &mut p, w, "‹ Task list");
            assert!(!p.factory.desk.detail_open);
            assert_eq!(p.factory.desk.selected.as_deref(), Some(id.as_str()));
        }
        let search = ui_key(egui::Key::Slash);
        frame(&ctx, &mut p, w, vec![search, egui::Event::Text("/".into())]);
        frame(
            &ctx,
            &mut p,
            w,
            vec![egui::Event::Text("no match for this query".into())],
        );
        assert!(
            p.factory.desk.selected.is_none(),
            "width={w} search={:?}",
            p.factory.desk.search
        );
        assert!(p.factory.selected_run.is_none());
        let out = frame(&ctx, &mut p, w, vec![]);
        assert!(pos(&out, "No matching tasks.").is_some());
        frame(&ctx, &mut p, w, vec![ui_key(egui::Key::Escape)]);
        assert!(p.factory.desk.search.is_empty());
        // Escape keeps the field focused; Tab reaches the filter. Cancel is not Apply.
        let key = |p: &mut Pui, k| {
            frame(&ctx, p, w, vec![ui_key(k)]);
        };
        key(&mut p, egui::Key::Tab);
        key(&mut p, egui::Key::Enter);
        key(&mut p, egui::Key::End);
        assert_eq!(p.factory.desk.filter_cursor, STATES.len());
        key(&mut p, egui::Key::Escape);
        assert_eq!(p.factory.desk.filter, None);
        key(&mut p, egui::Key::ArrowDown);
        frame(&ctx, &mut p, w, vec![egui::Event::Text("dra".into())]);
        key(&mut p, egui::Key::Enter);
        assert_eq!(p.factory.desk.filter, Some(TaskState::Draft));
        assert_eq!(p.factory.desk.selected.as_deref(), Some(id.as_str()));
    }
}
#[test]
fn reviewed_follow_up_opens_from_original_without_queuing_or_overwriting_a_draft() {
    let mut p = crate::app::factory::inspector::tests::fixture();
    let ctx = p.ctx.clone();
    theme::install(&ctx);
    ctx.style_mut(|s| s.animation_time = 0.);
    let w = 1200.;
    let root = std::env::temp_dir().join(format!("pui-task-followup-{}", uuid::Uuid::new_v4()));
    let repo = root.join("repository");
    std::fs::create_dir_all(&repo).unwrap();
    let store = root.join("store");
    std::fs::create_dir(&store).unwrap();
    p.factory.store_dir = Some(store);
    let mut task = Intent::new(
        "Original task",
        "Keep the original brief",
        repo.clone(),
        "feature-delivery",
        1,
    );
    task.from_session = true;
    task.design_rules = "Prefer native controls".into();
    let id = task.id.clone();
    let mut criterion =
        crate::factory::intent::AcceptanceCriterion::new("HOLD-1", "Inspect keyboard focus", None);
    criterion.holdout = true;
    task.acceptance_criteria.push(criterion);
    crate::factory::attachments::add_bytes(
        &mut task.attachments,
        "rules.md",
        (&b"local copy"[..]).into(),
    )
    .unwrap();
    crate::factory::attachments::save_originals(p.factory.store_dir.as_deref(), &mut task).unwrap();
    p.factory.store.intents.push(task);
    click(&ctx, &mut p, w, "Original request");
    let out = frame(&ctx, &mut p, w, vec![]);
    assert!(pos(&out, "Source: Chat · Manual · Risk: Medium").is_some());
    p.factory.draft.open = true;
    p.factory.draft.title = "Existing edits".into();
    click(&ctx, &mut p, w, "Create a follow-up task");
    assert_eq!(p.factory.draft.title, "Existing edits");
    assert_eq!(p.factory.tab, FactoryTab::Floor);
    p.factory.error = None;
    p.factory.draft = Default::default();
    click(&ctx, &mut p, w, "Create a follow-up task");
    assert_eq!(p.factory.tab, FactoryTab::Queue);
    let d = &p.factory.draft;
    assert!(d.open && d.objective.is_empty() && !d.open_pr);
    assert_eq!(d.follow_up_source.as_deref(), Some(id.as_str()));
    assert_eq!(
        d.target_repo.as_deref(),
        Some(repo.canonicalize().unwrap().as_path())
    );
    assert_eq!(d.attachments[0].preview(), Some("local copy"));
    assert_eq!(d.holdout_lines, "Inspect keyboard focus");
    assert_eq!(p.factory.store.intents.len(), 1);
    assert!(p.factory.store.runs.is_empty());
    assert!(p.factory.store.conversations.turns.is_empty());
    p.factory.draft.objective = "Check the new focus treatment".into();
    p.factory.store.intents[0].repo = root.clone();
    assert!(
        p.submit_factory_intent(false)
            .unwrap_err()
            .contains("source or repository changed")
    );
    assert!(p.factory.admissions.is_empty());
    p.factory.store.intents[0].repo = repo;
    let follow = p.submit_factory_intent(false).unwrap();
    let submitted = p
        .factory
        .store
        .intents
        .iter()
        .find(|t| t.id == follow)
        .unwrap();
    assert_eq!(submitted.follow_up_of.as_deref(), Some(id.as_str()));
    assert_eq!(submitted.status, IntentStatus::Queued);
    assert!(p.factory.store.runs.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_intake_explains_ownership_and_offers_retry_without_an_override() {
    let mut app = crate::app::factory::inspector::tests::fixture();
    let ctx = app.ctx.clone();
    theme::install(&ctx);
    crate::app::factory::inspector::tests::stage_run(&mut app);
    let run = &mut app.factory.store.runs[0];
    run.status = RunStatus::NeedsHuman;
    run.current_stage_idx = 0;
    run.stages = vec![
        crate::factory::orchestrator::StageExecution::pending(Capability::Secure),
        crate::factory::orchestrator::StageExecution::pending(Capability::Build),
    ];
    run.stages[0].status = StageStatus::WaitingHuman;
    run.stages[0].error = Some("Evidence page requires sign-in".into());
    run.stages[0].artifact = "Sign-in is required.\nSECURITY_VERDICT: FAIL".into();
    run.pending_gate = Some(crate::factory::orchestrator::HumanGate {
        capability: Capability::Secure,
        reason: "Evidence page requires sign-in".into(),
        requested_at: 1,
        resolved_at: None,
        approved: None,
        note: None,
    });
    app.factory.store.intents[0].status = IntentStatus::NeedsHuman;
    let id = app.factory.store.intents[0].id.clone();
    for (theme, width) in [(theme::Theme::Dark, 1250.), (theme::Theme::Light, 760.)] {
        theme.apply(&ctx);
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 800.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let task = app
                        .factory
                        .store
                        .intents
                        .iter()
                        .find(|task| task.id == id)
                        .unwrap()
                        .clone();
                    let run = app.factory.store.runs[0].clone();
                    app.desk_actions(ui, &task, Some(&run), TaskState::NeedsHuman);
                });
            },
        );
        assert!(pos(&out, "Secure did not pass · step 1").is_some());
        assert!(pos(&out, "Evidence page requires sign-in Nothing has been built yet, and the audit after Build still has to pass.").is_some());
        assert!(pos(&out, "Worker’s report").is_some());
        assert!(pos(&out, "Use this evidence").is_some());
        assert!(pos(&out, "Retry Secure").is_some());
        assert!(pos(&out, "Override and continue").is_none());
        assert!(pos(&out, "Send revision to Build").is_none());
    }
}

#[test]
fn unresolved_worker_requires_confirm_and_prior_receipts_stay_historical() {
    let mut p = crate::app::factory::inspector::tests::fixture();
    let ctx = p.ctx.clone();
    theme::install(&ctx);
    ctx.style_mut(|s| s.animation_time = 0.);
    let w = 1250.;
    crate::app::factory::inspector::tests::stage_run(&mut p);
    let r = &mut p.factory.store.runs[0];
    r.status = RunStatus::Failed;
    r.review_required = true;
    r.unresolved_worker = true;
    r.error = Some("Worker exit could not be confirmed".into());
    let mut prior = r.evidence.clone();
    prior.evaluator_summary = Some("Only a prior verdict".into());
    r.evidence_history
        .push(crate::factory::orchestrator::ArchivedEvidence {
            stage: 0,
            attempt: 1,
            evidence: prior,
        });
    p.factory.store.intents[0].status = IntentStatus::Failed;
    let out = frame(&ctx, &mut p, w, vec![]);
    assert!(pos(&out, "Review needed").is_some());
    assert!(pos(&out, "Run again").is_none());
    click(&ctx, &mut p, w, "Review worker exit…");
    assert!(board::pending_confirm(&ctx).is_some());
    frame(&ctx, &mut p, w, vec![ui_key(egui::Key::Escape)]);
    assert!(p.factory.store.runs[0].unresolved_worker);
    frame(&ctx, &mut p, w, vec![]);
    click(&ctx, &mut p, w, "View evidence");
    let out = frame(&ctx, &mut p, w, vec![]);
    assert!(pos(&out, "Archived evidence · step 1 · attempt 1").is_some());
    assert!(pos(&out, "Only a prior verdict").is_none());
}
#[test]
fn approved_desk_keeps_long_request_behind_a_disclosure_and_preserves_geometry_in_chat() {
    let mut app = crate::app::factory::inspector::tests::fixture();
    let ctx = app.ctx.clone();
    theme::install(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.);
    crate::app::factory::inspector::tests::stage_run(&mut app);
    let index = 0;
    app.factory.store.intents[index].title = "Review keyboard navigation".into();
    let task_id = app.factory.store.intents[index].id.clone();
    app.factory.desk.select_linked_task(&task_id);
    let exact_url = format!(
        "https://example.invalid/intake?q={}",
        "%22test%22".repeat(90)
    );
    let objective = format!(
        "Check the follow-up before release.\n{exact_url}\n{}",
        "Saved project context. ".repeat(20)
    );
    app.factory.store.intents[index]
        .objective
        .clone_from(&objective);
    let w = 1060.;
    let before = frame(&ctx, &mut app, w, vec![]);
    let title = pos(&before, "Review keyboard navigation").unwrap();
    assert!(
        title.x < 685.,
        "the task rail must not expand to its maximum by default"
    );
    assert!(pos(&before, "Run steps").unwrap().y < 400.);
    assert!(pos(&before, &objective).is_none());
    let icon = ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::new(("factory-toolbar", "Orchestrator"))))
        .unwrap();
    click_at(&ctx, &mut app, w, icon.center());
    assert!(app.factory.conversation.workspace);
    frame(&ctx, &mut app, w, vec![]);
    let chat = frame(&ctx, &mut app, w, vec![]);
    assert!(pos(&chat, "Factory orchestrator").is_some());
    assert!(pos(&chat, "Message Factory…").is_some());
    assert_eq!(pos(&chat, "Review keyboard navigation"), Some(title));
    let selected = app.factory.desk.selected.clone();
    click(&ctx, &mut app, w, "Draft new work");
    let drafting = frame(&ctx, &mut app, w, vec![]);
    assert!(pos(&drafting, "Create a task: ").is_some());
    let mut send = ui_key(egui::Key::Enter);
    if let egui::Event::Key { modifiers, .. } = &mut send {
        *modifiers = egui::Modifiers::COMMAND;
    }
    frame(
        &ctx,
        &mut app,
        w,
        vec![egui::Event::Text("Review the intake copy".into())],
    );
    let typed = frame(&ctx, &mut app, w, vec![]);
    assert!(
        pos(&typed, "Create a task: Review the intake copy").is_some(),
        "text should be in the focused composer before send"
    );
    frame(&ctx, &mut app, w, vec![send]);
    let sent = frame(&ctx, &mut app, w, vec![]);
    assert_eq!(
        app.factory
            .store
            .conversations
            .turns
            .last()
            .map(|turn| turn.question.as_str()),
        Some("Create a task: Review the intake copy")
    );
    assert!(
        pos(&sent, "Message Factory…").is_some(),
        "a sent draft clears the composer"
    );
    frame(&ctx, &mut app, w, vec![ui_key(egui::Key::Escape)]);
    assert!(!app.factory.conversation.workspace);
    assert_eq!(app.factory.desk.selected, selected);
    click(&ctx, &mut app, w, "Read full request");
    let expanded = frame(&ctx, &mut app, w, vec![]);
    assert!(
        pos(&expanded, &objective).is_some(),
        "the complete text remains selectable in Original request"
    );
    assert_eq!(app.factory.store.intents[index].objective, objective);
}
#[test]
fn expanded_steps_keep_independent_saved_output_disclosures() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        crate::Options {
            demo: true,
            ..Default::default()
        },
    );
    app.open_factory();
    app.open_factory_desk_sample("interrupted");
    ctx.style_mut(|s| s.animation_time = 0.);
    ctx.options_mut(|o| o.warn_on_id_clash = true);
    let run = app.factory.store.runs.last_mut().unwrap();
    run.stages[0].summary = "First stage summary".into();
    run.stages[0].artifact = "## First stage full artifact".into();
    run.stages[1].summary = "Second stage summary".into();
    run.stages[1].artifact = "## Second stage full artifact".into();
    let first = run.stages[0].capability.label();
    let second = run.stages[1].capability.label();
    let w = 1250.;
    click(&ctx, &mut app, w, first);
    click(&ctx, &mut app, w, second);
    let out = frame(&ctx, &mut app, w, vec![]);
    for shape in &out.shapes {
        assert_no_id_clash(&shape.shape);
    }
    // Run Steps keep only concise summaries; full stage artifacts live in the Worker Output drawer.
    assert!(pos(&out, "First stage summary").is_some());
    assert!(pos(&out, "Second stage summary").is_some());
    assert!(pos(&out, "First stage full artifact").is_none());
    assert!(pos(&out, "Second stage full artifact").is_none());
}

fn assert_no_id_clash(shape: &egui::Shape) {
    match shape {
        egui::Shape::Text(t) => {
            let text = &t.galley.job.text;
            assert!(!text.contains("use of widget ID"), "{text}");
        }
        egui::Shape::Vec(children) => children.iter().for_each(assert_no_id_clash),
        _ => {}
    }
}

fn ui_key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn moving_the_mouse_never_changes_the_task_list_width() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        crate::Options {
            demo: true,
            ..Default::default()
        },
    );
    let mut widths = vec![];
    for step in 0..40 {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1500., 900.),
                )),
                events: vec![egui::Event::PointerMoved(egui::pos2(
                    60. + step as f32,
                    80. + 10. * step as f32,
                ))],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| app.task_desk(ui));
            },
        );
        let id = egui::Id::new("factory-approved-task-rail");
        widths.push(
            egui::containers::panel::PanelState::load(&ctx, id)
                .unwrap()
                .size()
                .x,
        );
    }
    assert!(widths.iter().all(|w| *w == 340.), "{widths:?}");
}
