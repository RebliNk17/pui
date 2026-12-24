use super::*;

#[test]
fn app_controls_share_one_height_in_both_themes() {
    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        mode.apply(&ctx);
        let mut controls = Vec::new();
        let mut compact = Vec::new();
        let mut input = String::new();
        let mut enabled = true;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                controls.push(("Tasks", ui.button("Tasks").rect));
                controls.push(("Refresh", ui.button("Refresh").rect));
                controls.push(("Config", ui.button("Personal config").rect));
                controls.push(("Tab", theme::choice(ui, true, "MCP servers  8").rect));
                controls.push((
                    "Search",
                    ui.add(theme::text_field(&mut input, "Search resources"))
                        .rect,
                ));
                controls.push(("Icon", icons::button(ui, Icon::Details, "Details").rect));
                controls.push((
                    "Dropdown",
                    egui::ComboBox::from_id_salt("height-test")
                        .selected_text("Manual")
                        .show_ui(ui, |_| {})
                        .response
                        .rect,
                ));
                controls.push(("Number", ui.add(egui::DragValue::new(&mut 4)).rect));
                controls.push(("Navigation", navigation(ui, Page::General, true).rect));
                let toggle_row = ui.horizontal(|ui| toggle(ui, &mut enabled, "Toggle"));
                controls.push(("Toggle", toggle_row.response.rect));
                ui.scope(|ui| {
                    theme::compact_controls(ui);
                    compact.push(icons::button(ui, Icon::Plus, "Attach").rect.height());
                });
                compact.push(
                    icons::labeled_button(ui, Icon::Copy, "Copy", true)
                        .rect
                        .height(),
                );
                compact.push(
                    ui.add(egui::Button::new("Show 18 more").small().frame(false))
                        .rect
                        .height(),
                );
            });
        });
        for (label, rect) in controls {
            assert!(
                (rect.height() - theme::CONTROL_HEIGHT).abs() < 0.1,
                "{label}: {rect:?}"
            );
        }
        assert!(
            compact.iter().all(|height| *height < theme::CONTROL_HEIGHT),
            "Chat and Show more must remain compact: {compact:?}"
        );
    }
}

// Exercise the real sidebar with bounded, local egui frames; no app or preference store needed.
fn sidebar_frame(
    ctx: &egui::Context,
    view: &mut View,
    height: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(244.0, height),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| view.sidebar(ui));
        },
    )
}

fn visible_label(frame: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
    frame.shapes.iter().find_map(|s| {
        if let egui::Shape::Text(t) = &s.shape
            && t.galley.job.text == label
        {
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            if s.clip_rect.contains(rect.center()) {
                return Some(rect);
            }
        }
        None
    })
}

