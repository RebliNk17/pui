//! Small, resolution-independent line icons (no platform-specific glyph fonts).
mod providers;
#[cfg(test)]
mod tests;
use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};
pub use providers::{draw_provider, has_provider_logo, provider_inline};

#[derive(Clone, Copy)]
pub enum Icon {
    Plus,
    Search,
    Sidebar,
    Board,
    Clock,
    Settings,
    Sliders,
    Sort,
    Folder,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Return,
    Globe,
    Cloud,
    Slack,
    Desktop,
    Tablet,
    Phone,
    Rotate,
    Inspect,
    Bell,
    Shield,
    Stop,
    Branch,
    File,
    Terminal,
    Command,
    Spark,
    Refresh,
    Rewind,
    Close,
    Copy,
    Grip,
    Details,
    Edit,
    Code,
    Expand,
    Collapse,
    Check,
    Mic,
    Play,
    Quote,
    Pin,
    Message,
    More,
    Agents,
    Trash,
    Box,
    Slash,
    At,
    Eye,
    List,
}

pub fn draw(ui: &Ui, rect: Rect, icon: Icon, color: Color32) {
    draw_scaled(ui, rect, icon, color, 1.0);
}

/// Draws `icon` so its longest side is exactly `size`, optically centered.
/// Icons have different natural extents; use this where several share a row.
pub fn draw_fitted(ui: &Ui, center: Pos2, size: f32, icon: Icon, color: Color32) {
    // Drawn extents: left, top, right, bottom.
    let (l, t, r, b) = match icon {
        Icon::Box => (-5.8, -6.5, 5.8, 6.5),
        Icon::Desktop => (-7.0, -6.0, 7.0, 7.0),
        Icon::Cloud => (-6.5, -5.0, 7.0, 4.5),
        Icon::Branch => (-6.0, -7.0, 7.0, 7.0),
        Icon::Sliders => (-6.0, -6.3, 6.0, 5.3),
        Icon::Shield => (-6.0, -7.0, 6.0, 7.0),
        _ => (-7.0, -7.0, 7.0, 7.0),
    };
    let scale = size / f32::max(r - l, b - t);
    let center = center - Vec2::new(l + r, t + b) * 0.5 * scale;
    draw_scaled(
        ui,
        Rect::from_center_size(center, Vec2::splat(size)),
        icon,
        color,
        scale,
    );
}

