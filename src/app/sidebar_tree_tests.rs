use super::*;
fn app() -> Pui {
    Pui::new(
        &eframe::CreationContext::_new_kittest(egui::Context::default()),
        Options {
            demo: true,
            ..Default::default()
        },
    )
}
fn session(path: &str, title: &str) -> Session {
    Session {
        path: path.into(),
        cwd: "/fixture/project".into(),
        project: "/fixture/project".into(),
        title: title.into(),
        created: None,
        modified: SystemTime::now(),
    }
}
fn fixture() -> Pui {
    let mut app = app();
    app.sessions.clear();
    app.state = State {
        session_name: "Parent agent".into(),
        session_file: Some("/fixture/parent.jsonl".into()),
        ..Default::default()
    };
    app.demo_agent_tree();
    let root = app.agents.active.clone();
    let children = app.agents.nodes[&root].children.clone();
    for (index, id) in children.iter().enumerate() {
        let path = PathBuf::from(format!("/fixture/child-{index}.jsonl"));
        app.agents.nodes.get_mut(id).unwrap().path = Some(path.clone());
        app.agents.parked.get_mut(id).unwrap().state.session_file =
            Some(path.display().to_string());
        app.sessions.push(session(
            path.to_str().unwrap(),
            &format!("Duplicated child {index}"),
        ));
    }
    app.sessions
        .push(session("/fixture/parent.jsonl", "Parent agent"));
    app
}
fn labels(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(t) => out.push((
            t.galley.job.text.clone(),
            egui::Rect::from_min_size(t.pos, t.galley.size()),
        )),
        egui::Shape::Vec(v) => {
            for s in v {
                labels(s, out)
            }
        }
        _ => {}
    }
}
fn render(app: &mut Pui, events: Vec<egui::Event>) -> egui::FullOutput {
    app.ctx.clone().run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 850.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| app.sidebar(ctx),
    )
}
fn click(app: &mut Pui, point: egui::Pos2) {
    for pressed in [true, false] {
        render(
            app,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}
#[test]
fn sidebar_running_rows_stay_above_idle_and_stable_across_activity_and_completion() {
    for projects in [false, true] {
        for mode in [theme::Theme::Light, theme::Theme::Dark] {
            let mut app = fixture();
            mode.apply(&app.ctx);
            app.ctx.set_zoom_factor(1.3);
            app.projects = projects;
            app.state.busy = true;
            app.prefs.sidebar_view.metadata = false;
            let root = app.agents.active.clone();
            app.agents.nodes.get_mut(&root).unwrap().children.clear();
            let ids: Vec<_> = app.agents.nodes.keys().cloned().collect();
            for id in &ids {
                let node = app.agents.nodes.get_mut(id).unwrap();
                node.parent = None;
                node.status = "Working…".into();
            }
            app.sessions
                .push(session("/fixture/idle.jsonl", "Newest idle chat"));
            let titles: Vec<_> = ids
                .iter()
                .map(|id| app.agents.nodes[id].name.clone())
                .collect();
            let positions = |output: &egui::FullOutput, running_count: usize| {
                let mut text = Vec::new();
                for shape in &output.shapes {
                    labels(&shape.shape, &mut text);
                }
                let mut rows: Vec<_> = titles
                    .iter()
                    .enumerate()
                    .map(|(i, title)| {
                        (
                            i,
                            text.iter()
                                .find(|(label, _)| label == title)
                                .unwrap()
                                .1
                                .center()
                                .y,
                        )
                    })
                    .collect();
                rows.sort_by(|a, b| a.1.total_cmp(&b.1));
                let idle = text
                    .iter()
                    .find(|(label, _)| label == "Newest idle chat")
                    .unwrap()
                    .1
                    .center()
                    .y;
                assert!(rows.iter().take(running_count).all(|(_, y)| *y < idle));
                rows.into_iter().map(|(i, _)| i).collect::<Vec<_>>()
            };
            render(&mut app, vec![]);
            let initial = positions(&render(&mut app, vec![]), 3);
            for offset in 1..=3 {
                let id = &ids[initial[2]];
                app.agents.nodes.get_mut(id).unwrap().last_activity =
                    Some(SystemTime::now() + Duration::from_secs(offset));
                app.sessions.reverse();
                assert_eq!(positions(&render(&mut app, vec![]), 3), initial);
            }
            let first = &ids[initial[0]];
            app.agents.nodes.get_mut(first).unwrap().status = "Idle".into();
            if *first == root {
                app.state.busy = false;
            }
            assert_eq!(
                positions(&render(&mut app, vec![]), 2),
                [initial[1], initial[2], initial[0]]
            );
        }
    }
}

#[test]
fn fork_parent_metadata_survives_cleanup_and_invalidates_cached_tree() {
    let mut app = fixture();
    app.agents = Default::default();
    let child = app.sessions[0].path.clone();
    let parent = app.sessions.last().unwrap().path.clone();
    let (_, before) = cached_listing(&mut app);
    assert!(before.iter().any(|row| row.path.as_ref() == Some(&child)));
    let meta = app.prefs.chats.entry(child.clone()).or_default();
    assert!(meta.is_empty());
    meta.parent_session = Some(parent.clone());
    assert!(!meta.is_empty());
    let (_, after) = cached_listing(&mut app);
    assert!(!after.iter().any(|row| row.path.as_ref() == Some(&child)));
    let root = after
        .iter()
        .find(|row| row.path.as_ref() == Some(&parent))
        .unwrap();
    assert!(
        root.children
            .iter()
            .any(|row| row.path.as_ref() == Some(&child))
    );
}

#[test]
fn unloaded_parent_link_is_not_erased_when_saving() {
    let mut app = fixture();
    let root = app.agents.active.clone();
    let child = app.agents.nodes[&root].children[0].clone();
    app.prefs.agent_tree = app.agent_records();
    app.agents.nodes.remove(&root);
    app.agents.nodes.get_mut(&child).unwrap().parent = None;
    let saved = app.agent_records();
    let record = saved.iter().find(|r| r.id == child).unwrap();
    assert_eq!(record.parent.as_deref(), Some(root.as_str()));
}

#[test]
fn pinned_and_hidden_descendants_are_reachable_once_without_their_parent() {
    let mut app = fixture();
    let hidden_path = app.sessions[0].path.clone();
    let pinned_path = app.sessions[1].path.clone();
    app.prefs
        .chats
        .entry(hidden_path.clone())
        .or_default()
        .hidden = true;
    let meta = app.prefs.chats.entry(pinned_path.clone()).or_default();
    meta.pinned = true;
    meta.hidden = true;
    let (pinned, rows) = listing(&app);
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].path.as_ref(), Some(&pinned_path));
    fn count(rows: &[Branch], path: &PathBuf) -> usize {
        rows.iter()
            .map(|row| usize::from(row.path.as_ref() == Some(path)) + count(&row.children, path))
            .sum()
    }
    assert_eq!(count(&rows, &pinned_path), 0);
    assert_eq!(count(&rows, &hidden_path), 0);
    app.show_hidden = true;
    let (pinned, rows) = listing(&app);
    assert_eq!(pinned.len(), 1);
    assert_eq!(count(&rows, &hidden_path), 1);
    assert_eq!(count(&rows, &pinned_path), 0);
}

