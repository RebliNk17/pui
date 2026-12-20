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

fn click(app: &mut Pui, ctx: &egui::Context, width: f32, label: &str) {
    let output = bar(app, ctx, width, vec![]);
    let pos = crate::app::files::tests::text(&output, label);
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
fn panels_and_compact_views_open_the_same_chat_panes_without_losing_a_draft() {
    for (width, label) in [(460.0, "Views"), (1280.0, "Panels")] {
        for mode in [theme::Theme::Light, theme::Theme::Dark] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            mode.apply(&ctx);
            ctx.style_mut(|s| s.animation_time = 0.0);
            app.open_factory();
            app.draft = "Unsent message".into();
            let chat = app.agents.active.clone();
            for pane in ["Pull request", "Background tasks"] {
                bar(&mut app, &ctx, width, vec![]);
                click(&mut app, &ctx, width, label);
                bar(&mut app, &ctx, width, vec![]);
                click(&mut app, &ctx, width, pane);
                assert!(!app.factory.open);
                assert_eq!(app.pr_pane.open, pane == "Pull request");
                assert_eq!(app.background_tasks.open, pane == "Background tasks");
                assert_eq!(app.agents.active, chat);
                assert_eq!(app.draft, "Unsent message");
            }
        }
    }
}
