use super::*;

fn app(ctx: &egui::Context) -> Pui {
    let mut app = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Options {
            demo: true,
            ..Default::default()
        },
    );
    app.demo = false;
    app.connected = true;
    app.ultracode_ready = true;
    app.client = Some(rpc::Client::stub());
    let image =
        crate::media::Attachment::from_bytes(include_bytes!("../../assets/icon.png")).unwrap();
    app.state = State {
        session_file: Some("/fixture/history.jsonl".into()),
        messages: vec![
            Message {
                role: "user".into(),
                text: "Original prompt".into(),
                timestamp: 100,
                images: vec![image],
                ..Default::default()
            },
            Message {
                role: "assistant".into(),
                text: "Completed response".into(),
                timestamp: 200,
                ..Default::default()
            },
        ],
        history_points: vec![
            protocol::HistoryPoint {
                entry_id: "user-entry".into(),
                role: "user".into(),
                text: "Original prompt".into(),
                timestamp: 100,
                code_reason: Some("No checkpoint for this old message.".into()),
                ..Default::default()
            },
            protocol::HistoryPoint {
                entry_id: "response-entry".into(),
                role: "assistant".into(),
                text: "Completed response".into(),
                timestamp: 200,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    app
}
fn result(id: &str, data: Value) -> Value {
    let mut data = data;
    data["id"] = id.into();
    json!({"type":"extension_ui_request","method":"setStatus","statusKey":"pui-history-result","statusText":data.to_string()})
}
fn text(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(t) => labels.push((
            t.galley.job.text.clone(),
            egui::Rect::from_min_size(t.pos, t.galley.size()),
        )),
        egui::Shape::Vec(v) => {
            for s in v {
                text(s, labels)
            }
        }
        _ => {}
    }
}
#[test]
fn rewind_waits_for_ack_restores_prompt_and_images_and_preserves_unsent_draft() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.draft = "Unsent draft".into();
    app.transcript.message_action = Some((0, MessageAction::Edit));
    app.history_action();
    assert!(!app.history_view.is_open());
    assert!(app.history_pending.as_ref().unwrap().request.mode == Mode::Messages);
    let id = app.history_pending.as_ref().unwrap().id.clone();
    app.submit(&ctx);
    assert_eq!(app.draft, "Unsent draft");
    assert!(app.deliveries.is_empty());
    assert!(app.history_event(&result("obsolete", json!({"success":true}))));
    assert!(app.history_pending.is_some());
    assert!(app.history_event(&result(&id, json!({"success":true,"files":0}))));
    assert_eq!(app.draft, "Original prompt");
    assert!(app.state.notice.is_none(), "the composer already shows it");
    assert_eq!(app.draft_images.images().len(), 1);
    assert_eq!(app.history_drafts[0].text, "Unsent draft");
    assert!(app.deliveries.is_empty());
    assert!(!app.state.pending);
    assert!(app.history_pending.is_none());
}
#[test]
fn edit_and_rewind_skip_confirmation_only_when_there_is_no_file_choice() {
    for operation in [MessageAction::Edit, MessageAction::Rewind] {
        for (changes, reason, immediate) in [
            (Some(0), None, true),
            (Some(2), None, false),
            (None, None, false),
            (
                None,
                Some("Untracked shell effects; cannot restore files"),
                true,
            ),
        ] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            app.state.history_points[0].file_changes = changes;
            app.state.history_points[0].code_reason = reason.map(str::to_owned);
            app.draft = "Unsent draft".into();
            app.transcript.message_action = Some((0, operation));
            app.history_action();
            assert_eq!(app.history_pending.is_some(), immediate);
            assert_eq!(app.history_view.is_open(), !immediate);
            assert_eq!(app.draft, "Unsent draft", "wait for Pi acknowledgment");
            assert!(app.deliveries.is_empty());
            if let Some(pending) = &app.history_pending {
                assert!(
                    pending.request.mode == Mode::Messages,
                    "never auto-restore files"
                );
            }
        }
    }
}

