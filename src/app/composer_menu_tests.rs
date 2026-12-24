use super::composer_text::tests::app;
use super::*;

fn frame(
    ctx: &egui::Context,
    app: &mut Pui,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.job.text.clone(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add_space(size.y - 130.0);
                app.composer(ui, ctx);
            });
        },
    );
    let mut out = Vec::new();
    for s in &output.shapes {
        collect(&s.shape, &mut out);
    }
    out
}

fn click(ctx: &egui::Context, app: &mut Pui, size: egui::Vec2, pos: egui::Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            size,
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

fn rect(ctx: &egui::Context, id: &str) -> Option<egui::Rect> {
    ctx.read_response(egui::Id::new(id)).map(|r| r.rect)
}

fn choose(ctx: &egui::Context, app: &mut Pui, size: egui::Vec2, control: &str, label: &str) {
    click(ctx, app, size, rect(ctx, control).unwrap().center());
    frame(ctx, app, size, vec![]);
    let texts = frame(ctx, app, size, vec![]);
    let target = texts
        .iter()
        .find(|(text, _)| text == label)
        .unwrap_or_else(|| panic!("{label} in {texts:?}"))
        .1;
    click(ctx, app, size, target.center());
    for _ in 0..3 {
        frame(ctx, app, size, vec![]);
    }
}

#[test]
fn add_menu_starts_commands_and_mentions_without_losing_the_draft() {
    let size = egui::vec2(900.0, 700.0);
    for (label, draft, expected) in [
        ("Slash commands", "", "/"),
        ("Slash commands", "fix this", "/ fix this"),
        ("Mentions", "", "@"),
        ("Mentions", "look at", "look at @"),
    ] {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.draft = draft.into();
        frame(&ctx, &mut app, size, vec![]);
        choose(&ctx, &mut app, size, "composer-add", label);
        assert_eq!(app.draft, expected, "{label}");
        assert!(app.completion_active(&ctx), "{label}: suggestions open");
    }
}

#[test]
fn a_chosen_folder_is_inserted_as_a_plain_path() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.draft = "Compare".into();
    let folder = std::env::temp_dir().join(format!("pui add {}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let (tx, rx) = mpsc::channel();
    app.image_picker_rx = Some(rx);
    tx.send(vec![folder.clone()]).unwrap();
    app.poll_image_inputs(&ctx);
    assert_eq!(app.draft, format!("Compare \"{}\" ", folder.display()));
    assert!(app.draft_images.is_empty());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn settings_stay_on_one_row_and_location_needs_a_connected_host() {
    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        for width in [260.0, 310.0, 420.0, 900.0] {
            for connected in [false, true] {
                let ctx = egui::Context::default();
                let mut app = app(&ctx);
                mode.apply(&ctx);
                app.state.model = "claude-opus-5-6".into();
                app.state.provider = "litellm".into();
                app.state.thinking = "high".into();
                app.workspace.is_git = true;
                app.workspace.branch = "master".into();
                // The chip shows the folder name; pin it so the checkout's own
                // name does not decide which labels fit.
                app.prefs.cwd = "/tmp/example-project".into();
                app.prefs.remote.cloud_host = connected.then(Default::default);
                let size = egui::vec2(width, 600.0);
                frame(&ctx, &mut app, size, vec![]);
                let texts = frame(&ctx, &mut app, size, vec![]);
                assert_eq!(rect(&ctx, "composer-location").is_some(), connected);
                let has = |label: &str| texts.iter().any(|(text, _)| text == label);
                assert_eq!(has("Local"), connected && width > 800.0, "{width}");
                if width > 300.0 {
                    assert!(has("Opus 5.6"), "{width}: {texts:?}");
                }
                let row: Vec<_> = [
                    "composer-environment",
                    "composer-location",
                    "composer-branch",
                    "composer-model",
                    "composer-effort",
                ]
                .iter()
                .filter_map(|id| rect(&ctx, id))
                .collect();
                for pair in row.windows(2) {
                    assert!(pair[0].right() <= pair[1].left() + 0.5, "{width}: {row:?}");
                    assert!((pair[0].center().y - pair[1].center().y).abs() < 1.5);
                }
                assert!(row.last().unwrap().right() <= width);
            }
        }
    }
}

#[test]
fn remembered_branch_shows_while_git_is_read_but_is_not_used_for_actions() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.known_branches
        .insert(app.prefs.cwd.clone(), "feature/cached".into());
    app.workspace = Workspace::default();
    assert_eq!(app.local_branch(), None, "nothing is loading");
    app.workspace_retry = true;
    assert_eq!(app.local_branch(), Some("feature/cached"));
    assert!(!app.workspace.is_git);
    app.workspace.error = Some("not a repository".into());
    assert_eq!(
        app.local_branch(),
        None,
        "a failed read never shows a stale branch"
    );
}

#[test]
fn row_text_is_centered_on_its_capitals_like_the_icons() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.state.model = "claude-opus-5-6".into();
    app.state.thinking = "high".into();
    app.workspace.is_git = true;
    app.workspace.branch = "Master".into();
    let size = egui::vec2(900.0, 600.0);
    frame(&ctx, &mut app, size, vec![]);
    let texts = frame(&ctx, &mut app, size, vec![]);
    let capital = ctx.fonts(|f| {
        f.layout_no_wrap(
            "H".into(),
            FontId::proportional(composer_toolbar::TEXT),
            Color32::WHITE,
        )
        .mesh_bounds
        .center()
        .y
    });
    for (label, id) in [
        ("Master", "composer-branch"),
        ("Opus 5.6", "composer-model"),
        ("High", "composer-effort"),
    ] {
        let text = texts.iter().find(|(text, _)| text == label).unwrap().1;
        let center = rect(&ctx, id).unwrap().center().y;
        assert!((text.top() + capital - center).abs() < 0.6, "{label}");
    }
}
