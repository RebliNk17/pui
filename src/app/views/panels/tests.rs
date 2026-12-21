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
