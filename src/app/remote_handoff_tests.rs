use super::composer_text::tests::app;
use super::*;

fn host() -> CloudHostConfig {
    CloudHostConfig {
        name: "Test cloud".into(),
        ..Default::default()
    }
}

fn handoff() -> teleport::Handoff {
    teleport::Handoff {
        title: "Move me".into(),
        repo_name: "app".into(),
        remote_url: "git@github.com:me/app.git".into(),
        branch: "main".into(),
        base_commit: "abcdef0123".into(),
        files: (0..10).map(|n| format!("file-{n}")).collect(),
        untracked: 2,
        patch: String::new(),
        transcript: String::new(),
        source_cwd: "/tmp/app".into(),
    }
}

#[test]
fn a_chat_is_only_offered_when_it_can_be_sent_whole() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.open_handoff();
    assert!(!app.handoff.dialog_open(), "no host is connected");
    app.prefs.remote.cloud_host = Some(host());
    app.open_handoff();
    assert!(
        !app.handoff.dialog_open(),
        "an empty chat has nothing to send"
    );
    app.state.messages.push(Message::default());
    app.state.busy = true;
    app.open_handoff();
    assert!(!app.handoff.dialog_open(), "a response is still running");
    app.state.busy = false;
    app.open_handoff();
    assert!(app.handoff.dialog_open());
    assert!(
        !app.handoff.sending(),
        "nothing is sent before confirmation"
    );
}

#[test]
fn review_lists_what_leaves_the_computer_and_escape_cancels() {
    let summary = handoff_summary(&handoff());
    assert!(summary.contains("app · main at abcdef01"));
    assert!(summary.contains("10 uncommitted files, 2 not tracked by Git"));
    assert!(summary.contains("file-7") && !summary.contains("file-8"));
    assert!(summary.contains("and 2 more"));

    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        for width in [320.0, 900.0] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            mode.apply(&ctx);
            app.handoff.review = Some(Review {
                host: host(),
                agent: "agent-1".into(),
                rx: None,
                prepared: Some(Ok(handoff())),
            });
            let mut frame = |events| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 600.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.handoff_dialog(ctx),
                );
            };
            frame(vec![]);
            frame(vec![]);
            frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            assert!(!app.handoff.dialog_open() && !app.handoff.sending());
        }
    }
}

#[test]
fn a_sent_chat_opens_remotely_with_the_draft_and_keeps_the_local_chat() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let local = app.ensure_agent();
    app.draft = "next step".into();
    let (tx, rx) = mpsc::channel();
    app.handoff.sending = Some(Sending {
        host: host(),
        agent: local.clone(),
        title: "Move me".into(),
        repo_name: "app".into(),
        rx,
    });
    tx.send(Ok(SentSession {
        path: "/home/pui/s.jsonl".into(),
        cwd: "/home/pui/workspaces/.worktrees/app/pui_agent/move-me-1".into(),
        branch: Some("pui_agent/move-me-1".into()),
    }))
    .unwrap();
    app.poll_handoff();
    assert_ne!(app.agents.active, local);
    assert_eq!(app.active_cloud_host(), Some(host()));
    assert_eq!(app.draft, "next step");
    let parked = &app.agents.parked[&local];
    assert_eq!(
        parked.state.session_file.as_deref(),
        Some("/fixture/rich-composer.jsonl")
    );
    assert!(app.agents.nodes[&local].cloud_host.is_none());
}

#[test]
fn a_failed_send_leaves_the_chat_alone() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let local = app.ensure_agent();
    app.draft = "keep".into();
    let (tx, rx) = mpsc::channel();
    app.handoff.sending = Some(Sending {
        host: host(),
        agent: local.clone(),
        title: "Move me".into(),
        repo_name: "app".into(),
        rx,
    });
    tx.send(Err("offline".into())).unwrap();
    app.poll_handoff();
    assert_eq!(app.agents.active, local);
    assert_eq!(app.draft, "keep");
    assert!(app.state.error.as_deref().unwrap().contains("offline"));
}