#[test]
fn busy_other_agent_does_not_require_a_useless_restore_confirmation() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.state.history_points[0].code_reason = None;
    app.state.history_points[0].file_changes = Some(1);
    app.ensure_agent();
    let mut other = app.agents.nodes.remove(&app.agents.active).unwrap();
    other.id = "other-agent".into();
    other.path = None;
    other.stopped = false;
    app.agents.nodes.insert(other.id.clone(), other);
    assert!(!app.workspace_restore_idle());
    app.transcript.message_action = Some((0, MessageAction::Edit));
    app.history_action();
    assert!(!app.history_view.is_open());
    assert!(app.history_pending.as_ref().unwrap().request.mode == Mode::Messages);
}

#[test]
fn fork_targets_assistant_and_new_chat_contains_no_replayed_response_draft() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let original = app.ensure_agent();
    app.draft = "Original chat draft".into();
    // User turns can also be forked directly.
    app.transcript.message_action = Some((0, MessageAction::Fork));
    app.history_action();
    let user_fork = app.history_view.request.clone().unwrap();
    assert_eq!(user_fork.operation, MessageAction::Fork);
    assert_eq!(user_fork.message.role, "user");
    app.history_view = Default::default();
    app.transcript.message_action = Some((1, MessageAction::Fork));
    app.history_action();
    let request = app.history_view.request.clone().unwrap();
    assert_eq!(request.point.entry_id, "response-entry");
    app.begin_history(request);
    let id = app.history_pending.as_ref().unwrap().id.clone();
    app.history_event(&result(
        &id,
        json!({"success":true,"path":"/fixture/fork.jsonl"}),
    ));
    assert!(app.draft.is_empty());
    assert!(app.draft_images.is_empty());
    assert!(app.deliveries.is_empty());
    assert!(app.loading_chat);
    assert_eq!(
        app.pending_session.as_deref(),
        Some(std::path::Path::new("/fixture/fork.jsonl"))
    );
    app.view_agent(&original);
    assert_eq!(app.draft, "Original chat draft");
    assert_eq!(app.state.messages[1].text, "Completed response");
}
#[test]
fn duplicate_prompts_code_unavailable_and_stale_navigation_are_rejected() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.state
        .history_points
        .push(app.state.history_points[0].clone());
    app.transcript.message_action = Some((0, MessageAction::Rewind));
    app.history_action();
    assert!(app.history_view.request.is_none());
    app.state.history_points.pop();
    app.state.history_points[0].code_reason = None;
    app.transcript.message_action = Some((0, MessageAction::Rewind));
    app.history_action();
    let mut request = app.history_view.request.clone().unwrap();
    request.mode = Mode::Both;
    app.state.history_points[0].code_reason = Some("Checkpoint is no longer available".into());
    app.begin_history(request.clone());
    assert!(app.history_pending.is_none());
    request.mode = Mode::Messages;
    app.state.session_file = Some("/other/chat".into());
    app.begin_history(request);
    assert!(app.history_pending.is_none());
    let _ = ctx.run(Default::default(), |ctx| app.history_confirmation(ctx));
    assert!(app.history_view.request.is_none());
}
#[test]
fn code_only_does_not_replace_draft_and_timeout_never_retries_or_sends() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.state.history_points[0].code_reason = None;
    app.draft = "keep draft".into();
    app.transcript.message_action = Some((0, MessageAction::Rewind));
    app.history_action();
    let mut request = app.history_view.request.clone().unwrap();
    request.mode = Mode::Code;
    app.begin_history(request);
    let pending = app.history_pending.as_mut().unwrap();
    pending.started -= Duration::from_secs(31);
    let id = pending.id.clone();
    app.poll_history();
    assert!(app.history_pending.as_ref().unwrap().timed_out);
    app.submit(&ctx);
    assert!(app.deliveries.is_empty());
    assert_eq!(app.draft, "keep draft");
    app.history_event(&result(&id, json!({"success":true,"files":1})));
    assert_eq!(app.draft, "keep draft");
    assert!(app.history_drafts.is_empty());
    assert!(app.state.error.is_none());
}
#[test]
fn fork_during_poll_cannot_apply_old_source_records_to_the_new_chat() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let (client, inject) = rpc::Client::stub_with_events();
    app.client = Some(client);
    let original = app.ensure_agent();
    app.transcript.message_action = Some((1, MessageAction::Fork));
    app.history_action();
    app.begin_history(app.history_view.request.clone().unwrap());
    let id = app.history_pending.as_ref().unwrap().id.clone();
    app.sessions = vec![Session {
        path: "/fixture/history.jsonl".into(),
        cwd: "/fixture".into(),
        project: "/fixture".into(),
        title: "Old source title".into(),
        created: None,
        modified: std::time::SystemTime::UNIX_EPOCH,
    }];
    inject
        .send(rpc::Event::Record(
            json!({"type":"session_info_changed","name":"Renamed before fork"}),
        ))
        .unwrap();
    inject
        .send(rpc::Event::Record(result(
            &id,
            json!({"success":true,"path":"/fixture/new-fork.jsonl"}),
        )))
        .unwrap();
    inject.send(rpc::Event::Record(json!({"type":"extension_ui_request","method":"set_editor_text","text":"stale source draft"}))).unwrap();
    app.poll_rpc();
    assert_ne!(app.agents.active, original);
    assert_eq!(app.sessions[0].title, "Renamed before fork");
    assert_eq!(
        app.agents.parked[&original].state.session_name,
        "Renamed before fork"
    );
    assert!(app.draft.is_empty());
    assert_eq!(
        app.state.session_file.as_deref(),
        Some("/fixture/new-fork.jsonl")
    );
    assert!(app.loading_chat);
}
#[test]
fn restore_confirmation_has_three_choices_and_cancel_is_non_mutating() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.draft = "keep me".into();
    app.state.history_points[0].code_reason = None;
    app.state.history_points[0].file_changes = Some(2);
    app.transcript.message_action = Some((0, MessageAction::Edit));
    app.history_action();
    let render = |app: &mut Pui, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(860.0, 620.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.history_confirmation(ctx),
        )
    };
    for _ in 0..4 {
        render(&mut app, vec![]);
    }
    let mut labels = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        let mut rendered = vec![];
        text(&shape.shape, &mut rendered);
        for (label, rect) in &rendered {
            if [
                "Keep current files",
                "Restore files and conversation",
                "Restore files only",
                "Cancel",
                "Edit message",
            ]
            .contains(&label.as_str())
            {
                assert!(
                    shape.clip_rect.contains_rect(*rect),
                    "Clipped {label}: {rect:?} in {:?}",
                    shape.clip_rect
                );
            }
        }
        labels.extend(rendered);
    }
    for title in [
        "Keep current files",
        "Restore files and conversation",
        "Restore files only",
        "Edit message",
    ] {
        assert!(labels.iter().any(|(s, _)| s == title));
    }
    assert!(
        labels
            .iter()
            .any(|(s, _)| s.contains("2 captured file change"))
    );
    let pos = labels
        .iter()
        .find(|(s, _)| s == "Cancel")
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
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(app.history_view.request.is_none());
    assert!(app.history_pending.is_none());
    assert_eq!(app.draft, "keep me");
}
#[test]
fn footer_actions_match_metadata_size_color_and_alignment_in_both_themes() {
    fn collect(
        shape: &egui::Shape,
        labels: &mut Vec<(String, egui::Rect, Color32)>,
        icons: &mut Vec<egui::Rect>,
    ) {
        match shape {
            egui::Shape::Text(t) => labels.push((
                t.galley.job.text.clone(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
                t.override_text_color
                    .unwrap_or(t.galley.job.sections[0].format.color),
            )),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, labels, icons);
                }
            }
            egui::Shape::LineSegment { .. }
            | egui::Shape::Path(_)
            | egui::Shape::Rect(_)
            | egui::Shape::Circle(_) => icons.push(shape.visual_bounding_rect()),
            _ => {}
        }
    }
    for theme in [theme::Theme::Dark, theme::Theme::Light] {
        for zoom in [1.0, 1.25] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            theme.apply(&ctx);
            ctx.set_zoom_factor(zoom);
            app.state.messages[1].cost = 1.15;
            app.state.messages[1].prompt_usage = crate::protocol::PromptUsage {
                input: 1.0,
                cache_read: 99.0,
                ..Default::default()
            };
            let render = |app: &mut Pui| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1100.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| app.conversation(ctx),
                )
            };
            for _ in 0..5 {
                render(&mut app);
            }
            let mut labels = vec![];
            let mut shapes = vec![];
            for shape in render(&mut app).shapes {
                collect(&shape.shape, &mut labels, &mut shapes);
            }
            let metadata = labels
                .iter()
                .find(|(t, _, _)| t.contains("99% cached"))
                .unwrap();
            for label in ["Copy", "Quote reply", "Fork from here"] {
                assert!(
                    !labels
                        .iter()
                        .any(|(t, r, _)| t == label.split(' ').next().unwrap()
                            && (r.center().y - metadata.1.center().y).abs() < 1.0),
                    "{label} footer action is icon-only"
                );
                let action = crate::icons::action_rects(&ctx, label)
                    .into_iter()
                    .find(|r| (r.center().y - metadata.1.center().y).abs() < 2.0)
                    .unwrap_or_else(|| panic!("{label} icon in metadata row"));
                assert!(
                    (action.center().y - metadata.1.center().y).abs() <= 1.0,
                    "{label} is not centered with metadata: {action:?} / {metadata:?}"
                );
                let geometry: Vec<_> = shapes
                    .iter()
                    .filter(|r| action.contains(r.center()))
                    .collect();
                assert!(!geometry.is_empty(), "{label} needs a vector icon");
                for bounds in geometry {
                    assert!(
                        action.expand(0.5).contains_rect(*bounds),
                        "{label} icon is oversized: {bounds:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn response_footer_copy_and_fork_remain_distinct_from_user_inline_actions() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let render = |app: &mut Pui, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.conversation(ctx),
        )
    };
    for _ in 0..5 {
        render(&mut app, vec![]);
    }
    let mut labels = Vec::new();
    for shape in render(&mut app, vec![]).shapes {
        text(&shape.shape, &mut labels);
    }
    let response = labels
        .iter()
        .find(|(t, _)| t == "Completed response")
        .unwrap()
        .1;
    let fork = crate::icons::action_rects(&ctx, "Fork from here")
        .into_iter()
        .find(|r| r.top() > response.bottom())
        .expect("Fork after assistant response");
    assert!(fork.top() > response.bottom());
    let copy = crate::icons::action_rects(&ctx, "Copy")
        .into_iter()
        .find(|r| r.top() > response.bottom())
        .expect("assistant Copy icon");
    assert!(!labels.iter().any(|(t, _)| t.contains('⧉')));
    let mut copied = false;
    for pressed in [true, false] {
        let output = render(
            &mut app,
            vec![
                egui::Event::PointerMoved(copy.center()),
                egui::Event::PointerButton {
                    pos: copy.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        copied |=
            output.platform_output.commands.iter().any(
                |c| matches!(c, egui::OutputCommand::CopyText(t) if t == "Completed response"),
            );
    }
    assert!(
        copied,
        "icon + label hit target must still copy the response"
    );
    for pressed in [true, false] {
        render(
            &mut app,
            vec![
                egui::Event::PointerMoved(fork.center()),
                egui::Event::PointerButton {
                    pos: fork.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(app.history_view.request.as_ref().unwrap().operation == MessageAction::Fork);
    assert_eq!(
        app.history_view.request.as_ref().unwrap().message.role,
        "assistant"
    );
}

#[test]
fn undo_rewind_restores_session_jsonl_files_and_draft_via_inline_banner() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let root = std::env::temp_dir().join(format!("pui-undo-rewind-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("src")).unwrap();
    let canonical_root = std::fs::canonicalize(&root).unwrap();
    let session_path = canonical_root.join("session.jsonl");
    let pre_jsonl = b"{\"id\":\"user-entry\",\"type\":\"message\",\"role\":\"user\"}\n{\"id\":\"response-entry\",\"type\":\"message\",\"role\":\"assistant\"}\n";
    std::fs::write(&session_path, pre_jsonl).unwrap();

    let lib_rs = canonical_root.join("src/lib.rs");
    let gen_rs = canonical_root.join("src/generated.rs");
    std::fs::write(&lib_rs, b"pub fn version() -> u32 { 2 }\n").unwrap();
    std::fs::write(&gen_rs, b"// created before rewind\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&lib_rs, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    app.prefs.cwd = canonical_root.clone();
    app.state.session_file = Some(session_path.display().to_string());
    app.state.history_points[0].code_reason = None;
    app.state.history_points[0].file_changes = Some(2);
    app.workspace = Workspace {
        root: canonical_root.clone(),
        branch: "main".into(),
        is_git: true,
        files: vec![
            workspace::FileChange {
                path: "src/lib.rs".into(),
                status: " M".into(),
                added: "1".into(),
                removed: "1".into(),
            },
            workspace::FileChange {
                path: "src/generated.rs".into(),
                status: "??".into(),
                added: "1".into(),
                removed: "0".into(),
            },
        ],
        error: None,
    };
    app.draft = "Unsent follow-up before rewind".into();

    app.transcript.message_action = Some((0, MessageAction::Rewind));
    app.history_action();
    let mut req = app.history_view.request.clone().unwrap();
    req.mode = Mode::Both;
    app.begin_history(req);
    let pending_id = app.history_pending.as_ref().unwrap().id.clone();

    // Simulate Pi rewinding both the session JSONL and workspace files.
    let rewound_jsonl =
        b"{\"id\":\"rewind-leaf\",\"type\":\"custom\",\"customType\":\"pui-rewind\"}\n";
    std::fs::write(&session_path, rewound_jsonl).unwrap();
    std::fs::write(&lib_rs, b"pub fn version() -> u32 { 1 }\n").unwrap();
    std::fs::remove_file(&gen_rs).unwrap();
    app.state.messages.truncate(0);

    assert!(app.history_event(&result(&pending_id, json!({"success": true, "files": 2}))));
    // Simulate Pi delivering the post-rewind History reload so the chat is idle.
    app.loading_chat = false;
    assert!(app.undo_rewind.is_some());
    assert_eq!(app.draft, "Original prompt");
    let notice = app.state.notice.as_deref().unwrap();
    assert!(notice.starts_with("Captured files restored"), "{notice}");
    assert_eq!(app.history_drafts.len(), 1);

    // Render composer and click "Undo rewind" in the inline banner.
    let render = |app: &mut Pui, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx));
            },
        )
    };
    let output = render(&mut app, vec![]);
    let mut labels = Vec::new();
    for s in &output.shapes {
        text(&s.shape, &mut labels);
    }
    assert!(
        labels
            .iter()
            .any(|(t, _)| t == "Rewound conversation/files")
    );
    assert!(
        ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("rewind-undo-dismiss-rect")))
            .is_some(),
        "dismiss icon button must render on undo rewind banner"
    );
    let undo_btn = labels
        .iter()
        .find(|(t, _)| t == "Undo rewind")
        .expect("Undo rewind button")
        .1
        .center();

    for pressed in [true, false] {
        render(
            &mut app,
            vec![
                egui::Event::PointerMoved(undo_btn),
                egui::Event::PointerButton {
                    pos: undo_btn,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }

    assert!(app.undo_rewind.is_none());
    assert!(app.state.error.is_none());
    assert_eq!(std::fs::read(&session_path).unwrap(), pre_jsonl);
    assert_eq!(
        std::fs::read_to_string(&lib_rs).unwrap(),
        "pub fn version() -> u32 { 2 }\n"
    );
    assert_eq!(
        std::fs::read_to_string(&gen_rs).unwrap(),
        "// created before rewind\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let restored_mode = std::fs::metadata(&lib_rs).unwrap().permissions().mode() & 0o777;
        assert_eq!(restored_mode, 0o755);
    }
    assert_eq!(app.draft, "Unsent follow-up before rewind");
    assert!(app.history_drafts.is_empty());
    assert_eq!(app.state.messages.len(), 2);

    let _ = std::fs::remove_dir_all(&canonical_root);
}

#[test]
fn undo_rewind_refuses_if_files_modified_externally_and_clears_on_next_message() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let root =
        std::env::temp_dir().join(format!("pui-undo-rewind-conflict-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let canonical_root = std::fs::canonicalize(&root).unwrap();
    let tracked = canonical_root.join("tracked.txt");
    std::fs::write(&tracked, b"before rewind\n").unwrap();

    app.prefs.cwd = canonical_root.clone();
    app.state.history_points[0].code_reason = None;
    app.state.history_points[0].file_changes = Some(1);
    app.workspace = Workspace {
        root: canonical_root.clone(),
        branch: "main".into(),
        is_git: true,
        files: vec![workspace::FileChange {
            path: "tracked.txt".into(),
            status: " M".into(),
            added: "1".into(),
            removed: "0".into(),
        }],
        error: None,
    };

    app.transcript.message_action = Some((0, MessageAction::Rewind));
    app.history_action();
    let mut req = app.history_view.request.clone().unwrap();
    req.mode = Mode::Code;
    app.begin_history(req);
    let pending_id = app.history_pending.as_ref().unwrap().id.clone();

    // Simulate Pi restoring the file to its checkpointed content.
    std::fs::write(&tracked, b"restored checkpoint\n").unwrap();
    assert!(app.history_event(&result(&pending_id, json!({"success": true, "files": 1}))));
    assert!(app.undo_rewind.is_some());

    // External writer modifies the file after rewind: undo must refuse!
    std::fs::write(&tracked, b"external user edit\n").unwrap();
    assert!(!app.apply_undo_rewind());
    assert!(
        app.state
            .error
            .as_deref()
            .is_some_and(|e| e.contains("modified externally"))
    );
    assert_eq!(
        std::fs::read_to_string(&tracked).unwrap(),
        "external user edit\n"
    );

    // Sending a new message automatically clears `undo_rewind`.
    app.state.error = None;
    app.draft = "Next prompt after rewind".into();
    app.submit(&ctx);
    assert!(app.undo_rewind.is_none());
    assert_eq!(app.deliveries.len(), 1);

    let _ = std::fs::remove_dir_all(&canonical_root);
}

#[test]
fn undo_rewind_respects_session_and_file_size_bounds() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let root = std::env::temp_dir().join(format!("pui-undo-bounds-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let canonical_root = std::fs::canonicalize(&root).unwrap();

    // > 8 MiB session JSONL skips undo capture safely.
    let huge_session = canonical_root.join("huge.jsonl");
    std::fs::write(&huge_session, vec![b'a'; 8 * 1024 * 1024 + 1]).unwrap();
    app.prefs.cwd = canonical_root.clone();
    app.state.session_file = Some(huge_session.display().to_string());
    app.transcript.message_action = Some((0, MessageAction::Rewind));
    app.history_action();
    let pending_id = app.history_pending.as_ref().unwrap().id.clone();
    assert!(app.history_event(&result(&pending_id, json!({"success": true, "files": 0}))));
    assert!(app.undo_rewind.is_none());

    // > 4 MiB workspace file skips file undo capture safely.
    let small_session = canonical_root.join("small.jsonl");
    std::fs::write(&small_session, b"{\"id\":\"user-entry\"}\n").unwrap();
    let huge_file = canonical_root.join("big.bin");
    std::fs::write(&huge_file, vec![0_u8; 4 * 1024 * 1024 + 1]).unwrap();
    app.loading_chat = false;
    app.state.session_file = Some(small_session.display().to_string());
    app.state.history_points[0].code_reason = None;
    app.state.history_points[0].file_changes = Some(1);
    app.workspace = Workspace {
        root: canonical_root.clone(),
        branch: "main".into(),
        is_git: true,
        files: vec![workspace::FileChange {
            path: "big.bin".into(),
            status: " M".into(),
            added: "0".into(),
            removed: "0".into(),
        }],
        error: None,
    };
    app.transcript.message_action = Some((0, MessageAction::Rewind));
    app.history_action();
    let mut req = app.history_view.request.clone().unwrap();
    req.mode = Mode::Code;
    app.begin_history(req);
    let pending_id = app.history_pending.as_ref().unwrap().id.clone();
    assert!(app.history_event(&result(&pending_id, json!({"success": true, "files": 1}))));
    assert!(app.undo_rewind.is_none());

    let _ = std::fs::remove_dir_all(&canonical_root);
}
