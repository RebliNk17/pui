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

fn bar(
    app: &mut Pui,
    ctx: &egui::Context,
    width: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(width, 760.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| app.top_bar(ctx),
    )
}

fn click_pos(app: &mut Pui, ctx: &egui::Context, width: f32, pos: egui::Pos2) {
    for pressed in [true, false] {
        bar(
            app,
            ctx,
            width,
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
fn fixed_content_width_does_not_let_sidebar_content_resize_the_panel() {
    let ctx = egui::Context::default();
    let id = egui::Id::new("details-overflow-fixture");
    let frame = |width, content_width, events, expected| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 760.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                let pane = egui::SidePanel::right(id)
                    .default_width(300.)
                    .width_range(220. ..=600.)
                    .constrain_content_width(true)
                    .show(ctx, |ui| {
                        ui.allocate_exact_size(egui::vec2(content_width, 22.), Sense::hover());
                    });
                assert_eq!(pane.response.rect.width(), expected);
                assert_eq!(ctx.available_rect().right(), width - expected);
            },
        );
        assert_eq!(
            egui::containers::panel::PanelState::load(&ctx, id)
                .unwrap()
                .size()
                .x,
            expected
        );
    };
    for (width, content) in [(1300., 460.), (1120., 720.), (1500., 210.)] {
        frame(width, content, vec![], 300.);
    }
    ctx.memory_mut(|m| m.request_focus(id.with("__resize")));
    frame(
        1500.,
        720.,
        vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        308.,
    );
    frame(1120., 720., vec![], 308.);
}

#[test]
fn session_details_ignores_legacy_width_and_stays_bounded_with_long_values() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    app.workspace.branch = "a-long-branch-name-".repeat(40);
    let legacy = egui::Id::new("floating-inspector-v2");
    ctx.data_mut(|d| {
        d.insert_persisted(
            legacy,
            egui::containers::panel::PanelState {
                rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 760.)),
            },
        )
    });
    let id = egui::Id::new(crate::app::views::SESSION_DETAILS_PANE);
    for width in [1440., 1120.] {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 760.),
                )),
                ..Default::default()
            },
            |ctx| {
                app.inspector(ctx);
                assert_eq!(ctx.available_rect().right(), width - 300.);
            },
        );
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.elided && t.galley.job.text == app.workspace.branch)));
        assert_eq!(
            egui::containers::panel::PanelState::load(&ctx, id)
                .unwrap()
                .size()
                .x,
            300.
        );
    }
}

#[test]
fn toolbar_hides_pr_and_split_view_when_no_pr_exists_and_shows_pr_chip_when_bound() {
    for mode in [theme::Theme::Light, theme::Theme::Dark] {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        mode.apply(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.0);
        app.draft = "Unsent message".into();
        let chat = app.ensure_agent();

        // No PR bound -> no PR chip and no Split View icon in the top bar.
        bar(&mut app, &ctx, 1280.0, vec![]);
        assert!(
            ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("pr-toolbar-chip")))
                .is_none(),
            "PR tab must be completely hidden when there is no PR"
        );
        assert!(
            ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("split-view-toolbar-button")))
                .is_none(),
            "Split view icon is sidebar-only"
        );

        // Background tasks button toggles without losing draft or switching chats.
        let bg_rect = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("bg-tasks-toolbar-button")))
            .expect("Background tasks toolbar icon");
        click_pos(&mut app, &ctx, 1280.0, bg_rect.center());
        assert!(app.background_tasks.open);
        assert_eq!(app.agents.active, chat);
        assert_eq!(app.draft, "Unsent message");

        // Bind a PR -> `#42` chip appears automatically and toggles the PR pane.
        app.pr_control(
            &chat,
            &json!({"action": "pr_bind", "url": "https://github.com/acme/pui/pull/42"}),
        )
        .unwrap();
        app.pr_pane.close();
        bar(&mut app, &ctx, 1280.0, vec![]);
        let pr_rect = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("pr-toolbar-chip")))
            .expect("PR chip must appear when a PR is bound");
        click_pos(&mut app, &ctx, 1280.0, pr_rect.center());
        assert!(app.pr_pane.open);
        assert!(!app.background_tasks.open);
        assert_eq!(app.draft, "Unsent message");
    }
}
