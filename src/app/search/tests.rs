use super::*;

fn app(ctx: &egui::Context) -> Pui {
    Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Options {
            demo: true,
            ..Default::default()
        },
    )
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
fn frame(
    ctx: &egui::Context,
    app: &mut Pui,
    events: Vec<egui::Event>,
    size: Vec2,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| {
            app.search_inputs(ctx);
            app.sidebar(ctx);
            egui::CentralPanel::default().show(ctx, |_| {});
            app.spotlight(ctx);
        },
    )
}
#[test]
fn result_rows_are_single_line_compact_and_metadata_is_on_the_same_baseline() {
    for mode in [theme::Theme::Light, theme::Theme::Dark] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        mode.apply(&ctx);
        let mut rows = Vec::new();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, kind) in [Kind::Setting, Kind::Chat, Kind::Message]
                        .into_iter()
                        .enumerate()
                    {
                        let hit = Hit {
                            candidate: Candidate {
                                title: format!("Result {i}"),
                                project: PathBuf::from("/fixture/pui"),
                                cwd: PathBuf::new(),
                                path: None,
                                target: sidebar_tree::Target::Agent("a".into()),
                            },
                            detail: if kind == Kind::Setting {
                                "Settings · General".into()
                            } else {
                                "A matching message excerpt".into()
                            },
                            kind,
                            message: None,
                            attention: None,
                            action: None,
                        };
                        rows.push(view::result_row(ui, &hit, "matching", i == 0).rect);
                    }
                });
            },
        );
        assert!(rows.iter().all(|r| r.height() == view::ROW));
        assert_eq!(rows[1].top() - rows[0].bottom(), 0.0);
        assert_eq!(rows[2].top() - rows[1].bottom(), 0.0);
        for shape in output.shapes {
            if let egui::Shape::Text(text) = shape.shape {
                assert_eq!(text.galley.rows.len(), 1);
                assert!(
                    rows.iter()
                        .any(|row| row.contains(text.pos + text.galley.size() / 2.0))
                );
            }
        }
    }
}

#[test]
fn spotlight_preserves_sidebar_width_in_both_themes_and_zoom() {
    for theme in [theme::Theme::Light, theme::Theme::Dark] {
        for zoom in [0.8, 1.0, 1.4] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            app.prefs.color_styles.apply(&ctx, theme);
            ctx.set_zoom_factor(zoom);
            for width in [220.0, 254.0, 360.0] {
                let id = egui::Id::new("sessions-v4");
                ctx.data_mut(|data| {
                    data.insert_persisted(
                        id,
                        egui::containers::panel::PanelState {
                            rect: egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 800.0),
                            ),
                        },
                    )
                });
                let size = egui::vec2(1000.0, 800.0);
                frame(&ctx, &mut app, vec![], size);
                let before = egui::containers::panel::PanelState::load(&ctx, id)
                    .unwrap()
                    .rect
                    .width();
                app.open_search();
                for _ in 0..3 {
                    frame(&ctx, &mut app, vec![], size);
                }
                assert!(app.search_open);
                assert_eq!(
                    egui::containers::panel::PanelState::load(&ctx, id)
                        .unwrap()
                        .rect
                        .width(),
                    before
                );
                frame(&ctx, &mut app, vec![key(egui::Key::Escape)], size);
                assert!(!app.search_open);
                assert_eq!(
                    egui::containers::panel::PanelState::load(&ctx, id)
                        .unwrap()
                        .rect
                        .width(),
                    before
                );
            }
        }
    }
}
#[test]
fn settings_labels_and_aliases_are_searchable_without_values() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.spotlight.scope = Scope::Settings;
    for (query, title) in [
        ("sound", "Completion sound"),
        ("zoom", "Interface scale"),
        ("mcp", "MCP servers"),
        ("auto compact", "Auto compact at"),
        ("permission", "Permissions"),
    ] {
        app.search = query.into();
        app.build_search_hits();
        assert!(
            app.spotlight
                .hits
                .iter()
                .any(|h| h.candidate.title == title),
            "{query}"
        );
    }
    app.search = "sound".into();
    app.build_search_hits();
    let hit = app
        .spotlight
        .hits
        .iter()
        .find(|h| h.candidate.title == "Completion sound")
        .unwrap()
        .clone();
    let draft = "preserve the draft";
    app.draft = draft.into();
    let notifications = app.prefs.notifications;
    app.remember_navigation();
    app.activate_search_hit(hit);
    assert!(app.settings_open);
    assert_eq!(app.settings_view.location(), "Notifications");
    assert_eq!(app.draft, draft);
    assert!(app.prefs.notifications == notifications);
    let size = egui::vec2(1000.0, 800.0);
    frame(&ctx, &mut app, vec![], size);
    frame(&ctx, &mut app, vec![], size);
    app.navigate_history(false);
    assert!(!app.settings_open);
    assert_eq!(app.settings_view.location(), "Notifications");
}
#[test]
fn hidden_chats_are_not_searched_and_query_does_not_filter_sidebar() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let path = app.sessions[0].path.clone();
    app.prefs.chats.entry(path.clone()).or_default().hidden = true;
    assert!(
        !app.search_candidates()
            .iter()
            .any(|c| c.path.as_ref() == Some(&path))
    );
    app.search = "nothing could match this".into();
    app.build_search_hits();
    assert!(app.spotlight.hits.is_empty());
    assert!(!app.search_candidates().is_empty());
}
#[test]
fn blocked_search_never_hides_approvals_or_changes_settings() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.state
        .dialogs
        .push_back(json!({"id":"approval","method":"select"}));
    app.open_search();
    assert!(!app.search_open);
    assert_eq!(app.state.dialogs.len(), 1);
    app.spotlight.scope = Scope::Settings;
    app.search = "sound".into();
    app.build_search_hits();
    let hit = app.spotlight.hits[0].clone();
    app.activate_search_hit(hit);
    assert!(!app.settings_open);
}
#[test]
fn stale_message_results_are_discarded_on_query_or_scope_change() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let (tx, rx) = mpsc::channel();
    app.search = "old".into();
    app.spotlight.requested = Some(("old".into(), Scope::All));
    app.spotlight.rx = Some(rx);
    app.search = "new".into();
    app.spotlight.scope = Scope::Settings;
    app.refresh_search(&ctx);
    assert!(tx.send(Default::default()).is_err());
    assert!(app.spotlight.messages.hits.is_empty());
}