fn draw_scaled(ui: &Ui, rect: Rect, icon: Icon, color: Color32, scale: f32) {
    let colors = crate::theme::palette(ui.ctx());
    let p = ui.painter();
    let c = rect.center();
    let s = Stroke::new((1.3 * scale).max(1.0), color);
    let pt = |x: f32, y: f32| Pos2::new(c.x + x * scale, c.y + y * scale);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], s);
    };
    let outline = |x: f32, y: f32, w: f32, h: f32, r: u8| {
        p.rect_stroke(
            Rect::from_min_size(pt(x, y), Vec2::new(w, h) * scale),
            (r as f32 * scale).round() as u8,
            s,
            egui::StrokeKind::Inside,
        );
    };
    match icon {
        Icon::Eye => {
            // Two mirrored arcs around a pupil.
            let lid = |sign: f32| {
                (0..=24)
                    .map(|i| {
                        let t = i as f32 / 24.0;
                        pt(
                            -7.0 + 14.0 * t,
                            sign * 4.6 * (std::f32::consts::PI * t).sin(),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            p.add(egui::Shape::line(lid(-1.0), s));
            p.add(egui::Shape::line(lid(1.0), s));
            p.circle_stroke(c, 2.0 * scale, s);
        }
        Icon::List => {
            for y in [-4.5, 0.0, 4.5] {
                p.circle_filled(pt(-5.5, y), 1.1 * scale, color);
                line((-2.0, y), (6.5, y));
            }
        }
        Icon::Check => {
            line((-5.0, 0.0), (-1.0, 4.0));
            line((-1.0, 4.0), (6.0, -4.0));
        }
        Icon::Plus => {
            line((-5.0, 0.0), (5.0, 0.0));
            line((0.0, -5.0), (0.0, 5.0));
        }
        Icon::Box => {
            let hexagon = [
                (0.0, -6.5),
                (5.8, -3.2),
                (5.8, 3.2),
                (0.0, 6.5),
                (-5.8, 3.2),
                (-5.8, -3.2),
            ];
            p.add(egui::Shape::closed_line(
                hexagon.iter().map(|(x, y)| pt(*x, *y)).collect(),
                s,
            ));
            line((-5.8, -3.2), (0.0, 0.0));
            line((5.8, -3.2), (0.0, 0.0));
            line((0.0, 0.0), (0.0, 6.5));
        }
        Icon::Slash => {
            outline(-6.0, -6.0, 12.0, 12.0, 3);
            line((1.7, -3.2), (-1.7, 3.2));
        }
        Icon::At => {
            p.circle_stroke(c, 2.5 * scale, s);
            let mut path = vec![pt(2.5, -2.5), pt(2.5, 1.2)];
            path.extend((0..=6).map(|step| {
                let angle = std::f32::consts::PI * (1.0 - step as f32 / 6.0);
                pt(4.35 + 1.85 * angle.cos(), 1.2 + 1.85 * angle.sin())
            }));
            path.extend((0..=32).map(|step| {
                let angle = -(step as f32) / 32.0 * 1.68 * std::f32::consts::PI;
                pt(6.2 * angle.cos(), 6.2 * angle.sin())
            }));
            p.add(egui::Shape::line(path, s));
        }
        Icon::Search => {
            p.circle_stroke(pt(-1.0, -1.0), 4.5 * scale, s);
            line((2.5, 2.5), (6.0, 6.0));
        }
        Icon::Sidebar => {
            outline(-7.0, -6.0, 14.0, 12.0, 2);
            line((-2.0, -6.0), (-2.0, 6.0));
        }
        Icon::Board => {
            outline(-7.0, -6.0, 14.0, 12.0, 2);
            line((-2.5, -6.0), (-2.5, 6.0));
            line((2.5, -6.0), (2.5, 6.0));
            line((-5.0, -3.0), (-5.0, 1.0));
            line((0.0, -3.0), (0.0, -1.0));
            line((5.0, -3.0), (5.0, 3.0));
        }
        Icon::Clock => {
            p.circle_stroke(c, 6.0 * scale, s);
            line((0.0, -3.5), (0.0, 0.0));
            line((0.0, 0.0), (3.0, 2.0));
        }
        Icon::Settings => {
            p.circle_stroke(c, 4.5 * scale, s);
            p.circle_stroke(c, 1.8 * scale, s);
            for step in 0..8 {
                let angle = step as f32 * std::f32::consts::TAU / 8.0;
                let (y, x) = angle.sin_cos();
                line((x * 4.5, y * 4.5), (x * 6.5, y * 6.5));
            }
        }
        Icon::Sliders => {
            for (y, x) in [(-4.0, -2.0), (3.0, 3.0)] {
                line((-6.0, y), (6.0, y));
                p.circle_filled(pt(x, y), 2.3 * scale, colors.bg);
                p.circle_stroke(pt(x, y), 2.3 * scale, s);
            }
        }
        Icon::Sort => {
            line((-3.5, -6.0), (-3.5, 6.0));
            line((-6.5, 3.0), (-3.5, 6.0));
            line((-0.5, 3.0), (-3.5, 6.0));
            line((3.5, 6.0), (3.5, -6.0));
            line((0.5, -3.0), (3.5, -6.0));
            line((6.5, -3.0), (3.5, -6.0));
        }
        Icon::Folder => {
            p.add(egui::Shape::closed_line(
                vec![
                    pt(-7.0, -5.0),
                    pt(-2.0, -5.0),
                    pt(0.0, -3.0),
                    pt(7.0, -3.0),
                    pt(7.0, 6.0),
                    pt(-7.0, 6.0),
                ],
                s,
            ));
        }
        Icon::Pin => {
            // Upright pushpin: cap, tapered body, wide collar and needle.
            line((-3.5, -6.5), (3.5, -6.5));
            line((-2.0, -6.5), (-2.5, -1.5));
            line((2.0, -6.5), (2.5, -1.5));
            line((-2.5, -1.5), (-5.0, 1.5));
            line((2.5, -1.5), (5.0, 1.5));
            line((-5.0, 1.5), (5.0, 1.5));
            line((0.0, 1.5), (0.0, 7.0));
        }
        Icon::ArrowUp => {
            line((0.0, 6.0), (0.0, -6.0));
            line((0.0, -6.0), (-4.0, -2.0));
            line((0.0, -6.0), (4.0, -2.0));
        }
        Icon::ArrowDown => {
            line((0.0, -6.0), (0.0, 6.0));
            line((0.0, 6.0), (-4.0, 2.0));
            line((0.0, 6.0), (4.0, 2.0));
        }
        Icon::ArrowLeft => {
            line((6.0, 0.0), (-6.0, 0.0));
            line((-6.0, 0.0), (-2.0, -4.0));
            line((-6.0, 0.0), (-2.0, 4.0));
        }
        Icon::ArrowRight => {
            line((-6.0, 0.0), (6.0, 0.0));
            line((6.0, 0.0), (2.0, -4.0));
            line((6.0, 0.0), (2.0, 4.0));
        }
        Icon::Return => {
            line((6.0, -5.0), (6.0, 1.5));
            line((6.0, 1.5), (-6.0, 1.5));
            line((-6.0, 1.5), (-2.5, -2.0));
            line((-6.0, 1.5), (-2.5, 5.0));
        }
        Icon::Globe => {
            p.circle_stroke(c, 6.5 * scale, s);
            outline(-3.0, -6.5, 6.0, 13.0, 4);
            line((-6.0, 0.0), (6.0, 0.0));
        }
        Icon::Cloud => {
            p.add(egui::Shape::closed_line(
                vec![
                    pt(-5.0, 4.5),
                    pt(5.0, 4.5),
                    pt(7.0, 3.0),
                    pt(7.0, 0.5),
                    pt(5.0, -1.0),
                    pt(3.5, -1.0),
                    pt(2.0, -4.5),
                    pt(-1.5, -5.0),
                    pt(-4.0, -2.5),
                    pt(-4.5, -0.5),
                    pt(-6.5, 0.5),
                    pt(-6.5, 3.0),
                ],
                s,
            ));
        }
        Icon::Slack => {
            // Crisp tilted hash mark recognizable at 12–16px.
            line((-1.8, -5.5), (-3.0, 5.5));
            line((3.0, -5.5), (1.8, 5.5));
            line((-5.5, -2.0), (5.5, -2.0));
            line((-5.5, 2.2), (5.5, 2.2));
        }
        Icon::Desktop => {
            outline(-7.0, -6.0, 14.0, 10.0, 2);
            line((0.0, 4.0), (0.0, 7.0));
            line((-4.0, 7.0), (4.0, 7.0));
        }
        Icon::Tablet | Icon::Phone => {
            let width = if matches!(icon, Icon::Phone) {
                9.0
            } else {
                12.0
            };
            outline(-width / 2.0, -7.0, width, 14.0, 2);
            line((-1.5, 4.5), (1.5, 4.5));
        }
        Icon::Rotate => {
            outline(-4.0, -5.0, 8.0, 10.0, 2);
            p.add(egui::Shape::line(
                vec![pt(-7.0, 2.0), pt(-7.0, -7.0), pt(3.0, -7.0)],
                s,
            ));
            line((3.0, -7.0), (0.0, -10.0));
            line((3.0, -7.0), (0.0, -4.0));
        }
        Icon::Inspect => {
            p.add(egui::Shape::line(
                vec![
                    pt(-1.0, 6.0),
                    pt(-6.0, 6.0),
                    pt(-6.0, -6.0),
                    pt(6.0, -6.0),
                    pt(6.0, -1.0),
                ],
                s,
            ));
            p.add(egui::Shape::closed_line(
                vec![pt(0.0, 0.0), pt(6.5, 2.5), pt(3.2, 3.8), pt(1.8, 7.0)],
                s,
            ));
        }
        Icon::Bell => {
            p.add(egui::Shape::line(
                vec![
                    pt(-6.0, 4.0),
                    pt(-4.0, 1.0),
                    pt(-4.0, -3.0),
                    pt(-2.0, -6.0),
                    pt(2.0, -6.0),
                    pt(4.0, -3.0),
                    pt(4.0, 1.0),
                    pt(6.0, 4.0),
                    pt(-6.0, 4.0),
                ],
                s,
            ));
            line((-1.5, 6.0), (1.5, 6.0));
        }
        Icon::Shield => {
            p.add(egui::Shape::closed_line(
                vec![
                    pt(0.0, -7.0),
                    pt(6.0, -4.0),
                    pt(5.0, 3.0),
                    pt(0.0, 7.0),
                    pt(-5.0, 3.0),
                    pt(-6.0, -4.0),
                ],
                s,
            ));
            line((-2.5, 0.0), (-0.5, 2.0));
            line((-0.5, 2.0), (3.0, -2.0));
        }
        Icon::Stop => {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(8.0) * scale),
                2,
                color,
            );
        }
        Icon::Branch => {
            line((-4.0, -3.0), (-4.0, 3.0));
            line((-4.0, 1.0), (4.0, -3.0));
            for (x, y) in [(-4.0, -5.0), (-4.0, 5.0), (5.0, -4.0)] {
                p.circle_stroke(pt(x, y), 2.0 * scale, s);
            }
        }
        Icon::File => {
            p.add(egui::Shape::closed_line(
                vec![
                    pt(-5.0, -7.0),
                    pt(1.0, -7.0),
                    pt(5.0, -3.0),
                    pt(5.0, 7.0),
                    pt(-5.0, 7.0),
                ],
                s,
            ));
            line((1.0, -7.0), (1.0, -3.0));
            line((1.0, -3.0), (5.0, -3.0));
            line((-2.0, 1.0), (2.0, 1.0));
            line((-2.0, 4.0), (2.0, 4.0));
        }
        Icon::Terminal => {
            outline(-7.0, -6.0, 14.0, 12.0, 2);
            line((-4.0, -2.0), (-1.0, 0.0));
            line((-1.0, 0.0), (-4.0, 2.0));
            line((1.0, 3.0), (4.0, 3.0));
        }
        Icon::Command => {
            line((-5.0, -4.0), (0.0, 0.0));
            line((0.0, 0.0), (-5.0, 4.0));
            line((2.0, 5.0), (6.0, 5.0));
        }
        Icon::Spark => {
            p.add(egui::Shape::closed_line(
                vec![
                    pt(0.0, -7.0),
                    pt(2.0, -2.0),
                    pt(7.0, 0.0),
                    pt(2.0, 2.0),
                    pt(0.0, 7.0),
                    pt(-2.0, 2.0),
                    pt(-7.0, 0.0),
                    pt(-2.0, -2.0),
                ],
                s,
            ));
        }
        Icon::Refresh => {
            // A finely sampled circular arc, not the old seven-point polygon.
            // Vector tessellation stays smooth at Retina and fractional UI scales.
            let arc = (0..=48)
                .map(|step| {
                    let angle = std::f32::consts::FRAC_PI_4
                        + step as f32 / 48.0 * 1.5 * std::f32::consts::PI;
                    pt(6.0 * angle.cos(), 6.0 * angle.sin())
                })
                .collect();
            p.add(egui::Shape::line(arc, s));
            p.add(egui::Shape::line(
                vec![pt(0.0, -4.25), pt(4.25, -4.25), pt(4.25, -8.0)],
                s,
            ));
        }
        Icon::Rewind => {
            line((-6.0, -6.0), (-6.0, -1.0));
            line((-6.0, -1.0), (-1.0, -1.0));
            p.add(egui::Shape::line(
                vec![
                    pt(-6.0, -1.0),
                    pt(-3.0, -5.0),
                    pt(2.0, -5.0),
                    pt(6.0, -1.0),
                    pt(5.0, 4.0),
                    pt(1.0, 6.0),
                    pt(-3.0, 5.0),
                ],
                s,
            ));
        }
        Icon::Close => {
            line((-4.0, -4.0), (4.0, 4.0));
            line((-4.0, 4.0), (4.0, -4.0));
        }
        Icon::Copy => {
            // Two offset sheets, with a clear gap between their outlines.
            outline(-2.0, -2.0, 9.0, 10.0, 2);
            p.add(egui::Shape::line(
                vec![
                    pt(-5.0, 4.0),
                    pt(-6.0, 4.0),
                    pt(-6.0, -6.0),
                    pt(3.0, -6.0),
                    pt(3.0, -5.0),
                ],
                s,
            ));
        }
        Icon::Grip => {
            for x in [-2.0, 2.0] {
                for y in [-4.0, 0.0, 4.0] {
                    p.circle_filled(pt(x, y), 0.8 * scale, color);
                }
            }
        }
        Icon::Details => {
            outline(-6.0, -7.0, 12.0, 14.0, 2);
            for y in [-3.5, 0.0, 3.5] {
                p.circle_filled(pt(-3.0, y), 0.7 * scale, color);
                line((-0.5, y), (3.0, y));
            }
        }
        Icon::Edit => {
            line((-5.0, 4.0), (3.0, -5.0));
            line((-2.0, 6.0), (6.0, -3.0));
            line((3.0, -5.0), (6.0, -3.0));
            line((-5.0, 4.0), (-6.0, 7.0));
            line((-6.0, 7.0), (-2.0, 6.0));
        }
        Icon::Expand => {
            line((-6.0, 6.0), (6.0, -6.0));
            line((0.0, -6.0), (6.0, -6.0));
            line((6.0, -6.0), (6.0, 0.0));
            line((-6.0, 0.0), (-6.0, 6.0));
            line((-6.0, 6.0), (0.0, 6.0));
        }
        Icon::Collapse => {
            line((-7.0, 7.0), (-2.0, 2.0));
            line((-7.0, 2.0), (-2.0, 2.0));
            line((-2.0, 2.0), (-2.0, 7.0));
            line((7.0, -7.0), (2.0, -2.0));
            line((2.0, -7.0), (2.0, -2.0));
            line((2.0, -2.0), (7.0, -2.0));
        }
        Icon::Code => {
            line((-3.0, -5.0), (-7.0, 0.0));
            line((-7.0, 0.0), (-3.0, 5.0));
            line((3.0, -5.0), (7.0, 0.0));
            line((7.0, 0.0), (3.0, 5.0));
        }
        Icon::Message => {
            let points = [
                (-6., -5.),
                (6., -5.),
                (6., 3.),
                (0., 3.),
                (-4., 6.),
                (-4., 3.),
                (-6., 3.),
                (-6., -5.),
            ];
            for edge in points.windows(2) {
                line(edge[0], edge[1]);
            }
        }
        Icon::More => {
            for x in [-4., 0., 4.] {
                p.circle_filled(pt(x, 0.), 0.95 * scale, color);
            }
        }
        Icon::Quote => {
            // Two filled quotation marks: a round head with a short curved tail.
            for dx in [-3.6_f32, 3.6] {
                p.circle_filled(pt(dx, 1.6), 2.6 * scale, color);
                p.add(egui::Shape::line(
                    vec![
                        pt(dx - 2.4, 1.2),
                        pt(dx - 2.2, -2.0),
                        pt(dx - 0.4, -4.4),
                        pt(dx + 1.6, -5.4),
                    ],
                    s,
                ));
            }
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![pt(-3.5, -5.5), pt(5.5, 0.0), pt(-3.5, 5.5)],
                Color32::TRANSPARENT,
                Stroke::new(s.width, color),
            ));
        }
        Icon::Agents => {
            // Overlapping diamonds (background tasks / subagents), matching quiet line weight.
            p.add(egui::Shape::closed_line(
                vec![pt(-2.0, -5.0), pt(2.5, 0.0), pt(-2.0, 5.0), pt(-6.5, 0.0)],
                s,
            ));
            line((1.5, -4.5), (6.0, 0.0));
            line((6.0, 0.0), (1.5, 4.5));
        }
        Icon::Trash => {
            line((-5.5, -4.0), (5.5, -4.0));
            line((-2.0, -6.0), (2.0, -6.0));
            line((-2.0, -6.0), (-2.0, -4.0));
            line((2.0, -6.0), (2.0, -4.0));
            outline(-4.5, -4.0, 9.0, 10.0, 1);
            line((-1.5, -1.5), (-1.5, 3.5));
            line((1.5, -1.5), (1.5, 3.5));
        }
        Icon::Mic => {
            // Microphone capsule
            p.rect_stroke(
                Rect::from_min_max(pt(-2.5, -6.5), pt(2.5, 0.5)),
                2.5 * scale,
                s,
                egui::StrokeKind::Middle,
            );
            // U-shaped cradle arc
            let arc: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 10.0);
                    pt(-4.8 * a.cos(), -0.5 + 4.2 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(arc, s));
            // Stem and base
            line((0.0, 3.7), (0.0, 6.5));
            line((-2.8, 6.5), (2.8, 6.5));
        }
    }
}