fn sidebar_click(ctx: &egui::Context, view: &mut View, height: f32, rect: egui::Rect) {
    let pos = rect.center();
    for pressed in [true, false] {
        sidebar_frame(
            ctx,
            view,
            height,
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

#[test]
fn settings_search_filters_groups_and_recovers_without_changing_page() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut view = View::default();
    let frame = sidebar_frame(&ctx, &mut view, 800.0, vec![]);
    assert_eq!(
        Page::all().collect::<std::collections::HashSet<_>>().len(),
        14
    );
    for (name, pages) in Page::GROUPS {
        assert!(visible_label(&frame, name).is_some(), "{name}");
        for page in pages {
            assert!(visible_label(&frame, page.title()).is_some(), "{page:?}");
        }
    }
    sidebar_click(
        &ctx,
        &mut view,
        800.0,
        visible_label(&frame, "Search settings").unwrap(),
    );
    let filtered = sidebar_frame(
        &ctx,
        &mut view,
        800.0,
        vec![egui::Event::Text("Tailscale".into())],
    );
    assert_eq!(view.page, Page::Remote);
    assert!(visible_label(&filtered, "Connections & tools").is_some());
    assert!(visible_label(&filtered, "Workspace").is_none());
    assert!(visible_label(&filtered, "Agent behavior").is_none());
    let empty = sidebar_frame(
        &ctx,
        &mut view,
        800.0,
        vec![egui::Event::Text("-no-match".into())],
    );
    assert!(visible_label(&empty, "No matching settings").is_some());
    assert!(visible_label(&empty, "Connections & tools").is_none());
    sidebar_click(
        &ctx,
        &mut view,
        800.0,
        visible_label(&empty, "Clear search").unwrap(),
    );
    let restored = sidebar_frame(&ctx, &mut view, 800.0, vec![]);
    assert!(view.search.is_empty());
    assert_eq!(view.page, Page::Remote);
    assert!(visible_label(&restored, "Workspace").is_some());
    assert!(visible_label(&restored, "Clear search").is_none());
    sidebar_frame(
        &ctx,
        &mut view,
        800.0,
        vec![egui::Event::Text("keyboard".into())],
    );
    assert_eq!(
        view.page,
        Page::Shortcuts,
        "Clearing returns focus to search"
    );
}

#[test]
fn short_settings_sidebar_scrolls_to_lower_pages_without_moving_search() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut view = View::default();
    let frame = sidebar_frame(&ctx, &mut view, 260.0, vec![]);
    let fixed = visible_label(&frame, "Search settings").unwrap();
    assert!(visible_label(&frame, Page::Remote.title()).is_none());
    sidebar_frame(
        &ctx,
        &mut view,
        260.0,
        vec![
            egui::Event::PointerMoved(egui::pos2(100.0, 170.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -1200.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    for _ in 0..8 {
        sidebar_frame(&ctx, &mut view, 260.0, vec![]);
    }
    let bottom = sidebar_frame(&ctx, &mut view, 260.0, vec![]);
    assert_eq!(visible_label(&bottom, "Search settings"), Some(fixed));
    let last =
        visible_label(&bottom, Page::Remote.title()).expect("last page should scroll into view");
    sidebar_click(&ctx, &mut view, 260.0, last);
    assert_eq!(view.page, Page::Remote);
}

#[test]
fn every_settings_page_stays_within_the_viewport_and_keeps_work_intact() {
    fn text(shape: &egui::Shape, output: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => output.push((
                t.galley.job.text.clone(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| text(s, output)),
            _ => {}
        }
    }
    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        for (width, zoom) in [(860.0, 1.0), (1480.0, 1.0), (1200.0, 1.4)] {
            let ctx = egui::Context::default();
            let mut app = Pui::new(
                &eframe::CreationContext::_new_kittest(ctx.clone()),
                Options {
                    demo: true,
                    demo_settings: true,
                    theme: Some(mode),
                    ..Default::default()
                },
            );
            ctx.set_zoom_factor(zoom);
            app.state.busy = true;
            app.draft = "Preserve this draft".into();
            for page in Page::all() {
                app.settings_view.page = page;
                let mut last = None;
                for _ in 0..4 {
                    last = Some(ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                Vec2::new(width, 960.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| app.session_settings(ctx),
                    ));
                }
                let mut labels = Vec::new();
                for shape in &last.unwrap().shapes {
                    text(&shape.shape, &mut labels);
                }
                let title = labels
                    .iter()
                    .find(|(s, r)| s == page.title() && r.left() > 244.0)
                    .expect("Settings page title")
                    .1;
                assert!(title.left() >= 268.0);
                for (label, rect) in &labels {
                    assert!(
                        rect.right() <= ctx.screen_rect().right() + 1.0,
                        "{page:?} at {width}/{zoom}: {label}: {rect:?}"
                    );
                }
                assert!(app.state.busy);
                assert_eq!(app.draft, "Preserve this draft");
            }
        }
    }
}

#[test]
fn permissions_sandbox_toggles_render_enforce_dependency_and_propagate() {
    fn toggle_state(ctx: &egui::Context, title: &str) -> (egui::Rect, bool) {
        ctx.data(|d| {
            d.get_temp::<(egui::Rect, bool)>(egui::Id::new(("settings-toggle-rect", title)))
                .unwrap_or_else(|| panic!("missing toggle rect for {title}"))
        })
    }

    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                demo_settings: true,
                theme: Some(mode),
                ..Default::default()
            },
        );
        app.demo = false;
        let (client, _tx, commands) = rpc::Client::stub_with_commands();
        app.client = Some(client);
        app.settings_view.page = Page::Permissions;
        app.prefs.settings.local_sandbox = false;
        app.prefs.settings.strict_sandbox = false;

        let run_frame = |app: &mut Pui, events: Vec<egui::Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1100.0, 1100.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.session_settings(ctx),
            )
        };
        let click = |app: &mut Pui, pos: egui::Pos2| {
            for pressed in [true, false] {
                let _ = run_frame(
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
        };

        let _ = run_frame(&mut app, vec![]);
        let _ = run_frame(&mut app, vec![]);
        let (local_rect, local_enabled) = toggle_state(&ctx, "Local sandbox");
        let (strict_rect, strict_enabled) = toggle_state(&ctx, "Strict sandbox mode");

        assert_eq!(local_enabled, crate::sandbox::is_supported());
        assert!(
            !strict_enabled,
            "Strict sandbox must be disabled when Local sandbox is off"
        );

        // Clicking disabled Strict toggle must not enable it.
        click(&mut app, strict_rect.center());
        assert!(!app.prefs.settings.strict_sandbox);

        if crate::sandbox::is_supported() {
            // Enable Local sandbox and verify /pui-settings propagation.
            click(&mut app, local_rect.center());
            assert!(app.prefs.settings.local_sandbox);
            assert!(!app.prefs.settings.strict_sandbox);
            let sent: Vec<_> = commands.try_iter().collect();
            assert!(
                sent.iter().any(|cmd| {
                    cmd["message"].as_str().is_some_and(|m| {
                        m.starts_with("/pui-settings ") && m.contains("\"localSandbox\":true")
                    })
                }),
                "expected /pui-settings with localSandbox:true, got: {sent:?}"
            );

            let _ = run_frame(&mut app, vec![]);
            let (strict_rect, strict_enabled) = toggle_state(&ctx, "Strict sandbox mode");
            assert!(
                strict_enabled,
                "Strict sandbox must unlock when Local sandbox is on"
            );

            // Enable Strict sandbox mode.
            click(&mut app, strict_rect.center());
            assert!(app.prefs.settings.local_sandbox);
            assert!(app.prefs.settings.strict_sandbox);
            let sent: Vec<_> = commands.try_iter().collect();
            assert!(
                sent.iter().any(|cmd| {
                    cmd["message"].as_str().is_some_and(|m| {
                        m.starts_with("/pui-settings ") && m.contains("\"strictSandbox\":true")
                    })
                }),
                "expected /pui-settings with strictSandbox:true, got: {sent:?}"
            );

            // Disabling Local sandbox must also clear Strict sandbox mode.
            let (local_rect, _) = toggle_state(&ctx, "Local sandbox");
            click(&mut app, local_rect.center());
            assert!(!app.prefs.settings.local_sandbox);
            assert!(!app.prefs.settings.strict_sandbox);
        }
    }

    // Search entries include both sandbox toggles under Permissions.
    let entries: Vec<_> = search_entries().collect();
    assert!(
        entries
            .iter()
            .any(|e| e.title == "Local sandbox" && e.page == "Permissions")
    );
    assert!(
        entries
            .iter()
            .any(|e| e.title == "Strict sandbox mode" && e.page == "Permissions")
    );
}

#[test]
fn permissions_auto_rules_and_fallback_render_edit_and_propagate_in_both_themes() {
    fn toggle_state(ctx: &egui::Context, title: &str) -> (egui::Rect, bool) {
        ctx.data(|d| {
            d.get_temp::<(egui::Rect, bool)>(egui::Id::new(("settings-toggle-rect", title)))
                .unwrap_or_else(|| panic!("missing toggle rect for {title}"))
        })
    }
    fn editor_rect(ctx: &egui::Context, title: &str) -> egui::Rect {
        ctx.data(|d| {
            d.get_temp::<egui::Rect>(egui::Id::new(("settings-rule-editor", title)))
                .unwrap_or_else(|| panic!("missing rule editor rect for {title}"))
        })
    }

    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        let ctx = egui::Context::default();
        let mut app = Pui::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            Options {
                demo: true,
                demo_settings: true,
                theme: Some(mode),
                ..Default::default()
            },
        );
        app.demo = false;
        let (client, _tx, commands) = rpc::Client::stub_with_commands();
        app.client = Some(client);
        app.settings_view.page = Page::Permissions;
        app.prefs.settings.auto_allow_rules = vec!["cargo test*".into()];
        app.prefs.settings.auto_deny_rules = vec!["git push*".into()];
        app.prefs.settings.auto_fallback_prompt = true;

        let run_frame = |app: &mut Pui, events: Vec<egui::Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1100.0, 1400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.session_settings(ctx),
            )
        };
        let click = |app: &mut Pui, pos: egui::Pos2| {
            for pressed in [true, false] {
                let _ = run_frame(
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
        };

        let _ = run_frame(&mut app, vec![]);
        let _ = run_frame(&mut app, vec![]);
        let (fallback_rect, fallback_enabled) = toggle_state(&ctx, "Interactive approval fallback");
        assert!(fallback_enabled);
        let allow_rect = editor_rect(&ctx, "Allow rules");
        let deny_rect = editor_rect(&ctx, "Deny rules");
        assert!(allow_rect.width() > 200.0 && allow_rect.height() > 20.0);
        assert!(deny_rect.width() > 200.0 && deny_rect.height() > 20.0);
        assert_eq!(app.settings_view.auto_allow_text, "cargo test*");
        assert_eq!(app.settings_view.auto_deny_text, "git push*");

        // Toggling Interactive approval fallback updates settings and propagates /pui-settings.
        click(&mut app, fallback_rect.center());
        assert!(!app.prefs.settings.auto_fallback_prompt);
        let sent: Vec<_> = commands.try_iter().collect();
        assert!(
            sent.iter().any(|cmd| {
                cmd["message"].as_str().is_some_and(|m| {
                    m.starts_with("/pui-settings ") && m.contains("\"autoFallbackPrompt\":false")
                })
            }),
            "expected /pui-settings with autoFallbackPrompt:false, got: {sent:?}"
        );

        // Focus Allow rules editor and type an additional line; verify normalized rules propagate.
        click(&mut app, allow_rect.center());
        let _ = run_frame(
            &mut app,
            vec![
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Text("npm test*".into()),
            ],
        );
        assert!(
            app.prefs
                .settings
                .auto_allow_rules
                .iter()
                .any(|r| r.contains("npm test*")),
            "expected Allow rules to include typed rule, got: {:?}",
            app.prefs.settings.auto_allow_rules
        );
        let sent: Vec<_> = commands.try_iter().collect();
        assert!(
            sent.iter().any(|cmd| {
                cmd["message"].as_str().is_some_and(|m| {
                    m.starts_with("/pui-settings ")
                        && m.contains("\"autoAllowRules\"")
                        && m.contains("npm test*")
                })
            }),
            "expected /pui-settings with updated autoAllowRules, got: {sent:?}"
        );
    }

    let entries: Vec<_> = search_entries().collect();
    assert!(
        entries
            .iter()
            .any(|e| e.title == "Auto mode rules" && e.page == "Permissions")
    );
    assert!(
        entries
            .iter()
            .any(|e| e.title == "Interactive approval fallback" && e.page == "Permissions")
    );
}