#[test]
fn light_sidebar_uses_working_rings_and_saturated_settled_dots() {
    for projects in [false, true] {
        let mut app = fixture();
        app.projects = projects;
        theme::Theme::Light.apply(&app.ctx);
        for _ in 0..3 {
            render(&mut app, vec![]);
        }
        let output = render(&mut app, vec![]);
        let dots: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Circle(c) if c.radius >= 4.0 && c.radius <= 4.5 => Some(c),
                _ => None,
            })
            .collect();
        assert!(
            dots.iter()
                .any(|c| c.radius == 4.5 && c.fill == Color32::from_rgb(0, 101, 50)),
            "Root idle status stays green"
        );
        assert!(
            output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Path(path) if path.points.len() == 17
                    && path.stroke.color == egui::epaint::ColorMode::Solid(theme::palette(&app.ctx).accent)
            )),
            "Observed working children use an unobscured activity ring, not a filled dot"
        );
        assert!(
            dots.iter()
                .any(|c| c.radius == 4.0 && c.fill == Color32::from_rgb(0, 101, 50)),
            "Compact idle status stays green"
        );
    }
}

#[test]
fn agent_sessions_are_deduplicated_and_nested_even_when_child_is_more_recent() {
    let app = fixture();
    let forest = forest(&app);
    assert_eq!(forest.len(), 1);
    assert_eq!(forest[0].title, "Parent agent");
    assert_eq!(forest[0].children.len(), 2);
    assert!(
        forest[0]
            .children
            .iter()
            .all(|c| matches!(&c.target, Target::Agent(_)))
    );
    assert!(forest[0].matches("model capabilities"));
    assert!(!forest[0].matches("missing result"));
}
#[test]
fn managed_root_aliases_reuse_one_row_and_the_existing_agent() {
    let mut app = fixture();
    crate::runtime::with_session_path_alias(
        std::path::Path::new("/fixture"),
        std::path::Path::new("/Fixture"),
        || {
            // Discovery retains Pi's configured root; runtime state can return
            // the canonical on-disk spelling. Neither represents a new chat.
            let child = app.agents.nodes[&app.agents.active].children[0].clone();
            let canonical = PathBuf::from("/Fixture/child-0.jsonl");
            app.agents.nodes.get_mut(&child).unwrap().path = Some(canonical.clone());
            app.agents
                .parked
                .get_mut(&child)
                .unwrap()
                .state
                .session_file = Some(canonical.display().to_string());
            assert_eq!(
                app.agent_for_path(std::path::Path::new("/fixture/child-0.jsonl")),
                Some(child.clone())
            );
            let rows = forest(&app);
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0].children.len(),
                2,
                "one row per child, no alias duplicates"
            );
            app.view_agent(&child);
            let rows = forest(&app);
            let row = rows[0]
                .children
                .iter()
                .find(|row| row.target == Target::Agent(child.clone()))
                .unwrap();
            assert!(row.active(&app));
            // A real fork and a case-distinct filename must remain independent.
            app.sessions
                .push(session("/fixture/fork.jsonl", "Inspect model capabilities"));
            app.sessions.push(session(
                "/fixture/Child-0.jsonl",
                "Inspect model capabilities",
            ));
            assert_eq!(forest(&app).len(), 3);
        },
    );
}