pub fn chevron(ui: &Ui, rect: Rect, open: bool, color: Color32) {
    let c = rect.center();
    let points = if open {
        [
            c + egui::vec2(-2.5, -1.0),
            c + egui::vec2(0.0, 1.5),
            c + egui::vec2(2.5, -1.0),
        ]
    } else {
        [
            c + egui::vec2(-1.0, -2.5),
            c + egui::vec2(1.5, 0.0),
            c + egui::vec2(-1.0, 2.5),
        ]
    };
    ui.painter()
        .add(egui::Shape::line(points.to_vec(), Stroke::new(1.0, color)));
}

pub fn button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    toolbar_control(ui, icon, tip, None)
}

pub fn toggle_button(ui: &mut Ui, icon: Icon, tip: &str, selected: bool) -> Response {
    toolbar_control(ui, icon, tip, Some(selected))
}

fn toolbar_control(ui: &mut Ui, icon: Icon, tip: &str, selection: Option<bool>) -> Response {
    let colors = crate::theme::palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(Vec2::splat(ui.spacing().interact_size.y), Sense::click());
    let selected = selection == Some(true);
    let hot = ui.is_enabled() && (response.hovered() || response.has_focus());
    if selected || hot {
        ui.painter().rect_filled(
            rect.shrink(1.0),
            6,
            if selected {
                colors.accent_bg
            } else {
                colors.hover
            },
        );
    }
    if response.has_focus() && ui.is_enabled() {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            6,
            Stroke::new(1.0, colors.muted),
            egui::StrokeKind::Inside,
        );
    }
    let enabled = ui.is_enabled();
    draw(
        ui,
        rect,
        icon,
        if !enabled {
            colors.dim.gamma_multiply(0.45)
        } else if selected {
            colors.accent
        } else if hot {
            colors.text
        } else {
            colors.muted
        },
    );
    response.widget_info(|| match selection {
        Some(active) => {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, active, tip)
        }
        None => egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tip),
    });
    if enabled {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
    } else {
        response
    }
}