#[test]
fn auto_archive_defaults_to_30_days_and_spares_pinned_active_and_unarchived_chats() {
    let ctx = egui::Context::default();
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Options::default(),
    );
    app.demo = false;
    assert_eq!(app.prefs.auto_archive_after_days(), 30);

    let now = std::time::SystemTime::now();
    let stale_time = now - Duration::from_secs(40 * 86_400);
    let recent_time = now - Duration::from_secs(5 * 86_400);
    let make = |name: &str, modified| Session {
        path: PathBuf::from(format!("/tmp/auto-archive-{name}.jsonl")),
        cwd: PathBuf::from("/tmp"),
        project: PathBuf::from("/tmp"),
        title: name.into(),
        modified,
        created: None,
    };
    let stale = make("stale", stale_time);
    let recent = make("recent", recent_time);
    let pinned = make("pinned", stale_time);
    let active = make("active", stale_time);
    let exempt = make("exempt", stale_time);

    app.prefs
        .chats
        .entry(app.chat_prefs_path(&pinned.path))
        .or_default()
        .pinned = true;
    app.prefs
        .chats
        .entry(app.chat_prefs_path(&exempt.path))
        .or_default()
        .auto_archive_exempt = true;
    app.state.session_file = Some(active.path.display().to_string());
    app.local_sessions = vec![
        stale.clone(),
        recent.clone(),
        pinned.clone(),
        active.clone(),
        exempt.clone(),
    ];
    app.merge_sessions();

    assert!(app.prefs.chats[&app.chat_prefs_path(&stale.path)].archived);
    assert!(
        !app.prefs
            .chats
            .get(&app.chat_prefs_path(&recent.path))
            .is_some_and(|m| m.archived)
    );
    assert!(!app.prefs.chats[&app.chat_prefs_path(&pinned.path)].archived);
    assert!(
        !app.prefs
            .chats
            .get(&app.chat_prefs_path(&active.path))
            .is_some_and(|m| m.archived)
    );
    assert!(!app.prefs.chats[&app.chat_prefs_path(&exempt.path)].archived);

    // Turning auto-archive off (0 days) stops archiving new stale chats.
    app.prefs.auto_archive_days = Some(0);
    let stale_two = make("stale-two", stale_time);
    app.local_sessions.push(stale_two.clone());
    app.merge_sessions();
    assert!(
        !app.prefs
            .chats
            .get(&app.chat_prefs_path(&stale_two.path))
            .is_some_and(|m| m.archived)
    );
}