#[test]
fn managed_root_alias_preserves_hidden_pinned_title_project_and_parent_metadata() {
    crate::runtime::with_session_path_alias(
        std::path::Path::new("/fixture"),
        std::path::Path::new("/Fixture"),
        || {
            let mut app = app();
            app.agents = Default::default();
            app.state = State::default();
            app.sessions = vec![
                session("/fixture/parent.jsonl", "Parent"),
                session("/fixture/child.jsonl", "Discovered title"),
            ];
            app.prefs.chats.clear();
            let saved = PathBuf::from("/Fixture/child.jsonl");
            app.prefs.chats.insert(
                saved.clone(),
                sidebar::ChatPrefs {
                    title: Some("My saved name".into()),
                    project: Some("/organized".into()),
                    pinned: true,
                    archived: true,
                    hidden: true,
                    parent_session: Some("/Fixture/parent.jsonl".into()),
                    ..Default::default()
                },
            );
            // Metadata refresh can cache the other spelling's automatic title.
            app.refresh_session_titles();
            let rows = forest(&app);
            assert_eq!(rows.len(), 1);
            let child = &rows[0].children[0];
            assert_eq!(child.title, "My saved name");
            assert_eq!(child.project, PathBuf::from("/organized"));
            assert!(child.hidden && child.pinned && child.archived);
            assert_eq!(app.session_title(&app.sessions[1]), "My saved name");
            assert_eq!(app.chat_prefs_path(&app.sessions[1].path), saved);
            // Changes target the saved record, not a shadow copy. A hidden,
            // unpinned chat stays absent from the ordinary listing.
            let path = app.chat_prefs_path(&app.sessions[1].path);
            app.prefs.chats.get_mut(&path).unwrap().pinned = false;
            let (pinned, visible) = listing(&app);
            assert!(pinned.is_empty());
            assert!(visible[0].children.is_empty());
            app.prefs.chats.get_mut(&path).unwrap().hidden = false;
            let (_, visible) = listing(&app);
            assert_eq!(visible[0].children.len(), 1);
            // Case-distinct suffix metadata must not attach to another file.
            assert!(
                app.chat_prefs(std::path::Path::new("/fixture/Child.jsonl"))
                    .is_none()
            );
        },
    );
}