#[test]
fn opening_search_claims_focus_before_composer_can_send_in_the_same_frame() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.draft = "Do not send this".into();
    let mut window = eframe::Frame::_new_kittest();
    let size = egui::vec2(1400.0, 900.0);
    let mut run = |app: &mut Pui, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| eframe::App::update(app, ctx, &mut window),
        )
    };
    for _ in 0..3 {
        run(&mut app, vec![]);
    }
    let before = app.state.messages.len();
    ctx.memory_mut(|m| m.request_focus(egui::Id::new("composer")));
    let mut command_k = key(egui::Key::K);
    if let egui::Event::Key { modifiers, .. } = &mut command_k {
        *modifiers = egui::Modifiers::COMMAND;
    }
    run(
        &mut app,
        vec![
            command_k,
            egui::Event::Text("zoom".into()),
            key(egui::Key::Enter),
        ],
    );
    assert_eq!(app.draft, "Do not send this");
    assert_eq!(app.state.messages.len(), before);
}
#[test]
fn spotlight_keyboard_opens_setting_and_backdrop_cancels_without_navigation() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let size = egui::vec2(1000.0, 800.0);
    app.spotlight.scope = Scope::Settings;
    app.search = "zoom".into();
    app.open_search();
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![], size);
    }
    frame(&ctx, &mut app, vec![key(egui::Key::ArrowDown)], size);
    assert_eq!(app.spotlight.selected, 1);
    frame(&ctx, &mut app, vec![key(egui::Key::ArrowUp)], size);
    assert_eq!(app.spotlight.hits[0].candidate.title, "Interface scale");
    frame(&ctx, &mut app, vec![key(egui::Key::Enter)], size);
    assert!(app.settings_open);
    assert_eq!(app.settings_view.location(), "Appearance");
    app.open_search();
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![], size);
    }
    for pressed in [true, false] {
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(egui::pos2(3.0, 3.0)),
                egui::Event::PointerButton {
                    pos: egui::pos2(3.0, 3.0),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            size,
        );
    }
    assert!(!app.search_open);
    assert_eq!(app.settings_view.location(), "Appearance");
}
#[test]
fn chat_activity_never_rebuilds_moves_or_researches_an_open_list() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let size = egui::vec2(1000.0, 800.0);
    app.search = "context".into();
    app.open_search();
    app.spotlight.requested = Some(("context".into(), Scope::All));
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![], size);
    }
    let rect = || {
        egui::AreaState::load(&ctx, egui::Id::new("spotlight-search"))
            .unwrap()
            .rect()
    };
    let (hits, before) = (app.spotlight.hits.as_ptr(), rect());
    let cancel = app.spotlight.cancel.clone();
    for _ in 0..20 {
        // A streaming reply, a new title and a refreshed session list.
        app.state.prose_revision += 1;
        app.state.transcript_revision += 1;
        app.state.session_name = "Renamed context".into();
        for session in &mut app.sessions {
            session.modified = std::time::SystemTime::now();
        }
        frame(&ctx, &mut app, vec![], size);
        assert_eq!(hits, app.spotlight.hits.as_ptr(), "list was rebuilt");
        assert!(Arc::ptr_eq(&cancel, &app.spotlight.cancel));
        assert!(app.spotlight.rx.is_none());
        assert_eq!(before, rect());
    }
}