fn settings_app(ctx: &egui::Context) -> Pui {
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Options {
            demo: true,
            demo_settings: true,
            ..Default::default()
        },
    );
    app.prefs.remote.enabled = true;
    app
}
fn settings_frame(ctx: &egui::Context, app: &mut Pui, time: f64) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1300.0, 700.0),
            )),
            ..Default::default()
        },
        |ctx| app.session_settings(ctx),
    )
}
fn seen(ctx: &egui::Context, anchor: &str) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp(egui::Id::new(("reveal-seen", anchor))))
}
/// The outline drawn around a revealed setting.
fn outline(ctx: &egui::Context, output: &egui::FullOutput) -> Option<egui::Rect> {
    let accent = theme::palette(ctx).accent;
    output.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.stroke.width == 1.5 && r.stroke.color == accent => {
            s.clip_rect.contains(r.rect.center()).then_some(r.rect)
        }
        _ => None,
    })
}

#[test]
fn every_search_entry_opens_scrolls_to_and_marks_its_setting() {
    let ctx = egui::Context::default();
    let mut app = settings_app(&ctx);
    let mut time = 10.0;
    for entry in search_entries().filter(|entry| !entry.is_page()) {
        app.settings_view.reveal(&ctx, &entry);
        let mut marked = None;
        for _ in 0..12 {
            time += 0.02;
            marked = outline(&ctx, &settings_frame(&ctx, &mut app, time));
        }
        assert_eq!(app.settings_view.page.title(), entry.page);
        let marked = marked.unwrap_or_else(|| panic!("{} › {}", entry.page, entry.title));
        assert!(
            marked.top() >= 0.0 && marked.top() < 700.0,
            "{} is at {marked:?}",
            entry.title
        );
        assert!(
            seen(&ctx, entry.anchor).is_some(),
            "{} fell back to {:?}",
            entry.title,
            entry.fallback
        );
        time += 5.0;
        settings_frame(&ctx, &mut app, time);
        time += 0.02;
        let settled = settings_frame(&ctx, &mut app, time);
        assert!(
            outline(&ctx, &settled).is_none(),
            "{} stays marked",
            entry.title
        );
    }
}