#[test]
fn aliased_agent_menu_unpins_saved_record_without_masking_hidden_or_title() {
    crate::runtime::with_session_path_alias(
        std::path::Path::new("/fixture"),
        std::path::Path::new("/Fixture"),
        || {
            let mut app = fixture();
            let saved = PathBuf::from("/Fixture/child-0.jsonl");
            app.prefs.chats.insert(
                saved.clone(),
                sidebar::ChatPrefs {
                    title: Some("Saved aliased child".into()),
                    pinned: true,
                    hidden: true,
                    ..Default::default()
                },
            );
            for _ in 0..3 {
                render(&mut app, vec![]);
            }
            let mut text = Vec::new();
            for shape in render(&mut app, vec![]).shapes {
                labels(&shape.shape, &mut text);
            }
            let pos = text
                .iter()
                .find(|(text, _)| text == "Saved aliased child")
                .unwrap()
                .1
                .center();
            for pressed in [true, false] {
                render(
                    &mut app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Secondary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            text.clear();
            for shape in render(&mut app, vec![]).shapes {
                labels(&shape.shape, &mut text);
            }
            let unpin = text
                .iter()
                .find(|(text, _)| text == "Unpin")
                .unwrap()
                .1
                .center();
            click(&mut app, unpin);
            assert!(!app.prefs.chats[&saved].pinned);
            assert!(app.prefs.chats[&saved].hidden);
            assert_eq!(
                app.prefs.chats[&saved].title.as_deref(),
                Some("Saved aliased child")
            );
            assert_eq!(
                app.chat_prefs_path(std::path::Path::new("/fixture/child-0.jsonl")),
                saved
            );
        },
    );
}

#[test]
fn agent_tree_is_in_the_project_list_once_and_child_click_keeps_parent_draft() {
    for projects in [false, true] {
        let mut app = fixture();
        app.projects = projects;
        app.demo = false;
        app.client = Some(rpc::Client::stub());
        app.state.busy = true;
        app.draft = "unsent parent".into();
        let parent = app.agents.active.clone();
        let child = app.agents.nodes[&parent].children[0].clone();
        for _ in 0..3 {
            render(&mut app, vec![]);
        }
        let mut text = Vec::new();
        for s in render(&mut app, vec![]).shapes {
            labels(&s.shape, &mut text);
        }
        assert_eq!(text.iter().filter(|(s, _)| s == "Parent agent").count(), 1);
        assert!(!text.iter().any(|(s, _)| s == "AGENT WORKFLOWS"));
        let root = text.iter().find(|(s, _)| s == "Parent agent").unwrap().1;
        let worker = text
            .iter()
            .find(|(s, _)| s == "Inspect model capabilities")
            .unwrap()
            .1;
        assert!(worker.left() > root.left());
        assert!(worker.top() > root.bottom());
        click(&mut app, worker.center());
        assert_eq!(app.agents.active, child);
        assert!(app.agents.parked[&parent].state.busy);
        app.draft = "child follow-up".into();
        app.view_agent(&parent);
        assert_eq!(app.draft, "unsent parent");
        app.view_agent(&child);
        assert_eq!(app.draft, "child follow-up");
    }
}
#[test]
fn disclosure_click_only_collapses_children_and_state_roundtrips() {
    let mut app = fixture();
    for _ in 0..3 {
        render(&mut app, vec![]);
    }
    let root = app.agents.active.clone();
    let mut text = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        labels(&shape.shape, &mut text);
    }
    let key = forest(&app)[0].key.clone();
    let toggle = app
        .ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::new(("sidebar-disclosure-rect", &key))))
        .unwrap();
    click(&mut app, toggle.center());
    assert!(app.prefs.closed_threads.contains(&key));
    assert_eq!(app.agents.active, root);
    let mut hidden = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        labels(&shape.shape, &mut hidden);
    }
    assert!(
        !hidden
            .iter()
            .any(|(s, _)| s == "Inspect model capabilities")
    );
    let saved: Preferences =
        serde_json::from_value(serde_json::to_value(&app.prefs).unwrap()).unwrap();
    assert!(saved.closed_threads.contains(&key));
    click(&mut app, toggle.center());
    assert!(!app.prefs.closed_threads.contains(&key));
    let mut shown = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        labels(&shape.shape, &mut shown);
    }
    assert!(shown.iter().any(|(s, _)| s == "Inspect model capabilities"));
    assert_eq!(app.agents.active, root);
}
#[test]
fn child_tooltips_only_reveal_elided_names_and_keep_status_on_icon() {
    for mode in [theme::Theme::Light, theme::Theme::Dark] {
        for projects in [false, true] {
            let mut app = fixture();
            app.projects = projects;
            mode.apply(&app.ctx);
            let child = app.agents.nodes[&app.agents.active].children[0].clone();
            let mut time = 0.0;
            for title in [
                "Short name".to_owned(),
                "Long subagent objective ".repeat(12),
            ] {
                app.agents.nodes.get_mut(&child).unwrap().name = title.clone();
                let mut frame = |pointer: Option<egui::Pos2>| {
                    time += 1.0;
                    let output = app.ctx.clone().run(
                        egui::RawInput {
                            time: Some(time),
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1000.0, 850.0),
                            )),
                            events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                            ..Default::default()
                        },
                        |ctx| app.sidebar(ctx),
                    );
                    let mut text = vec![];
                    for shape in output.shapes {
                        labels(&shape.shape, &mut text);
                    }
                    text
                };
                for _ in 0..3 {
                    frame(None);
                }
                let text = frame(None);
                let rect = text.iter().find(|(s, _)| s == &title).unwrap().1;
                frame(Some(rect.left_center() + egui::vec2(20.0, 0.0)));
                frame(None);
                let text = frame(None);
                let copies = text.iter().filter(|(s, _)| s == &title).count();
                assert_eq!(
                    copies,
                    if title == "Short name" { 1 } else { 2 },
                    "{mode:?}, projects={projects}"
                );
                assert!(!text.iter().any(|(s, _)| s == &format!("{title}\nWorking…")));
                frame(Some(rect.left_center() - egui::vec2(16.0, 0.0)));
                frame(None);
                frame(None);
                let text = frame(None);
                assert!(
                    text.iter().any(|(s, _)| s == "Working…"),
                    "Status icon retains hidden status"
                );
            }
        }
    }
}