/// Compact icon + label action with one hit target and no font-symbol fallback.
pub fn labeled_button(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> Response {
    let colors = crate::theme::palette(ui.ctx());
    ui.add_enabled(enabled, |ui: &mut Ui| {
        let galley =
            ui.painter()
                .layout_no_wrap(label.into(), egui::FontId::proportional(10.0), colors.dim);
        let icon_size = 12.0;
        let gap = 4.0;
        // Match egui's horizontal-row height so preceding metadata labels do not
        // stay centered on a shorter row while this action extends below them.
        let height = 18.0_f32.max(galley.size().y);
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(galley.size().x + icon_size + gap, height),
            Sense::click(),
        );
        let hovered = response.hovered() || response.has_focus();
        let color = if hovered && ui.is_enabled() {
            colors.text
        } else {
            colors.dim
        };
        if hovered && ui.is_enabled() {
            ui.painter().rect_filled(rect, 5, colors.hover);
        }
        draw_scaled(
            ui,
            Rect::from_center_size(
                rect.left_center() + egui::vec2(icon_size / 2.0, 0.0),
                Vec2::splat(icon_size),
            ),
            icon,
            color,
            icon_size / 16.0,
        );
        ui.painter().galley_with_override_text_color(
            rect.left_center() + egui::vec2(icon_size + gap, -galley.size().y / 2.0),
            galley,
            color,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
        });
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    })
}