#[test]
fn every_setting_row_is_searchable() {
    let ctx = egui::Context::default();
    let mut app = settings_app(&ctx);
    let anchors: std::collections::BTreeSet<_> =
        search_entries().map(|entry| entry.anchor).collect();
    // Rows drawn by the shared `row` helper, read from source so hidden ones count too.
    let sources = [
        include_str!("page.rs"),
        include_str!("providers.rs"),
        include_str!("providers/accounts.rs"),
        include_str!("../remote_host.rs"),
        include_str!("../pi_folder.rs"),
        include_str!("../autocompact.rs"),
    ];
    let row = row_titles(&sources);
    assert!(row.len() > 40, "{row:?}");
    // Not settings: a status placeholder, and the pairing form (found as "Cloud host").
    let ignored = ["No connected accounts yet", "Pair cloud host"];
    let missing: Vec<_> = row
        .iter()
        .filter(|title| !anchors.contains(title.as_str()) && !ignored.contains(&title.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "Add these to settings/search_index.rs: {missing:?}"
    );
    settings_frame(&ctx, &mut app, 1.0);
}

/// Literal titles of `row(ui, "Title", …)` calls outside test modules.
fn row_titles(sources: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for source in sources {
        let source = source.split("\nmod tests {").next().unwrap();
        for name in ["row(", "page_row("] {
            for (at, _) in source.match_indices(name) {
                let before = source[..at].chars().next_back().unwrap_or(' ');
                if before.is_alphanumeric() || before == '_' {
                    continue;
                }
                let rest = source[at + name.len()..].trim_start();
                let Some(rest) = rest.strip_prefix("ui,").map(str::trim_start) else {
                    continue;
                };
                if let Some(title) = rest.strip_prefix('"').and_then(|r| r.split('"').next()) {
                    out.push(title.to_owned());
                }
            }
        }
    }
    out
}

#[test]
fn settings_sidebar_search_lists_matching_settings_and_opens_them() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut view = View {
        search: "compact".into(),
        ..Default::default()
    };
    let frame = sidebar_frame(&ctx, &mut view, 800.0, vec![]);
    let row = visible_label(&frame, "Auto compact at").expect("matching setting is listed");
    sidebar_click(&ctx, &mut view, 800.0, row);
    assert_eq!(view.page, Page::General);
    assert_eq!(view.search, "compact");
    assert!(reveal::wants(&ctx, "Auto compact at"));
}

