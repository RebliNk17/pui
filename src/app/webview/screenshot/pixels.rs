//! All geometry refers to the frozen capture, never a retargeted live page.
use super::*;
use image::ImageEncoder;

pub(super) const MAX_CALLOUT_LABEL: usize = 32;

pub(in crate::app::webview) struct Frozen {
    pub pixels: Arc<image::RgbaImage>,
    pub lease: Arc<Lease>,
    pub preview: Option<egui::ColorImage>,
}
impl Clone for Frozen {
    fn clone(&self) -> Self {
        Self {
            pixels: self.pixels.clone(),
            lease: self.lease.clone(),
            preview: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AnnotationColor {
    #[default]
    Coral,
    Amber,
    Green,
    Blue,
}

impl AnnotationColor {
    pub(super) const ALL: [Self; 4] = [Self::Coral, Self::Amber, Self::Green, Self::Blue];

    pub(super) const fn rgba(self) -> [u8; 4] {
        match self {
            Self::Coral => [239, 68, 68, 255],
            Self::Amber => [234, 158, 43, 255],
            Self::Green => [46, 170, 108, 255],
            Self::Blue => [56, 132, 224, 255],
        }
    }

    pub(super) const fn color32(self) -> egui::Color32 {
        let [r, g, b, _] = self.rgba();
        egui::Color32::from_rgb(r, g, b)
    }

    pub(super) const fn badge_fg(self) -> [u8; 4] {
        match self {
            Self::Amber => [24, 24, 24, 255],
            Self::Coral | Self::Green | Self::Blue => [255, 255, 255, 255],
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Coral => "Coral",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Blue => "Blue",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Crop,
    Rectangle,
    Arrow,
    Highlight,
    Callout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mark {
    pub tool: Tool,
    pub color: AnnotationColor,
    pub from: [u32; 2],
    pub to: [u32; 2],
    pub badge: u8,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Edits {
    pub crop: Region,
    pub marks: Vec<Mark>,
}

pub(super) fn sanitize_callout_label(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_control() {
            continue;
        }
        if out.chars().count() >= MAX_CALLOUT_LABEL {
            break;
        }
        out.push(if (' '..='~').contains(&ch) { ch } else { '?' });
    }
    out.trim().to_owned()
}

impl Edits {
    pub(super) fn full(image: &image::RgbaImage) -> Self {
        Self {
            crop: Region {
                x: 0,
                y: 0,
                w: image.width(),
                h: image.height(),
            },
            marks: Vec::new(),
        }
    }

    pub(super) fn next_callout_badge(&self) -> u8 {
        let count = self
            .marks
            .iter()
            .filter(|mark| mark.tool == Tool::Callout)
            .count();
        ((count % 9) + 1) as u8
    }

    pub(super) fn apply_with(
        &mut self,
        tool: Tool,
        color: AnnotationColor,
        label: &str,
        from: [u32; 2],
        to: [u32; 2],
        size: [u32; 2],
    ) -> bool {
        if (tool != Tool::Callout && from == to)
            || from[0] >= size[0]
            || from[1] >= size[1]
            || to[0] >= size[0]
            || to[1] >= size[1]
        {
            return false;
        }
        if tool == Tool::Crop {
            let (x, y) = (from[0].min(to[0]), from[1].min(to[1]));
            self.crop = Region {
                x,
                y,
                w: from[0].abs_diff(to[0]) + 1,
                h: from[1].abs_diff(to[1]) + 1,
            };
        } else {
            if self.marks.len() >= 32 {
                return false;
            }
            let badge = if tool == Tool::Callout {
                self.next_callout_badge()
            } else {
                0
            };
            let clean_label = if tool == Tool::Callout {
                sanitize_callout_label(label)
            } else {
                String::new()
            };
            self.marks.push(Mark {
                tool,
                color,
                from,
                to,
                badge,
                label: clean_label,
            });
        }
        true
    }
}

fn blend_pixel(image: &mut image::RgbaImage, x: i32, y: i32, src: [u8; 4]) {
    if x < 0 || y < 0 || x >= image.width() as i32 || y >= image.height() as i32 {
        return;
    }
    let (ux, uy) = (x as u32, y as u32);
    let alpha = src[3] as u32;
    if alpha == 255 {
        image.put_pixel(ux, uy, image::Rgba(src));
        return;
    }
    if alpha == 0 {
        return;
    }
    let dst = image.get_pixel(ux, uy).0;
    let inv = 255 - alpha;
    let r = ((src[0] as u32 * alpha + dst[0] as u32 * inv + 127) / 255) as u8;
    let g = ((src[1] as u32 * alpha + dst[1] as u32 * inv + 127) / 255) as u8;
    let b = ((src[2] as u32 * alpha + dst[2] as u32 * inv + 127) / 255) as u8;
    image.put_pixel(ux, uy, image::Rgba([r, g, b, 255]));
}

fn line(image: &mut image::RgbaImage, from: [f32; 2], to: [f32; 2], rgba: [u8; 4]) {
    let distance = (to[0] - from[0]).abs().max((to[1] - from[1]).abs()).ceil() as u32;
    for n in 0..=distance {
        let t = n as f32 / distance.max(1) as f32;
        let x = (from[0] + (to[0] - from[0]) * t).round() as i32;
        let y = (from[1] + (to[1] - from[1]) * t).round() as i32;
        for dy in -1..=1 {
            for dx in -1..=1 {
                blend_pixel(image, x + dx, y + dy, rgba);
            }
        }
    }
}

fn draw_highlight(image: &mut image::RgbaImage, from: [u32; 2], to: [u32; 2], color: [u8; 4]) {
    let x0 = from[0].min(to[0]) as i32;
    let x1 = from[0].max(to[0]) as i32;
    let y0 = from[1].min(to[1]) as i32;
    let y1 = from[1].max(to[1]) as i32;
    let fill = [color[0], color[1], color[2], 72];
    let border = [color[0], color[1], color[2], 196];
    for y in y0..=y1 {
        for x in x0..=x1 {
            let on_edge = x == x0 || x == x1 || y == y0 || y == y1;
            blend_pixel(image, x, y, if on_edge { border } else { fill });
        }
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '"' => [0x0A, 0x0A, 0x04, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x0A, 0x1F, 0x0A, 0x0A, 0x1F, 0x0A, 0x00],
        '$' => [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '\'' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '*' => [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x04],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        ';' => [0x00, 0x04, 0x00, 0x00, 0x04, 0x04, 0x08],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '?' => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
        '@' => [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        '\\' => [0x10, 0x08, 0x08, 0x04, 0x02, 0x02, 0x01],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        '^' => [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '`' => [0x08, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00],
        'a' => [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x1E],
        'c' => [0x00, 0x00, 0x0E, 0x10, 0x10, 0x11, 0x0E],
        'd' => [0x01, 0x01, 0x0F, 0x11, 0x11, 0x11, 0x0F],
        'e' => [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x08, 0x1E, 0x08, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x0F, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'h' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1E, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        '{' => [0x02, 0x04, 0x04, 0x08, 0x04, 0x04, 0x02],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '}' => [0x08, 0x04, 0x04, 0x02, 0x04, 0x04, 0x08],
        '~' => [0x00, 0x08, 0x15, 0x02, 0x00, 0x00, 0x00],
        _ => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
    }
}

fn draw_glyph_5x7(image: &mut image::RgbaImage, x: i32, y: i32, ch: char, color: [u8; 4]) {
    let rows = glyph_5x7(ch);
    for (row_idx, bits) in rows.iter().enumerate() {
        for col_idx in 0..5 {
            if (bits >> (4 - col_idx)) & 1 == 1 {
                blend_pixel(image, x + col_idx, y + row_idx as i32, color);
            }
        }
    }
}

fn draw_text_5x7(image: &mut image::RgbaImage, x: i32, y: i32, text: &str, color: [u8; 4]) {
    for (idx, ch) in text.chars().take(MAX_CALLOUT_LABEL).enumerate() {
        draw_glyph_5x7(image, x + idx as i32 * 6, y, ch, color);
    }
}

fn draw_callout(image: &mut image::RgbaImage, mark: &Mark) {
    let w = image.width() as i32;
    let h = image.height() as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let radius = 8_i32;
    let cx = (mark.from[0] as i32).clamp(radius.min(w - 1), (w - 1 - radius).max(0));
    let cy = (mark.from[1] as i32).clamp(radius.min(h - 1), (h - 1 - radius).max(0));
    let fill = mark.color.rgba();

    if mark.from != mark.to {
        let tx = mark.to[0] as f32;
        let ty = mark.to[1] as f32;
        let dist = (tx - cx as f32).hypot(ty - cy as f32);
        if dist >= 10.0 {
            line(image, [cx as f32, cy as f32], [tx, ty], fill);
            for dy in -2..=2 {
                for dx in -2..=2 {
                    if dx * dx + dy * dy <= 4 {
                        blend_pixel(image, mark.to[0] as i32 + dx, mark.to[1] as i32 + dy, fill);
                    }
                }
            }
        }
    }

    let ring = [255, 255, 255, 235];
    for dy in -(radius + 1)..=(radius + 1) {
        for dx in -(radius + 1)..=(radius + 1) {
            let d2 = dx * dx + dy * dy;
            if d2 <= radius * radius {
                blend_pixel(image, cx + dx, cy + dy, fill);
            } else if d2 <= (radius + 1) * (radius + 1) {
                blend_pixel(image, cx + dx, cy + dy, ring);
            }
        }
    }

    let digit = char::from_digit((mark.badge.clamp(1, 9)) as u32, 10).unwrap_or('1');
    draw_glyph_5x7(image, cx - 2, cy - 3, digit, mark.color.badge_fg());

    if !mark.label.is_empty() {
        let chars_len = mark.label.chars().count().min(MAX_CALLOUT_LABEL) as i32;
        let desired_w = chars_len * 6 - 1 + 8;
        let pill_h = 13;
        let right_start = cx + radius + 3;
        let right_space = w - right_start;
        let left_space = cx - radius - 3;
        let (pill_x, pill_w) = if right_space >= desired_w {
            (right_start, desired_w)
        } else if left_space >= desired_w {
            (cx - radius - 3 - desired_w, desired_w)
        } else if right_space >= left_space && right_space >= 14 {
            (right_start, right_space)
        } else if left_space >= 14 {
            (0, left_space)
        } else {
            return;
        };
        let max_chars = ((pill_w - 7).max(0) / 6) as usize;
        if max_chars == 0 {
            return;
        }
        let clipped_label: String = mark.label.chars().take(max_chars).collect();
        let actual_w = (clipped_label.chars().count() as i32 * 6 - 1 + 8).min(pill_w);
        let pill_x = if pill_x < cx && pill_x == 0 {
            (cx - radius - 3 - actual_w).max(0)
        } else {
            pill_x
        };
        let pill_y = (cy - pill_h / 2).clamp(0, (h - pill_h).max(0));
        let bg = [24, 24, 28, 228];
        for py in pill_y..(pill_y + pill_h).min(h) {
            for px in pill_x..(pill_x + actual_w).min(w) {
                let border = px == pill_x
                    || px == pill_x + actual_w - 1
                    || py == pill_y
                    || py == pill_y + pill_h - 1;
                blend_pixel(image, px, py, if border { fill } else { bg });
            }
        }
        draw_text_5x7(
            image,
            pill_x + 4,
            pill_y + 3,
            &clipped_label,
            [250, 250, 248, 255],
        );
    }
}

pub(super) fn render(
    frozen: &Frozen,
    edits: &Edits,
) -> Result<(crate::media::Attachment, egui::ColorImage), String> {
    let source = &frozen.pixels;
    let r = edits.crop;
    if r.w == 0
        || r.h == 0
        || r.x.checked_add(r.w).is_none_or(|x| x > source.width())
        || r.y.checked_add(r.h).is_none_or(|y| y > source.height())
        || edits.marks.len() > 32
    {
        return Err("Invalid screenshot crop.".into());
    }
    let mut painted = source.as_ref().clone();
    for mark in &edits.marks {
        let a = mark.from.map(|v| v as f32);
        let b = mark.to.map(|v| v as f32);
        if mark.from[0] >= source.width()
            || mark.to[0] >= source.width()
            || mark.from[1] >= source.height()
            || mark.to[1] >= source.height()
        {
            return Err("Invalid screenshot annotation.".into());
        }
        let rgba = mark.color.rgba();
        match mark.tool {
            Tool::Rectangle => {
                line(&mut painted, a, [b[0], a[1]], rgba);
                line(&mut painted, [b[0], a[1]], b, rgba);
                line(&mut painted, b, [a[0], b[1]], rgba);
                line(&mut painted, [a[0], b[1]], a, rgba);
            }
            Tool::Arrow => {
                line(&mut painted, a, b, rgba);
                let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
                let length = ((b[0] - a[0]).hypot(b[1] - a[1]) * 0.3).clamp(4.0, 20.0);
                for offset in [-0.5_f32, 0.5] {
                    let angle = angle + offset;
                    line(
                        &mut painted,
                        b,
                        [
                            (b[0] - length * angle.cos()).clamp(0.0, source.width() as f32 - 1.0),
                            (b[1] - length * angle.sin()).clamp(0.0, source.height() as f32 - 1.0),
                        ],
                        rgba,
                    );
                }
            }
            Tool::Highlight => {
                draw_highlight(&mut painted, mark.from, mark.to, rgba);
            }
            Tool::Callout => {
                draw_callout(&mut painted, mark);
            }
            Tool::Crop => return Err("Invalid screenshot annotation tool.".into()),
        }
    }
    let cropped = image::imageops::crop_imm(&painted, r.x, r.y, r.w, r.h).to_image();
    drop(painted);
    // Bound encoder output while it writes, not just after allocation.
    struct Bounded(std::io::Cursor<Vec<u8>>);
    impl std::io::Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.get_ref().len().saturating_add(bytes.len()) > transport::MAX_IMAGE_BYTES {
                return Err(std::io::Error::other("Screenshot PNG exceeds 5 MiB"));
            }
            std::io::Write::write(&mut self.0, bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded(std::io::Cursor::new(Vec::new()));
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(cropped.as_raw(), r.w, r.h, image::ExtendedColorType::Rgba8)
        .map_err(|_| "Cannot encode screenshot within 5 MiB.")?;
    let attachment = crate::media::Attachment::from_bytes(output.0.get_ref())?;
    let color =
        egui::ColorImage::from_rgba_unmultiplied([r.w as usize, r.h as usize], cropped.as_raw());
    Ok((attachment, color))
}