#[test]
fn children_are_single_line_compact_rows_in_both_views_and_themes() {
    for projects in [false, true] {
        for mode in [theme::Theme::Dark, theme::Theme::Light] {
            for zoom in [0.8, 1.0, 1.4] {
                let mut app = fixture();
                app.projects = projects;
                mode.apply(&app.ctx);
                app.ctx.set_zoom_factor(zoom);
                for _ in 0..3 {
                    render(&mut app, vec![]);
                }
                let mut text = Vec::new();
                for shape in render(&mut app, vec![]).shapes {
                    labels(&shape.shape, &mut text);
                }
                let first = text
                    .iter()
                    .find(|(s, _)| s == "Inspect model capabilities")
                    .unwrap()
                    .1;
                let second = text
                    .iter()
                    .find(|(s, _)| s == "Review UI interactions")
                    .unwrap()
                    .1;
                let gap = second.center().y - first.center().y;
                assert!(
                    (33.0..=35.0).contains(&gap),
                    "Compact child pitch must not retain a second status line: {gap}"
                );
                assert!(
                    !text.iter().any(|(s, _)| s == "Working…"),
                    "Child status stays in its dot and tooltip, not another line"
                );
                let child = app.agents.nodes[&app.agents.active].children[0].clone();
                click(&mut app, first.center());
                assert_eq!(app.agents.active, child);
            }
        }
    }
}
#[test]
fn project_rows_are_single_line_with_dot_status_across_themes_and_zoom() {
    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        for zoom in [0.8, 1.0, 1.4] {
            let mut app = fixture();
            app.projects = true;
            app.sessions
                .push(session("/fixture/saved.jsonl", "Saved chat"));
            let mut extra = fixture();
            let mut standalone = extra.agents.nodes.remove(&extra.agents.active).unwrap();
            standalone.id = "standalone".into();
            standalone.name = "Standalone agent".into();
            standalone.parent = None;
            standalone.children.clear();
            standalone.path = None;
            standalone.status = "Stopped".into();
            app.agents.nodes.insert(standalone.id.clone(), standalone);
            for node in app.agents.nodes.values_mut() {
                node.cwd = "/fixture/project".into();
            }
            mode.apply(&app.ctx);
            app.ctx.set_zoom_factor(zoom);
            for _ in 0..3 {
                render(&mut app, vec![]);
            }
            let mut text = Vec::new();
            for shape in render(&mut app, vec![]).shapes {
                labels(&shape.shape, &mut text);
            }
            assert_eq!(text.iter().filter(|(s, _)| s == "project").count(), 1);
            assert!(
                !text.iter().any(|(s, _)| {
                    s.starts_with("project ·")
                        || ["Working…", "Idle", "Stopped", "Saved · status unknown"]
                            .contains(&s.as_str())
                }),
                "Project rows must not paint project/status subtitles"
            );
            let mut rows: Vec<_> = [
                "Parent agent",
                "Inspect model capabilities",
                "Review UI interactions",
                "Saved chat",
                "Standalone agent",
            ]
            .into_iter()
            .map(|title| {
                assert_eq!(text.iter().filter(|(s, _)| s == title).count(), 1);
                text.iter().find(|(s, _)| s == title).unwrap().1
            })
            .collect();
            rows.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
            for pair in rows.windows(2) {
                let pitch = pair[1].center().y - pair[0].center().y;
                assert!(
                    (33.0..=35.0).contains(&pitch),
                    "All project rows must use the compact pitch: {pitch}"
                );
            }
        }
    }
}