#[test]
fn late_results_keep_the_window_size_and_the_selected_result() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let size = egui::vec2(1000.0, 800.0);
    app.search = "context".into();
    app.open_search();
    app.spotlight.requested = Some(("context".into(), Scope::All));
    let (tx, rx) = mpsc::channel();
    app.spotlight.rx = Some(rx);
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![], size);
    }
    let rect = || {
        egui::AreaState::load(&ctx, egui::Id::new("spotlight-search"))
            .unwrap()
            .rect()
    };
    let before = rect();
    frame(&ctx, &mut app, vec![key(egui::Key::ArrowDown)], size);
    let selected = app.spotlight.hits[1].clone();
    let count = app.spotlight.hits.len();
    let message = Hit {
        candidate: app.search_candidates().remove(0),
        detail: "a passage about context".into(),
        kind: Kind::Message,
        message: None,
        attention: None,
        action: None,
    };
    tx.send(index::Found {
        hits: vec![message],
        ..Default::default()
    })
    .unwrap();
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![], size);
    }
    assert_eq!(app.spotlight.hits.len(), count + 1);
    assert!(app.spotlight.hits[app.spotlight.selected].same(&selected));
    assert!(
        app.spotlight.hits[count].kind == Kind::Message,
        "late results go last"
    );
    assert_eq!(before, rect());
    app.search = "zzz-no-match".into();
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![], size);
    }
    assert!(app.spotlight.hits.is_empty());
    assert_eq!(before, rect());
}

#[test]
fn tab_steps_through_filters_and_keeps_typing_in_the_field() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let size = egui::vec2(1000.0, 800.0);
    app.open_search();
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![], size);
    }
    for expected in Scope::ALL.into_iter().skip(1).chain([Scope::All]) {
        frame(&ctx, &mut app, vec![key(egui::Key::Tab)], size);
        assert_eq!(app.spotlight.scope, expected);
        frame(&ctx, &mut app, vec![], size);
        assert!(ctx.memory(|m| m.has_focus(egui::Id::new("spotlight-query"))));
    }
    let mut back = key(egui::Key::Tab);
    if let egui::Event::Key { modifiers, .. } = &mut back {
        *modifiers = egui::Modifiers::SHIFT;
    }
    frame(&ctx, &mut app, vec![back], size);
    assert_eq!(app.spotlight.scope, Scope::Files);
    frame(&ctx, &mut app, vec![egui::Event::Text("x".into())], size);
    assert_eq!(app.search, "x");
    // A filter is for one search; the next one starts with everything.
    app.close_search();
    app.open_search();
    assert_eq!(app.spotlight.scope, Scope::All);
}

fn pick(app: &mut Pui, query: &str, kind: Kind) -> Hit {
    app.open_search();
    app.search = query.into();
    app.build_search_hits();
    app.spotlight
        .hits
        .iter()
        .find(|hit| hit.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?} for {query}"))
        .clone()
}