#[test]
fn settings_search_icon_and_text_share_the_center_of_the_box() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut view = View::default();
    sidebar_frame(&ctx, &mut view, 800.0, vec![]);
    let frame = sidebar_frame(&ctx, &mut view, 800.0, vec![]);
    let hint = visible_label(&frame, "Search settings").unwrap();
    let icon = ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("settings-search-icon")))
        .unwrap();
    let field = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.rect.contains_rect(icon) && r.rect.height() < 40.0 => {
                Some(r.rect)
            }
            _ => None,
        })
        .unwrap();
    assert!((icon.center().y - field.center().y).abs() <= 0.6);
    assert!((hint.center().y - field.center().y).abs() <= 1.0);
    assert!((field.height() - theme::CONTROL_HEIGHT).abs() <= 1.0);
    let row = visible_label(&frame, Page::General.title()).unwrap();
    assert!((hint.left() - row.left()).abs() <= 1.0, "{hint:?} {row:?}");
    let widest = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.rect.contains_rect(row) && r.rect.height() < 40.0 => {
                Some(r.rect)
            }
            _ => None,
        })
        .next()
        .unwrap();
    assert!((field.left() - widest.left()).abs() <= 1.0);
    assert!(
        (field.right() - widest.right()).abs() <= 1.0,
        "{field:?} {widest:?}"
    );
    sidebar_click(&ctx, &mut view, 800.0, icon);
    sidebar_frame(
        &ctx,
        &mut view,
        800.0,
        vec![egui::Event::Text("key".into())],
    );
    assert_eq!(view.search, "key", "the icon focuses the field");
}