#[test]
fn metadata_opt_in_keeps_project_and_status_subtitles() {
    let mut app = fixture();
    app.projects = false;
    app.prefs.sidebar_view.metadata = true;
    for _ in 0..3 {
        render(&mut app, vec![]);
    }
    let mut text = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        labels(&shape.shape, &mut text);
    }
    assert!(text.iter().any(|(s, _)| s.starts_with("project ·")));
    let parent = text.iter().find(|(s, _)| s == "Parent agent").unwrap().1;
    let child = text
        .iter()
        .find(|(s, _)| s == "Inspect model capabilities")
        .unwrap()
        .1;
    assert!((44.0..=46.0).contains(&(child.center().y - parent.center().y)));
}

#[test]
fn disclosure_keyboard_toggles_without_switching_chat() {
    let mut app = fixture();
    for _ in 0..3 {
        render(&mut app, vec![]);
    }
    let root = app.agents.active.clone();
    let mut text = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        labels(&shape.shape, &mut text);
    }
    let key = forest(&app)[0].key.clone();
    let toggle = app
        .ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::new(("sidebar-disclosure-rect", &key))))
        .unwrap();
    click(&mut app, toggle.center());
    assert!(app.prefs.closed_threads.contains(&key));
    render(
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!app.prefs.closed_threads.contains(&key));
    assert_eq!(app.agents.active, root);
}
#[test]
fn collapse_hides_the_whole_subtree_but_spotlight_finds_child_names() {
    let mut app = fixture();
    let tree = forest(&app);
    app.prefs.closed_threads.insert(tree[0].key.clone());
    for _ in 0..3 {
        render(&mut app, vec![]);
    }
    let mut text = Vec::new();
    for s in render(&mut app, vec![]).shapes {
        labels(&s.shape, &mut text);
    }
    assert!(!text.iter().any(|(s, _)| s == "Inspect model capabilities"));
    app.search = "model capabilities".into();
    text.clear();
    for s in render(&mut app, vec![]).shapes {
        labels(&s.shape, &mut text);
    }
    assert!(text.iter().any(|(s, _)| s == "Parent agent"));
    assert!(!text.iter().any(|(s, _)| s == "Inspect model capabilities"));
    assert!(!text.iter().any(|(s, _)| s == "Review UI interactions"));
    let children: Vec<_> = forest(&app).into_iter().flat_map(|b| b.children).collect();
    assert!(
        children
            .iter()
            .any(|child| child.title == "Inspect model capabilities" && child.matches(&app.search))
    );
}
#[test]
fn task_runs_open_under_their_creator_and_old_unlinked_runs_get_a_task_group() {
    let mut app = app();
    app.sessions = vec![session("/fixture/parent.jsonl", "Parent agent")];
    app.state.session_file = Some("/fixture/parent.jsonl".into());
    app.new_task();
    let task_id = app.tasks.selected.clone().unwrap();
    app.tasks.records[0].objective = "Fix navigation".into();
    app.tasks.records[0].runs.push(crate::tasks::Run {
        id: "run1".into(),
        role: crate::tasks::Role::Proposal,
        attempt: 0,
        status: "Working".into(),
        session: Some("/fixture/task-worker.jsonl".into()),
        summary: String::new(),
        cost: 0.0,
        permission_cost: 0.0,
        selection: None,
        routing_for: None,
    });
    app.sessions.insert(
        0,
        session("/fixture/task-worker.jsonl", "Task abc · Acceptance checks"),
    );
    let roots = forest(&app);
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].children.len(), 1);
    let task = &roots[0].children[0];
    assert_eq!(task.title, "Workflow · Fix navigation");
    assert_eq!(task.children.len(), 1);
    assert_eq!(
        task.children[0].target,
        Target::Task(task_id.clone(), Some("run1".into()))
    );
    app.tasks.parents.clear();
    app.tasks.records[0].parent_session = None;
    let roots = forest(&app);
    assert_eq!(roots.len(), 2);
    assert!(
        roots
            .iter()
            .any(|b| matches!(b.target, Target::Task(_, None)) && b.children.len() == 1)
    );
    assert!(
        !roots
            .iter()
            .any(|b| b.path.as_deref() == Some(std::path::Path::new("/fixture/task-worker.jsonl")))
    );
}
#[test]
fn clicking_task_worker_opens_existing_supervisor_without_starting_a_chat() {
    let mut app = app();
    app.sessions = vec![session("/fixture/parent.jsonl", "Parent agent")];
    app.state.session_file = Some("/fixture/parent.jsonl".into());
    app.state.session_name = "Parent agent".into();
    app.new_task();
    let task_id = app.tasks.selected.clone().unwrap();
    app.tasks.records[0].objective = "Inspect navigation".into();
    app.tasks.records[0].runs.push(crate::tasks::Run {
        id: "proposal-run".into(),
        role: crate::tasks::Role::Proposal,
        attempt: 0,
        status: "Finished".into(),
        session: Some("/fixture/task-worker.jsonl".into()),
        summary: String::new(),
        cost: 0.0,
        permission_cost: 0.0,
        selection: None,
        routing_for: None,
    });
    app.sessions.insert(
        0,
        session("/fixture/task-worker.jsonl", "Duplicate task worker"),
    );
    app.tasks.open = false;
    app.draft = "parent draft".into();
    let (client, _, requests) = rpc::Client::stub_with_records();
    app.client = Some(client);
    for _ in 0..3 {
        render(&mut app, vec![]);
    }
    let mut text = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        labels(&shape.shape, &mut text);
    }
    let worker = text
        .iter()
        .find(|(s, _)| s.starts_with("Acceptance proposal"))
        .unwrap()
        .1;
    click(&mut app, worker.center());
    assert!(app.tasks.open);
    assert_eq!(app.tasks.selected.as_deref(), Some(task_id.as_str()));
    assert_eq!(app.tasks.selected_run.as_deref(), Some("proposal-run"));
    assert_eq!(
        app.state.session_file.as_deref(),
        Some("/fixture/parent.jsonl")
    );
    assert_eq!(app.draft, "parent draft");
    assert!(
        requests.try_recv().is_err(),
        "Viewing task evidence must not send new/switch-session or a prompt"
    );
}
#[test]
fn queued_workers_and_multiple_generations_keep_their_exact_parent() {
    let mut app = fixture();
    let root = app.agents.active.clone();
    let child = app.agents.nodes[&root].children[0].clone();
    app.agents.nodes.get_mut(&child).unwrap().path = None;
    app.sessions
        .retain(|s| s.path != PathBuf::from("/fixture/child-0.jsonl"));
    app.agents.active = child.clone();
    app.state.session_file = None;
    app.demo_agent_tree();
    let roots = forest(&app);
    assert_eq!(roots.len(), 1);
    let worker = roots[0]
        .children
        .iter()
        .find(|b| b.target == Target::Agent(child.clone()))
        .unwrap();
    assert_eq!(worker.children.len(), 2);
    assert!(
        worker
            .children
            .iter()
            .all(|c| matches!(c.target, Target::Agent(_)))
    );
}
#[test]
fn macos_private_var_aliases_do_not_duplicate_task_runs() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let mut app = app();
    app.sessions = vec![session("/var/fixture/run.jsonl", "Recorded worker")];
    app.new_task();
    app.tasks.records[0].runs.push(crate::tasks::Run {
        id: "r".into(),
        role: crate::tasks::Role::Proposal,
        attempt: 0,
        status: "Finished".into(),
        session: Some("/private/var/fixture/run.jsonl".into()),
        summary: String::new(),
        cost: 0.0,
        permission_cost: 0.0,
        selection: None,
        routing_for: None,
    });
    let roots = forest(&app);
    assert!(!roots.iter().any(|b| matches!(b.target, Target::Session(_))));
    fn count(rows: &[Branch]) -> usize {
        rows.iter()
            .map(|row| {
                usize::from(
                    row.path
                        .as_ref()
                        .is_some_and(|p| path_key(p) == PathBuf::from("/var/fixture/run.jsonl")),
                ) + count(&row.children)
            })
            .sum()
    }
    assert_eq!(count(&roots), 1);
}
#[test]
fn parent_outside_recent_scan_remains_reachable_above_its_task() {
    let mut app = app();
    app.sessions.clear();
    app.state.session_file = Some("/fixture/older-parent.jsonl".into());
    app.new_task();
    app.agents = Default::default();
    app.tasks.parents.clear();
    let roots = forest(&app);
    assert_eq!(roots.len(), 1);
    assert_eq!(
        roots[0].target,
        Target::Saved("/fixture/older-parent.jsonl".into())
    );
    assert_eq!(roots[0].children.len(), 1);
}
#[test]
fn saved_task_parent_survives_restart_without_reparenting_by_name() {
    let mut app = app();
    app.sessions = vec![
        session("/fixture/parent.jsonl", "Parent agent"),
        session("/fixture/not-a-child.jsonl", "Task abc · Acceptance checks"),
    ];
    app.state.session_file = Some("/fixture/parent.jsonl".into());
    app.new_task();
    let task: crate::tasks::Task =
        serde_json::from_value(serde_json::to_value(&app.tasks.records[0]).unwrap()).unwrap();
    assert_eq!(
        task.parent_session.as_deref(),
        Some(std::path::Path::new("/fixture/parent.jsonl"))
    );
    app.agents = Default::default();
    app.tasks.parents.clear();
    app.tasks.records = vec![task];
    let roots = forest(&app);
    assert_eq!(roots.len(), 2);
    assert_eq!(
        roots
            .iter()
            .find(|r| r.path.as_deref() == Some(std::path::Path::new("/fixture/parent.jsonl")))
            .unwrap()
            .children
            .len(),
        1
    );
    assert!(
        roots
            .iter()
            .any(|r| r.title == "Task abc · Acceptance checks")
    );
}