/// Icon-only footer action (24px hit target) with a two-line rich tooltip:
/// a title and a short explanation. Use for compact message action bars.
pub fn action(ui: &mut Ui, icon: Icon, title: &str, detail: &str, enabled: bool) -> Response {
    action_with_state(ui, icon, title, detail, enabled, false)
}

/// Like [`action`], with an optional "active" state that tints the icon (e.g. Copied ✓).
pub fn action_with_state(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    detail: &str,
    enabled: bool,
    active: bool,
) -> Response {
    let colors = crate::theme::palette(ui.ctx());
    let response = ui.add_enabled(enabled, |ui: &mut Ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
        let hot = (response.hovered() || response.has_focus()) && ui.is_enabled();
        if hot {
            ui.painter().rect_filled(rect, 6, colors.hover);
        }
        let color = if active {
            colors.accent
        } else if hot {
            colors.text
        } else {
            colors.dim
        };
        draw_scaled(
            ui,
            Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
            icon,
            color,
            14.0 / 16.0,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), title)
        });
        #[cfg(test)]
        {
            let pass = ui.ctx().cumulative_pass_nr();
            ui.ctx().data_mut(|d| {
                let list = d.get_temp_mut_or_default::<Vec<(u64, Rect)>>(action_test_id(title));
                list.retain(|(p, _)| *p == pass);
                list.push((pass, rect));
            });
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    });
    let tip = |ui: &mut Ui| {
        ui.set_max_width(240.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(egui::RichText::new(title).size(12.5).color(colors.text));
        if !detail.is_empty() {
            ui.add(
                egui::Label::new(egui::RichText::new(detail).size(11.0).color(colors.muted)).wrap(),
            );
        }
    };
    response.on_hover_ui(tip)
}

#[cfg(test)]
pub fn action_test_id(title: &str) -> egui::Id {
    egui::Id::new("icon-action-rect").with(title)
}

/// Test helper: last painted rect of the icon action with `title`.
#[cfg(test)]
pub fn action_rect(ctx: &egui::Context, title: &str) -> Option<Rect> {
    action_rects(ctx, title).last().copied()
}

/// Test helper: every rect painted for `title` during the latest pass that drew it.
#[cfg(test)]
pub fn action_rects(ctx: &egui::Context, title: &str) -> Vec<Rect> {
    ctx.data(|d| d.get_temp::<Vec<(u64, Rect)>>(action_test_id(title)))
        .unwrap_or_default()
        .into_iter()
        .map(|(_, r)| r)
        .collect()
}

pub fn inline(ui: &mut Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    draw(ui, rect, icon, color);
}
