use super::*;

fn limit(tokens: u64, model: Option<&str>, session: Option<&str>, since: Option<i64>) -> Limit {
    Limit {
        tokens,
        model: model.map(Into::into),
        session: session.map(Into::into),
        since,
    }
}
fn app(ctx: &egui::Context) -> (Pui, Receiver<Value>) {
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
    app.state = State {
        session_file: Some("/fixture/chat.jsonl".into()),
        session_id: Some("session-1".into()),
        provider: "local".into(),
        model: "big".into(),
        context_window: 1_000_000.0,
        ..Default::default()
    };
    let (client, _, commands) = rpc::Client::stub_with_records();
    app.client = Some(client);
    (app, commands)
}
fn frame(
    ctx: &egui::Context,
    app: &mut Pui,
    width: f32,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 800.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add_space(250.0);
                app.composer(ui, ctx);
            });
        },
    );
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(t) => Some((
                t.galley.job.text.clone(),
                // Right-aligned text is positioned by its right edge.
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}
fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]
}
fn type_draft(ctx: &egui::Context, app: &mut Pui, draft: &str) {
    app.draft = draft.into();
    app.focus_composer = true;
    frame(ctx, app, 1000.0, vec![]);
    let id = egui::Id::new("composer");
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(draft.chars().count()),
        )));
    state.store(ctx, id);
    frame(ctx, app, 1000.0, vec![]);
}
fn click(ctx: &egui::Context, app: &mut Pui, text: &str) {
    let labels = frame(ctx, app, 1000.0, vec![]);
    let pos = labels
        .iter()
        .find(|(label, _)| label == text)
        .unwrap_or_else(|| panic!("missing {text}: {labels:?}"))
        .1
        .center();
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            1000.0,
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
fn values_parse_format_and_reject_out_of_range() {
    for (text, tokens) in [
        ("100k", 100_000),
        ("600K", 600_000),
        ("1.5m", 1_500_000),
        ("10m", 10_000_000),
        ("250,000", 250_000),
        ("123456", 123_456),
    ] {
        assert_eq!(parse(text), Ok(tokens), "{text}");
        assert_eq!(parse(&label(tokens)), Ok(tokens), "{text}");
    }
    for text in [
        "", "99k", "10.1m", "-600k", "600", "inf", "nan", "1e6", "k", "6 00k",
    ] {
        assert!(parse(text).is_err(), "{text}");
    }
}
#[test]
fn a_new_limit_replaces_only_the_scopes_it_covers() {
    let mut limits = vec![
        limit(250_000, Some("a/x"), Some("s1"), None),
        limit(400_000, None, Some("s2"), None),
        limit(400_000, Some("b/y"), None, Some(5)),
    ];
    add(&mut limits, limit(300_000, None, Some("s1"), None));
    assert_eq!(limits.len(), 3);
    assert!(limits.iter().all(|l| l.model.as_deref() != Some("a/x")));
    add(&mut limits, limit(500_000, Some("b/y"), None, None));
    assert_eq!(limits.len(), 3);
    add(&mut limits, limit(600_000, None, None, None));
    assert_eq!(limits, vec![limit(600_000, None, None, None)]);
    for i in 0..100 {
        add(
            &mut limits,
            limit(600_000, None, Some(&format!("s{i}")), None),
        );
    }
    assert_eq!(limits.len(), MAX_LIMITS);
}
fn labels(ctx: &egui::Context, app: &mut Pui, width: f32) -> Vec<(String, egui::Rect)> {
    frame(ctx, app, width, vec![]);
    frame(ctx, app, width, vec![])
}
fn assert_shown(labels: &[(String, egui::Rect)], expected: &[&str]) {
    for text in expected {
        assert!(
            labels.iter().any(|(l, _)| l == text),
            "missing {text}: {labels:?}"
        );
    }
}
#[test]
fn no_value_shows_the_reasons_then_three_enters_apply_the_recommended_answers() {
    let ctx = egui::Context::default();
    let (mut app, commands) = app(&ctx);
    type_draft(&ctx, &mut app, "/autocompact ");
    let menu = labels(&ctx, &mut app, 1000.0);
    assert_shown(
        &menu,
        &[
            "250k",
            "Lowest cost, summarizes most often",
            "400k",
            "Recommended: focused and cheaper, with room for large tasks",
            "600k",
            "Keeps more detail, costs more per message",
            "800k",
            "Keeps the most detail, highest cost",
            "250k, 400k recommended, 600k, 800k or something else",
        ],
    );
    assert!(!menu.iter().any(|(l, _)| l.contains("Esc dismiss")));
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
    assert!(app.draft.is_empty());
    assert_shown(
        &labels(&ctx, &mut app, 1000.0),
        &[
            "When should chats auto-compact?",
            "1 of 3",
            "Older messages are summarized at this size. The full chat stays saved.",
            "Recommended",
            "Keeps long chats focused and cheaper, with room for large tasks",
            "Something else: 100k to 10m",
        ],
    );
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
    assert_shown(
        &labels(&ctx, &mut app, 1000.0),
        &[
            "Use 400k for which models?",
            "2 of 3",
            "All models above 400k",
            "Smaller models stay at 85%",
            "Other models keep their current limit",
        ],
    );
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
    assert_shown(
        &labels(&ctx, &mut app, 1000.0),
        &[
            "In which chats?",
            "3 of 3",
            "All chats",
            "Existing and new",
            "This chat and new ones",
            "Other existing chats don't change",
            "Only this chat",
        ],
    );
    assert!(app.prefs.settings.compact_limits.is_empty());
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
    assert!(app.autocompact.is_none());
    assert_eq!(
        app.prefs.settings.compact_limits,
        vec![limit(400_000, None, None, None)]
    );
    assert!(
        app.toasts
            .items
            .iter()
            .any(|t| { t.title == "Auto-compact set to 400k for models above 400k in all chats" })
    );
    assert!(commands.try_iter().any(|c| {
        c["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("/pui-settings ") && m.contains("\"tokens\":400000"))
    }));
}
#[test]
fn typed_picked_and_partial_values_skip_the_size_question() {
    for (draft, keys, expected) in [
        ("/autocompact ", vec![egui::Key::ArrowDown], 600_000),
        ("/autocompact 2", vec![], 250_000),
        ("/autocompact 1.5m", vec![], 1_500_000),
    ] {
        let ctx = egui::Context::default();
        let (mut app, _commands) = app(&ctx);
        type_draft(&ctx, &mut app, draft);
        for k in keys {
            frame(&ctx, &mut app, 1000.0, key(k));
        }
        frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
        let card = app.autocompact.as_ref().expect(draft);
        assert_eq!(
            (card.tokens, card.page),
            (expected, Page::Models),
            "{draft}"
        );
        assert_shown(&labels(&ctx, &mut app, 1000.0), &["1 of 2"]);
    }
}
#[test]
fn tab_inserts_a_value_without_submitting() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app(&ctx);
    type_draft(&ctx, &mut app, "/autocompact ");
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Tab));
    assert_eq!(app.draft, "/autocompact 400k ");
    assert!(app.autocompact.is_none());
}
#[test]
fn a_custom_size_is_validated_in_the_card() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app(&ctx);
    app.open_autocompact("");
    labels(&ctx, &mut app, 1000.0);
    for _ in 0..3 {
        frame(&ctx, &mut app, 1000.0, key(egui::Key::ArrowDown));
    }
    labels(&ctx, &mut app, 1000.0);
    frame(
        &ctx,
        &mut app,
        1000.0,
        vec![egui::Event::Text("50k".into())],
    );
    assert_eq!(app.autocompact.as_ref().unwrap().text, "50k");
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
    assert_eq!(app.autocompact.as_ref().unwrap().page, Page::Size);
    assert_shown(&labels(&ctx, &mut app, 1000.0), &[RANGE_ERROR]);
    app.autocompact.as_mut().unwrap().text = "350k".into();
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Enter));
    let card = app.autocompact.as_ref().unwrap();
    assert_eq!((card.page, card.tokens), (Page::Models, 350_000));
}
#[test]
fn invalid_values_and_unconnected_chats_keep_the_draft() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app(&ctx);
    app.draft = "/autocompact 50k".into();
    assert!(app.submit_command());
    assert!(app.autocompact.is_none() && app.state.error.is_some());
    assert_eq!(app.draft, "/autocompact 50k");
    app.state.session_id = None;
    app.draft = "/autocompact 600k".into();
    assert!(app.submit_command());
    assert!(app.autocompact.is_none());
    assert_eq!(app.draft, "/autocompact 600k");
}
#[test]
fn clicks_and_number_keys_save_narrower_scopes_and_escape_changes_nothing() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app(&ctx);
    app.open_autocompact("400k");
    let only = format!("Only {}", model_picker::model_label(&app.state));
    labels(&ctx, &mut app, 1000.0);
    click(&ctx, &mut app, &only);
    click(&ctx, &mut app, "This chat and new ones");
    let saved = app.prefs.settings.compact_limits.clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].model.as_deref(), Some("local/big"));
    assert_eq!(saved[0].session.as_deref(), Some("session-1"));
    assert!(saved[0].since.is_some());

    app.open_autocompact("800k");
    labels(&ctx, &mut app, 1000.0);
    assert!(app.autocompact_owns_escape(&ctx));
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Escape));
    assert!(app.autocompact.is_none());
    assert_eq!(app.prefs.settings.compact_limits, saved);

    app.open_autocompact("");
    for n in [egui::Key::Num4, egui::Key::Num1, egui::Key::Num3] {
        labels(&ctx, &mut app, 1000.0);
        frame(&ctx, &mut app, 1000.0, key(n));
    }
    assert_eq!(
        app.prefs.settings.compact_limits.last(),
        Some(&limit(800_000, None, Some("session-1"), None))
    );
}
#[test]
fn a_model_smaller_than_the_limit_cannot_be_chosen_alone() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app(&ctx);
    app.state.context_window = 200_000.0;
    app.open_autocompact("600k");
    assert_shown(
        &labels(&ctx, &mut app, 1000.0),
        &["Not available: its context window is 200k"],
    );
    let only = format!("Only {}", model_picker::model_label(&app.state));
    click(&ctx, &mut app, &only);
    labels(&ctx, &mut app, 1000.0);
    frame(&ctx, &mut app, 1000.0, key(egui::Key::Num2));
    assert_eq!(app.autocompact.as_ref().unwrap().page, Page::Models);
}
#[test]
fn every_question_fits_narrow_zoomed_windows_in_both_themes() {
    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        for zoom in [1.0, 1.5] {
            let ctx = egui::Context::default();
            let (mut app, _commands) = app(&ctx);
            mode.apply(&ctx);
            ctx.set_zoom_factor(zoom);
            app.open_autocompact("");
            for (page, text) in [
                (Page::Size, "1 of 3"),
                (Page::Models, "2 of 3"),
                (Page::Chats, "3 of 3"),
            ] {
                app.autocompact.as_mut().unwrap().go(page);
                let shown = labels(&ctx, &mut app, 420.0);
                assert_shown(&shown, &[text, "Recommended"]);
                let right = ctx.screen_rect().right();
                for (label, rect) in &shown {
                    assert!(
                        rect.left() >= 0.0 && rect.right() <= right,
                        "{label} {rect:?} exceeds {right}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_card_belongs_to_its_chat_and_survives_loading_changes() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app(&ctx);
    app.open_autocompact("400k");
    app.state.session_file = Some("/fixture/saved-later.jsonl".into());
    app.ensure_agent();
    assert!(app.autocompact_visible());
    app.state.session_id = Some("another-chat".into());
    assert!(!app.autocompact_visible());
}