#[test]
fn mirror_agent_without_node_path_merges_into_session_row_without_duplicating() {
    let mut app = app();
    let path = PathBuf::from("/fixture/shared-chat.jsonl");
    app.sessions = vec![session(path.to_str().unwrap(), "Shared chat")];
    app.state.session_file = Some(path.display().to_string());
    let id = app.ensure_agent();
    // Simulate a mirror node whose `node.path` hasn't been synced yet.
    app.agents.nodes.get_mut(&id).unwrap().path = None;
    let roots = forest(&app);
    assert_eq!(
        roots.len(),
        1,
        "mirror node with live state.session_file must reuse the discovered session row"
    );
    assert_eq!(roots[0].path.as_deref(), Some(path.as_path()));

    // Reopening the active disconnected mirror while holding a draft must reconnect
    // in place without parking a duplicate agent for the same session.
    app.agents.nodes.get_mut(&id).unwrap().path = Some(path.clone());
    app.client = None;
    app.connected = false;
    app.draft = "keep unsent draft".into();
    app.open_chat(session(path.to_str().unwrap(), "Shared chat"));
    assert_eq!(
        app.agents.nodes.len(),
        1,
        "reconnecting active disconnected chat must not park a duplicate agent"
    );
    assert!(app.agents.parked.is_empty());
    assert_eq!(app.draft, "keep unsent draft");
}