#[test]
fn commands_skills_models_jobs_and_factory_tasks_are_found_and_open() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.draft = "keep this".into();
    app.state.commands = vec![
        serde_json::from_value(
            json!({"name":"skill:unity-cli","description":"Controls the Unity Editor"}),
        )
        .unwrap(),
    ];
    let messages = app.state.messages.len();
    let hit = pick(&mut app, "unity editor", Kind::Slash);
    app.activate_search_hit(hit);
    assert_eq!(app.draft, "/skill:unity-cli keep this");
    assert_eq!(app.state.messages.len(), messages, "nothing is sent");
    assert!(!app.search_open);

    let hidden = app.prefs.hide_sidebar;
    let hit = pick(&mut app, "session sidebar", Kind::Command);
    app.activate_search_hit(hit);
    app.menu_commands(&ctx);
    assert_ne!(app.prefs.hide_sidebar, hidden);

    let intent = app.factory.store.intents[0].clone();
    let hit = pick(&mut app, &intent.title, Kind::Factory);
    app.activate_search_hit(hit);
    assert!(app.factory.open && !app.search_open);

    if let Some(model) = app.configured_models().first().cloned() {
        let hit = pick(&mut app, &model.id, Kind::Model);
        app.activate_search_hit(hit);
        assert_eq!(app.settings_view.location(), "Models");
    }
    // An empty search stays short: recent chats only.
    app.open_search();
    app.search.clear();
    app.build_search_hits();
    assert!(app.spotlight.hits.iter().all(|hit| hit.kind == Kind::Chat));
}

#[test]
fn closest_titles_lead_and_long_groups_offer_the_rest() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.open_search();
    app.search = "completion sound".into();
    app.build_search_hits();
    assert_eq!(app.spotlight.hits[0].candidate.title, "Completion sound");
    app.search = "settings".into();
    app.build_search_hits();
    let group = app
        .spotlight
        .groups
        .iter()
        .find(|group| group.kind == Kind::Setting)
        .unwrap();
    assert!(group.shown == 5 || group.shown == group.total);
    let shown: usize = app.spotlight.groups.iter().map(|g| g.shown).sum();
    assert_eq!(shown, app.spotlight.hits.len());
}

#[test]
fn hiding_a_chat_removes_it_from_the_next_search() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let hit = {
        app.open_search();
        app.build_search_hits();
        app.spotlight
            .hits
            .iter()
            .find(|hit| hit.candidate.path.is_some())
            .unwrap()
            .clone()
    };
    let path = hit.candidate.path.clone().unwrap();
    app.prefs.chats.entry(path).or_default().hidden = true;
    app.activate_search_hit(hit);
    assert!(app.search_open);
    assert!(app.spotlight.notice.is_some());
}

#[test]
fn message_result_opens_current_owner_without_prompt_or_abort() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.state.session_file = Some("/fixture/live-search.jsonl".into());
    app.state.messages = vec![Message {
        role: "user".into(),
        text: "Find the matching passage".into(),
        timestamp: 42,
        ..Default::default()
    }];
    let (client, _, commands) = rpc::Client::stub_with_records();
    app.client = Some(client);
    app.connected = true;
    app.state.busy = true;
    app.ensure_agent();
    let owner = app.agents.active.clone();
    app.draft = "unsent draft".into();
    let candidate = app
        .search_candidates()
        .into_iter()
        .find(|c| c.path.as_deref() == Some(std::path::Path::new("/fixture/live-search.jsonl")))
        .unwrap();
    let found = index::search(
        app.search_sources(vec![candidate]),
        "matching",
        &Arc::new(AtomicBool::new(false)),
    );
    assert_eq!(found.hits.len(), 1);
    app.activate_search_hit(found.hits[0].clone());
    app.search_jump();
    assert_eq!(app.agents.active, owner);
    assert!(app.client.is_some() && app.state.busy);
    assert_eq!(app.draft, "unsent draft");
    assert!(app.spotlight.jump.is_none());
    assert!(commands.try_iter().all(|r| !matches!(
        r["type"].as_str(),
        Some("prompt" | "abort" | "switch_session")
    )));
}
#[test]
fn spotlight_bounds_fit_narrow_windows_and_long_unbroken_titles() {
    for theme in [theme::Theme::Light, theme::Theme::Dark] {
        for zoom in [0.8, 1.0, 1.4] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            app.prefs.color_styles.apply(&ctx, theme);
            ctx.set_zoom_factor(zoom);
            app.sessions[0].title = "unbroken".repeat(300);
            app.spotlight.scope = Scope::Chats;
            app.open_search();
            let size = egui::vec2(360.0, 560.0);
            for _ in 0..3 {
                frame(&ctx, &mut app, vec![], size);
            }
            let rect = egui::AreaState::load(&ctx, egui::Id::new("spotlight-search"))
                .unwrap()
                .rect();
            assert!(
                rect.left() >= 0.0 && rect.right() <= size.x + 1.0,
                "{rect:?}, zoom {zoom}"
            );
            assert!(
                rect.top() >= 0.0 && rect.bottom() <= size.y + 1.0,
                "{rect:?}, zoom {zoom}"
            );
        }
    }
}
