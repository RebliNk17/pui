//! Selectable Markdown with tables, one consistent baseline and real link hit targets.
mod capture;
mod mermaid;
mod pr_capsule;
mod reply;
#[cfg(test)]
mod reply_tests;
mod table;
use crate::theme;
use eframe::egui::{self, Color32, FontId, RichText, TextFormat, Ui, text::LayoutJob};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Clone)]
pub struct FindHighlight {
    pub query: String,
    pub active_in_scope: Option<usize>,
    pub seen: Arc<AtomicUsize>,
    pub active_rect: Arc<Mutex<Option<egui::Rect>>>,
}

fn find_highlight_id() -> egui::Id {
    egui::Id::new("pui-markdown-find-highlight")
}

pub fn set_find_highlight(ctx: &egui::Context, highlight: Option<FindHighlight>) {
    ctx.data_mut(|d| {
        if let Some(h) = highlight {
            d.insert_temp(find_highlight_id(), h);
        } else {
            d.remove::<FindHighlight>(find_highlight_id());
        }
    });
}

pub fn find_case_insensitive_ranges(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if query.is_ascii() {
        let qlen = query.len();
        let mut i = 0;
        while i + qlen <= text.len() {
            if let Some(slice) = text.get(i..i + qlen)
                && slice.eq_ignore_ascii_case(query)
            {
                out.push(i..i + qlen);
                i += qlen;
                continue;
            }
            if let Some(ch) = text[i..].chars().next() {
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        return out;
    }
    let q_lower = query.to_lowercase();
    let mut lowered = String::with_capacity(text.len());
    let mut byte_map = Vec::with_capacity(text.len());
    for (orig_idx, ch) in text.char_indices() {
        for lc in ch.to_lowercase() {
            let start = lowered.len();
            lowered.push(lc);
            for _ in start..lowered.len() {
                byte_map.push(orig_idx);
            }
        }
    }
    byte_map.push(text.len());
    let mut pos = 0;
    while let Some(found) = lowered[pos..].find(&q_lower) {
        let l_start = pos + found;
        let l_end = l_start + q_lower.len();
        out.push(byte_map[l_start]..byte_map[l_end]);
        pos = l_end;
    }
    out
}

/// Apply active chat-find highlights to `job`, returning the byte offset of the active match if present.
pub fn highlight_job(ui: &Ui, job: &mut LayoutJob) -> Option<usize> {
    let state = ui
        .ctx()
        .data(|d| d.get_temp::<FindHighlight>(find_highlight_id()))?;
    let ranges = find_case_insensitive_ranges(&job.text, &state.query);
    if ranges.is_empty() {
        return None;
    }
    let dark = ui.ctx().style().visuals.dark_mode;
    let active_bg = Color32::from_rgb(234, 138, 30);
    let active_fg = Color32::WHITE;
    let other_bg = if dark {
        Color32::from_rgba_unmultiplied(234, 179, 8, 95)
    } else {
        Color32::from_rgba_unmultiplied(250, 204, 21, 145)
    };
    let other_fg = if dark {
        Color32::from_rgb(255, 240, 180)
    } else {
        Color32::BLACK
    };
    let mut active_byte = None;
    let tagged: Vec<(std::ops::Range<usize>, bool)> = ranges
        .into_iter()
        .map(|r| {
            let idx = state.seen.fetch_add(1, Ordering::Relaxed);
            let is_active = state.active_in_scope == Some(idx);
            if is_active {
                active_byte = Some(r.start);
            }
            (r, is_active)
        })
        .collect();
    let old_sections = std::mem::take(&mut job.sections);
    for section in old_sections {
        let s_start = section.byte_range.start;
        let s_end = section.byte_range.end;
        let mut cursor = s_start;
        for (r, is_active) in &tagged {
            if r.end <= cursor || r.start >= s_end {
                continue;
            }
            let o_start = r.start.max(cursor);
            let o_end = r.end.min(s_end);
            if o_start > cursor {
                let mut prefix = section.clone();
                prefix.byte_range = cursor..o_start;
                job.sections.push(prefix);
            }
            let mut matched = section.clone();
            matched.byte_range = o_start..o_end;
            matched.format.background = if *is_active { active_bg } else { other_bg };
            matched.format.color = if *is_active { active_fg } else { other_fg };
            job.sections.push(matched);
            cursor = o_end;
        }
        if cursor < s_end {
            let mut tail = section;
            tail.byte_range = cursor..s_end;
            job.sections.push(tail);
        }
    }
    active_byte
}

pub fn record_find_match_rect(
    ui: &Ui,
    galley: &egui::Galley,
    origin: egui::Pos2,
    byte_start: usize,
) {
    let Some(state) = ui
        .ctx()
        .data(|d| d.get_temp::<FindHighlight>(find_highlight_id()))
    else {
        return;
    };
    let char_idx = galley
        .job
        .text
        .get(..byte_start)
        .map_or(0, |s| s.chars().count());
    let local = galley.pos_from_cursor(egui::text::CCursor::new(char_idx));
    let rect = local.translate(origin.to_vec2());
    if let Ok(mut slot) = state.active_rect.lock() {
        *slot = Some(rect);
    }
}
use table::Table;
#[derive(Default)]
struct ParseMarkdown;
impl egui::cache::ComputerMut<&str, Arc<Vec<Event<'static>>>> for ParseMarkdown {
    fn compute(&mut self, source: &str) -> Arc<Vec<Event<'static>>> {
        Arc::new(
            Parser::new_ext(source, Options::ENABLE_TABLES | Options::ENABLE_GFM)
                .map(Event::into_static)
                .collect(),
        )
    }
}
type MarkdownCache = egui::cache::FrameCache<Arc<Vec<Event<'static>>>, ParseMarkdown>;
#[derive(Clone)]
struct Link {
    range: std::ops::Range<usize>,
    url: String,
    capsule: Option<pr_capsule::Capsule>,
}

fn scroll_heading_id() -> egui::Id {
    egui::Id::new("pui-markdown-scroll-heading")
}

/// Request that the next Markdown file render scroll to the `index`-th heading (0-based).
pub fn request_scroll_to_heading(ctx: &egui::Context, index: usize) {
    ctx.data_mut(|d| d.insert_temp(scroll_heading_id(), index));
}

/// Extracts `(level, title)` for headings in a Markdown document (ignoring fenced code blocks).
pub fn headings(source: &str) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=4).contains(&hashes) {
            let rest = &trimmed[hashes..];
            if let Some(title) = rest.strip_prefix(' ') {
                let title = title.trim().trim_end_matches('#').trim();
                if !title.is_empty() {
                    out.push((hashes as u8, title.to_owned()));
                }
            }
        }
    }
    out
}
/// Splits a local file link into `(path, optional_1_based_line)`.
/// Supports `path:42`, `path:42:10`, `path#L42`, `path#L42-L60`, and `path#42`.
pub fn split_file_line(value: &str) -> (&str, Option<usize>) {
    if let Some((base, frag)) = value.split_once('#') {
        let trimmed = frag
            .strip_prefix('L')
            .or_else(|| frag.strip_prefix('l'))
            .unwrap_or(frag);
        let digits = trimmed.split('-').next().unwrap_or("").trim();
        if let Ok(line) = digits.parse::<usize>()
            && line > 0
        {
            return (base, Some(line));
        }
    }
    if let Some((prefix, last)) = value.rsplit_once(':')
        && let Ok(num) = last.parse::<usize>()
        && num > 0
    {
        // Handle `path:line:col` as well as `path:line`.
        if let Some((path, line_str)) = prefix.rsplit_once(':')
            && let Ok(line) = line_str.parse::<usize>()
            && line > 0
        {
            return (path, Some(line));
        }
        return (prefix, Some(num));
    }
    (value, None)
}

fn known_bare_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "md"
            | "markdown"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "sh"
            | "zsh"
            | "bash"
            | "txt"
            | "csv"
            | "sql"
            | "xml"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "hpp"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "rb"
            | "php"
            | "lock"
    )
}

fn local_file(value: &str) -> bool {
    if value.is_empty()
        || value.chars().any(char::is_whitespace)
        || value.contains("://")
        || value.starts_with('#')
    {
        return false;
    }
    let (base, _) = split_file_line(value);
    if base.is_empty() || base.contains(':') {
        return false;
    }
    let Some(ext) = std::path::Path::new(base)
        .extension()
        .and_then(|e| e.to_str())
    else {
        return false;
    };
    if base.starts_with('/') || base.starts_with("./") || base.starts_with("~/") {
        return !ext.is_empty()
            && ext.len() <= 12
            && ext.chars().all(|c| c.is_ascii_alphanumeric());
    }
    if base.contains('/') {
        return !base.starts_with("http")
            && !ext.is_empty()
            && ext.len() <= 12
            && ext.chars().all(|c| c.is_ascii_alphanumeric());
    }
    known_bare_extension(ext)
}

pub fn parse_terminal_link(url: &str) -> Option<&str> {
    let id = url.strip_prefix("#terminal/")?;
    (!id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then_some(id)
}

pub fn parse_agent_link(url: &str) -> Option<&str> {
    let id = url.strip_prefix("#agent/")?;
    (!id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then_some(id)
}

fn safe_url(url: &str) -> bool {
    url.starts_with("https://")
        || url.starts_with("http://")
        || url.starts_with("mailto:")
        || url.starts_with("file://")
        || parse_terminal_link(url).is_some()
        || parse_agent_link(url).is_some()
        || local_file(url)
        || {
            let (base, _) = split_file_line(url);
            !base.contains(':')
                && !base.starts_with('#')
                && std::path::Path::new(base).extension().is_some()
        }
}

pub fn show_file(ui: &mut Ui, source: &str, path: &std::path::Path) {
    let id = egui::Id::new("markdown-file-base");
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, path.parent().unwrap_or(path).to_path_buf()));
    capture::scope(
        ui,
        ("markdown-file", path),
        format!("Markdown preview {}", path.display()),
        |ui| show(ui, source),
    );
    ui.ctx()
        .data_mut(|data| data.remove::<std::path::PathBuf>(id));
}

pub struct InlineMedia<'a> {
    pub gallery: &'a mut crate::media::Gallery,
    pub base: Option<&'a std::path::Path>,
}

pub fn resolve_local_image(
    dest_url: &str,
    base: Option<&std::path::Path>,
) -> Option<crate::media::Attachment> {
    let trimmed = dest_url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let path = if trimmed.starts_with("file://") {
        url::Url::parse(trimmed).ok()?.to_file_path().ok()?
    } else if trimmed.contains("://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("javascript:")
        || trimmed.starts_with("mailto:")
    {
        return None;
    } else {
        let resolve_candidate = |raw: &str| -> Option<std::path::PathBuf> {
            if let Some(rest) = raw.strip_prefix("~/") {
                Some(dirs::home_dir()?.join(rest))
            } else {
                let candidate = std::path::Path::new(raw);
                if candidate.is_absolute() {
                    Some(candidate.to_path_buf())
                } else {
                    Some(base?.join(raw.strip_prefix("./").unwrap_or(raw)))
                }
            }
        };
        // `@types/x.png` may be a real folder name; otherwise `@` is a mention prefix.
        let literal = resolve_candidate(trimmed);
        match trimmed.strip_prefix('@') {
            Some(stripped) if !literal.as_ref().is_some_and(|p| p.exists()) => {
                resolve_candidate(stripped)?
            }
            _ => literal?,
        }
    };
    crate::media::Attachment::from_local_image(path)
}

#[cfg(test)]
pub fn show_reply(ui: &mut Ui, source: &str, identity: impl std::hash::Hash) {
    show_reply_with_media(ui, source, identity, None);
}

pub fn show_reply_with_media(
    ui: &mut Ui,
    source: &str,
    identity: impl std::hash::Hash,
    mut media: Option<InlineMedia<'_>>,
) {
    capture::scope(
        ui,
        ("assistant-reply", identity),
        "Assistant reply".into(),
        |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let events = ui
                .ctx()
                .memory_mut(|m| m.caches.cache::<MarkdownCache>().get(source));
            show_events_with_media(ui, &events, true, None, media.as_mut());
        },
    );
}
fn flush(ui: &mut Ui, job: &mut LayoutJob, links: &mut Vec<Link>) {
    if job.text.is_empty() {
        return;
    }
    job.wrap.max_width = ui.available_width();
    job.align_baseline = true;
    let active = highlight_job(ui, job);
    let mut galley = pr_capsule::layout(ui, std::mem::take(job), links);
    theme::text_direction::align(&mut galley, ui.available_width());
    show_galley_with_find(ui, galley, links, active);
    links.clear();
}
fn show_galley(ui: &mut Ui, galley: Arc<egui::Galley>, links: &[Link]) {
    show_galley_with_find(ui, galley, links, None);
}
/// Paint Claude-style rounded `.cds-inline-code` pills behind inline monospace runs
/// whose `TextFormat.background` was left transparent (chat reply mode).
fn paint_inline_code_pills(ui: &Ui, galley: &egui::Galley, origin: egui::Pos2) -> Vec<egui::Shape> {
    let colors = crate::theme::palette(ui.ctx());
    let fill = colors.inline_code_bg;
    let border = colors.inline_code_text.gamma_multiply(0.24);
    let stroke = egui::Stroke::new(0.75, border);
    let mut shapes = Vec::new();

    let mut byte = 0usize;
    for row in &galley.rows {
        let row_rect = row.rect();
        let pill_h = (row_rect.height() - 3.5).clamp(15.0, 22.0);
        let top = origin.y + row_rect.center().y - pill_h * 0.5;
        let bottom = top + pill_h;
        let mut run_min_x: Option<f32> = None;
        let mut run_max_x: f32 = 0.0;

        let flush_run = |min_x: &mut Option<f32>, max_x: f32, out: &mut Vec<egui::Shape>| {
            if let Some(left_local) = min_x.take() {
                let rect = egui::Rect::from_min_max(
                    egui::pos2(origin.x + left_local - 2.0, top),
                    egui::pos2(origin.x + max_x + 2.0, bottom),
                );
                if rect.width() > 3.0 {
                    out.push(egui::Shape::rect_filled(rect, 4, fill));
                    out.push(egui::Shape::rect_stroke(
                        rect,
                        4,
                        stroke,
                        egui::StrokeKind::Inside,
                    ));
                }
            }
        };

        for glyph in &row.glyphs {
            let sec = galley
                .job
                .sections
                .iter()
                .find(|s| s.byte_range.contains(&byte));
            let is_pill_code = sec.is_some_and(|s| {
                s.format.font_id.family == egui::FontFamily::Monospace
                    && s.format.background == Color32::TRANSPARENT
            });
            if is_pill_code {
                let g_rect = glyph.logical_rect();
                let gx0 = row.pos.x + g_rect.min.x;
                let gx1 = row.pos.x + g_rect.max.x;
                match &mut run_min_x {
                    Some(min_x) => {
                        *min_x = min_x.min(gx0);
                        run_max_x = run_max_x.max(gx1);
                    }
                    None => {
                        run_min_x = Some(gx0);
                        run_max_x = gx1;
                    }
                }
            } else {
                flush_run(&mut run_min_x, run_max_x, &mut shapes);
            }
            byte += glyph.chr.len_utf8();
        }
        flush_run(&mut run_min_x, run_max_x, &mut shapes);
        if row.ends_with_newline {
            byte += 1;
        }
    }
    shapes
}

fn show_galley_with_find(
    ui: &mut Ui,
    galley: Arc<egui::Galley>,
    links: &[Link],
    active_byte: Option<usize>,
) {
    let pill_slot = ui.painter().add(egui::Shape::Noop);
    let response = ui.add(egui::Label::new(galley.clone()).wrap().selectable(true));
    capture::offer(ui, &response, &galley.job.text);
    let origin = match galley.job.halign {
        egui::Align::Min => response.rect.left_top(),
        egui::Align::Center => response.rect.center_top(),
        egui::Align::Max => response.rect.right_top(),
    };
    let pills = paint_inline_code_pills(ui, &galley, origin);
    if !pills.is_empty() {
        ui.painter().set(pill_slot, egui::Shape::Vec(pills));
    }
    if let Some(byte_start) = active_byte {
        record_find_match_rect(ui, &galley, origin, byte_start);
    }
    pr_capsule::paint(ui, &galley, origin, links, response.hover_pos());
    if let Some(pos) = response.hover_pos() {
        let cursor = galley.cursor_from_pos(pos - origin);
        let byte = galley
            .job
            .text
            .char_indices()
            .nth(cursor.index)
            .map(|(i, _)| i)
            .unwrap_or(galley.job.text.len());
        if let Some(link) = links
            .iter()
            .find(|l| l.range.contains(&byte) && safe_url(&l.url))
        {
            response
                .clone()
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(pr_capsule::tooltip(link).unwrap_or_else(|| {
                    if let Some(tab_id) = parse_terminal_link(&link.url) {
                        format!("Open Terminal tab {tab_id}")
                    } else if let Some(agent_id) = parse_agent_link(&link.url) {
                        format!("Open session {agent_id}")
                    } else {
                        format!(
                            "{}{}",
                            link.url,
                            crate::pulls::inline(ui.ctx(), &link.url).unwrap_or_default()
                        )
                    }
                }));
            if response.clicked() {
                let mut target = link.url.clone();
                if parse_terminal_link(&target).is_none()
                    && parse_agent_link(&target).is_none()
                    && !target.contains(':')
                {
                    let base = ui.ctx().data(|data| {
                        data.get_temp::<std::path::PathBuf>(egui::Id::new("markdown-file-base"))
                    });
                    if let Some(base) = base {
                        target = url::Url::from_file_path(base.join(&target))
                            .map(|url| url.to_string())
                            .unwrap_or(target);
                    }
                }
                ui.ctx().open_url(egui::OpenUrl::new_tab(target));
            }
        }
    }
}
fn heading_metrics(level: Option<pulldown_cmark::HeadingLevel>) -> (f32, f32, f32, f32) {
    use pulldown_cmark::HeadingLevel::*;
    match level {
        Some(H1) => (19.5, 26.0, 11.0, 6.0),
        Some(H2) => (17.0, 22.0, 10.0, 5.0),
        Some(H3) => (15.0, 22.0, 8.0, 4.0),
        Some(H4 | H5 | H6) => (14.0, 21.0, 6.0, 3.0),
        None => (14.0, 22.0, 0.0, 0.0),
    }
}

fn format(
    ctx: &egui::Context,
    bold: bool,
    italic: bool,
    heading: bool,
    code: bool,
    link: bool,
) -> TextFormat {
    format_with_heading(
        ctx,
        bold,
        italic,
        heading.then_some(pulldown_cmark::HeadingLevel::H2),
        code,
        link,
    )
}

fn format_with_heading(
    ctx: &egui::Context,
    bold: bool,
    italic: bool,
    heading_level: Option<pulldown_cmark::HeadingLevel>,
    code: bool,
    link: bool,
) -> TextFormat {
    let colors = crate::theme::palette(ctx);
    // Inline code shares the surrounding text's size; a smaller monospace font
    // has a shorter ascent and looks raised even with the same line height.
    let (size, leading, _, _) = heading_metrics(heading_level);
    TextFormat {
        font_id: if code {
            FontId::monospace(size)
        } else {
            FontId::new(
                size,
                if bold || heading_level.is_some() {
                    egui::FontFamily::Name("body-bold".into())
                } else {
                    egui::FontFamily::Proportional
                },
            )
        },
        color: if link {
            colors.accent
        } else if code {
            colors.inline_code_text
        } else {
            colors.text
        },
        background: if code {
            colors.inline_code_bg
        } else {
            Color32::TRANSPARENT
        },
        italics: italic,
        line_height: Some(leading),
        valign: egui::Align::Center,
        ..Default::default()
    }
}

fn is_code_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "let"
            | "mut"
            | "pub"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "where"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "loop"
            | "in"
            | "return"
            | "break"
            | "continue"
            | "async"
            | "await"
            | "move"
            | "use"
            | "mod"
            | "crate"
            | "super"
            | "self"
            | "Self"
            | "const"
            | "static"
            | "type"
            | "unsafe"
            | "as"
            | "ref"
            | "dyn"
            | "function"
            | "var"
            | "class"
            | "interface"
            | "extends"
            | "implements"
            | "import"
            | "export"
            | "from"
            | "default"
            | "new"
            | "try"
            | "catch"
            | "finally"
            | "throw"
            | "typeof"
            | "instanceof"
            | "void"
            | "yield"
            | "def"
            | "lambda"
            | "with"
            | "pass"
            | "raise"
            | "except"
            | "elif"
            | "None"
            | "True"
            | "False"
            | "true"
            | "false"
            | "null"
            | "undefined"
            | "then"
            | "fi"
            | "do"
            | "done"
            | "case"
            | "esac"
            | "local"
    )
}

fn highlight_code_block(
    text: &str,
    language: &str,
    colors: &crate::theme::Palette,
    default_fg: Color32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let font = FontId::monospace(12.5);
    let lang = language
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_diff = matches!(lang.as_str(), "diff" | "patch");
    let hash_comments = matches!(
        lang.as_str(),
        "sh" | "bash" | "zsh" | "shell" | "py" | "python" | "toml" | "yaml" | "yml" | "rb" | ""
    );

    let push_span = |job: &mut LayoutJob, slice: &str, color: Color32, italics: bool| {
        if slice.is_empty() {
            return;
        }
        job.append(
            slice,
            0.0,
            TextFormat {
                font_id: font.clone(),
                color,
                italics,
                line_height: Some(19.0),
                ..Default::default()
            },
        );
    };

    let lines: Vec<&str> = text.split('\n').collect();
    for (line_idx, line) in lines.iter().enumerate() {
        if line_idx > 0 {
            push_span(&mut job, "\n", default_fg, false);
        }
        if is_diff {
            let color = if line.starts_with('+') && !line.starts_with("+++") {
                colors.green
            } else if line.starts_with('-') && !line.starts_with("---") {
                colors.red
            } else if line.starts_with("@@") {
                colors.blue
            } else {
                default_fg
            };
            push_span(&mut job, line, color, false);
            continue;
        }

        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = 0usize;
        while i < len {
            // Line comments (`//` or `#` at start / after whitespace).
            if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                push_span(&mut job, &line[i..], colors.dim, true);
                break;
            }
            if hash_comments && bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
                push_span(&mut job, &line[i..], colors.dim, true);
                break;
            }
            // String literals (`"..."`, `'...'`, `` `...` ``).
            if matches!(bytes[i], b'"' | b'\'' | b'`') {
                let quote = bytes[i];
                let start = i;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                push_span(&mut job, &line[start..i], colors.green, false);
                continue;
            }
            // CLI flags (`--flag`, `-f`) after start or whitespace.
            if bytes[i] == b'-'
                && (i == 0 || bytes[i - 1].is_ascii_whitespace())
                && i + 1 < len
                && (bytes[i + 1] == b'-' || bytes[i + 1].is_ascii_alphabetic())
            {
                let start = i;
                i += 1;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_'))
                {
                    i += 1;
                }
                push_span(&mut job, &line[start..i], colors.amber, false);
                continue;
            }
            // Numbers.
            if bytes[i].is_ascii_digit()
                && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
            {
                let start = i;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_'))
                {
                    i += 1;
                }
                push_span(&mut job, &line[start..i], colors.amber, false);
                continue;
            }
            // Identifiers / keywords / PascalCase types.
            if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                let start = i;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &line[start..i];
                let color = if is_code_keyword(word) {
                    colors.accent
                } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    && word.chars().any(|c| c.is_ascii_lowercase())
                {
                    colors.blue
                } else {
                    default_fg
                };
                push_span(&mut job, word, color, false);
                continue;
            }
            // Advance one UTF-8 char for operators/punctuation/non-ASCII.
            let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
            push_span(&mut job, &line[i..i + ch_len], default_fg, false);
            i += ch_len;
        }
    }
    job
}

fn terminal_command_id() -> egui::Id {
    egui::Id::new("pui-markdown-run-in-terminal")
}

fn has_heredoc(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'<' {
            if i + 2 < bytes.len() && bytes[i + 2] == b'<' {
                i += 3;
                continue;
            }
            return true;
        }
        i += 1;
    }
    false
}

/// Single-line shell commands from assistant replies get a one-click Run action.
pub fn is_runnable_shell_block(lang: &str, code: &str) -> Option<String> {
    let token = lang.split_whitespace().next().unwrap_or("");
    if !matches!(
        token.to_ascii_lowercase().as_str(),
        "bash" | "sh" | "zsh" | "shell"
    ) {
        return None;
    }
    let mut non_empty = code.lines().filter(|line| !line.trim().is_empty());
    let line = non_empty.next()?;
    if non_empty.next().is_some() {
        return None;
    }
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 2000
        || trimmed.starts_with("$ ")
        || trimmed == "$"
        || trimmed.starts_with('#')
        || trimmed.ends_with('\\')
        || has_heredoc(trimmed)
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn request_terminal_command(ctx: &egui::Context, command: String) {
    ctx.data_mut(|d| d.insert_temp(terminal_command_id(), command));
    ctx.request_repaint();
}

/// The app takes at most one pending Run request per frame.
pub fn take_terminal_command(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(terminal_command_id()))
}

pub fn show(ui: &mut Ui, source: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        show_inner(ui, source);
    });
}

fn show_inner(ui: &mut Ui, source: &str) {
    let events = ui
        .ctx()
        .memory_mut(|m| m.caches.cache::<MarkdownCache>().get(source));
    show_events(ui, &events, false, None);
}

fn show_events(ui: &mut Ui, events: &[Event<'static>], reply: bool, item: Option<reply::Item>) {
    show_events_with_media(ui, events, reply, item, None);
}

fn show_events_with_media(
    ui: &mut Ui,
    events: &[Event<'static>],
    reply: bool,
    mut item: Option<reply::Item>,
    mut media: Option<&mut InlineMedia<'_>>,
) {
    let colors = crate::theme::palette(ui.ctx());
    let photo_collection: Vec<crate::media::Attachment> = if let Some(media) = media.as_deref() {
        let mut photos = Vec::new();
        for event in events {
            if let Event::Start(Tag::Image { dest_url, .. }) = event
                && let Some(attachment) = resolve_local_image(dest_url, media.base)
                && !photos
                    .iter()
                    .any(|p: &crate::media::Attachment| p.key == attachment.key)
            {
                photos.push(attachment);
            }
        }
        photos
    } else {
        Vec::new()
    };
    let text_format = |ctx: &egui::Context,
                       bold,
                       italic,
                       heading_level: Option<pulldown_cmark::HeadingLevel>,
                       code,
                       link| {
        let mut format = format_with_heading(ctx, bold, italic, heading_level, code, link);
        if reply {
            let dark = ctx.style().visuals.dark_mode;
            if heading_level.is_none() {
                format.line_height = Some(21.0);
            }
            if code {
                if !link {
                    format.color = crate::theme::palette(ctx).inline_code_text;
                }
                format.background = Color32::TRANSPARENT;
            } else if !link {
                if bold || heading_level.is_some() {
                    format.color = if dark {
                        Color32::from_rgb(247, 247, 250)
                    } else {
                        Color32::from_rgb(18, 18, 17)
                    };
                } else {
                    format.color = crate::theme::palette(ctx).text.gamma_multiply(if dark {
                        0.87
                    } else {
                        0.93
                    });
                }
            }
        }
        format
    };
    let top_level = item.is_none();
    let mut flush = |ui: &mut Ui, job: &mut LayoutJob, links: &mut Vec<Link>| {
        if let Some(item) = &mut item {
            item.flush(ui, job, links);
        } else {
            flush(ui, job, links);
        }
    };
    let mut job = LayoutJob::default();
    let mut links = Vec::new();
    let (mut bold, mut italic) = (false, false);
    let mut heading: Option<pulldown_cmark::HeadingLevel> = None;
    let mut has_emitted_block = false;
    let mut link: Option<String> = None;
    let mut capsule_link = false;
    let mut image_dest: Option<(String, String)> = None;
    let mut code = false;
    let mut code_text = String::new();
    let mut language = String::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut in_item = false;
    let mut table: Option<Table> = None;
    let mut table_header = false;
    let mut heading_index = 0usize;
    let mut event_index = 0;
    while event_index < events.len() {
        let event = events[event_index].clone();
        event_index += 1;
        if reply && matches!(event, Event::Start(Tag::List(_))) {
            flush(ui, &mut job, &mut links);
            let start = event_index - 1;
            let mut depth = 1;
            while event_index < events.len() {
                match events[event_index] {
                    Event::Start(Tag::List(_)) => depth += 1,
                    Event::End(TagEnd::List(_)) => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                event_index += 1;
            }
            reply::list(ui, &events[start..event_index], top_level);
            has_emitted_block = true;
            if top_level {
                ui.add_space(4.0);
            }
            event_index = (event_index + 1).min(events.len());
            continue;
        }
        if let Event::Start(Tag::BlockQuote(kind_opt)) = event {
            flush(ui, &mut job, &mut links);
            let start = event_index;
            let mut depth = 1;
            while event_index < events.len() {
                match &events[event_index] {
                    Event::Start(Tag::BlockQuote(_)) => depth += 1,
                    Event::End(TagEnd::BlockQuote(_)) => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                event_index += 1;
            }
            let body = &events[start..event_index];
            if let Some(kind) = kind_opt {
                alert(ui, kind, body);
            } else {
                blockquote(ui, body, reply);
            }
            has_emitted_block = true;
            event_index = (event_index + 1).min(events.len());
            continue;
        }
        match event {
            Event::Start(Tag::Table(alignments)) => {
                flush(ui, &mut job, &mut links);
                table = Some(Table::new(alignments));
            }
            Event::Start(Tag::TableHead) => table_header = true,
            Event::End(TagEnd::TableHead) => table_header = false,
            Event::Start(Tag::TableRow) => {
                if let Some(table) = &mut table {
                    table.start_row();
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(table) = &mut table {
                    table.push_cell(std::mem::take(&mut job), std::mem::take(&mut links));
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some(table) = table.take() {
                    table.show(ui);
                    has_emitted_block = true;
                    ui.add_space(8.0);
                }
            }
            Event::Start(Tag::Strong) => bold = true,
            Event::End(TagEnd::Strong) => bold = false,
            Event::Start(Tag::Emphasis) => italic = true,
            Event::End(TagEnd::Emphasis) => italic = false,
            Event::Start(Tag::Heading { level, .. }) => {
                flush(ui, &mut job, &mut links);
                let (_, _, space_before, _) = heading_metrics(Some(level));
                if has_emitted_block && top_level {
                    ui.add_space(space_before);
                }
                let target: Option<usize> = ui.ctx().data(|d| d.get_temp(scroll_heading_id()));
                if target == Some(heading_index) {
                    ui.scroll_to_cursor(Some(egui::Align::TOP));
                    ui.ctx()
                        .data_mut(|d| d.remove_temp::<usize>(scroll_heading_id()));
                }
                heading_index += 1;
                heading = Some(level);
            }
            Event::End(TagEnd::Heading(level)) => {
                flush(ui, &mut job, &mut links);
                let (_, _, _, space_after) = heading_metrics(Some(level));
                heading = None;
                has_emitted_block = true;
                ui.add_space(space_after);
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                capsule_link = false;
                if let Some(capsule) = pr_capsule::Capsule::new(ui, &dest_url).or_else(|| {
                    crate::jira::parse_url(&dest_url)
                        .and_then(|_| pr_capsule::Capsule::new_jira(ui, &dest_url))
                }) {
                    capsule.append(
                        &mut job,
                        &mut links,
                        text_format(ui.ctx(), bold, italic, heading, false, true),
                    );
                    capsule_link = true;
                }
                link = Some(dest_url.into_string());
            }
            Event::End(TagEnd::Link) => {
                link = None;
                capsule_link = false;
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                image_dest = Some((dest_url.into_string(), String::new()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((dest, alt)) = image_dest.take() {
                    let rendered = if let Some(media) = media.as_deref_mut()
                        && let Some(attachment) = resolve_local_image(&dest, media.base)
                    {
                        flush(ui, &mut job, &mut links);
                        let index = photo_collection
                            .iter()
                            .position(|p| p.key == attachment.key)
                            .unwrap_or(0);
                        media.gallery.inline_photo(
                            ui,
                            &attachment,
                            &photo_collection,
                            index,
                            (!alt.trim().is_empty()).then_some(alt.trim()),
                        );
                        true
                    } else {
                        false
                    };
                    if !rendered {
                        let label = if alt.trim().is_empty() {
                            dest.as_str()
                        } else {
                            alt.trim()
                        };
                        let start = job.text.len();
                        let clickable = safe_url(&dest);
                        job.append(
                            label,
                            0.0,
                            text_format(ui.ctx(), bold, italic, heading, false, clickable),
                        );
                        if clickable {
                            links.push(Link {
                                range: start..job.text.len(),
                                url: dest,
                                capsule: None,
                            });
                        }
                    }
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(ui, &mut job, &mut links);
                code = true;
                language = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(l) => l.to_string(),
                    _ => String::new(),
                };
            }
            Event::End(TagEnd::CodeBlock) => {
                let is_mermaid = language.eq_ignore_ascii_case("mermaid");
                let mermaid_src_id = ui.make_persistent_id(("mermaid-src", event_index));
                let mut show_mermaid_source = is_mermaid
                    && ui
                        .ctx()
                        .data(|d| d.get_temp::<bool>(mermaid_src_id))
                        .unwrap_or(false);
                if has_emitted_block && top_level {
                    ui.add_space(2.0);
                }
                let block_width = ui.available_width().max(120.0);
                let dark = ui.ctx().style().visuals.dark_mode;
                let block_bg = if reply {
                    if dark {
                        Color32::from_rgb(20, 20, 19)
                    } else {
                        Color32::from_rgb(244, 243, 239)
                    }
                } else {
                    colors.code_bg
                };
                let block_fg = if reply { colors.text } else { colors.code_text };
                let header_bg = if dark {
                    Color32::from_white_alpha(7)
                } else {
                    Color32::from_black_alpha(7)
                };
                egui::Frame::new()
                    .fill(block_bg)
                    .stroke(egui::Stroke::new(1.0, colors.border))
                    .corner_radius(10)
                    .inner_margin(0)
                    .show(ui, |ui| {
                        let inner_w = (block_width - 2.0).max(100.0);
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        egui::Frame::new()
                            .fill(header_bg)
                            .corner_radius(egui::CornerRadius {
                                nw: 9,
                                ne: 9,
                                sw: 0,
                                se: 0,
                            })
                            .inner_margin(egui::Margin::symmetric(12, 4))
                            .show(ui, |ui| {
                                ui.set_width((inner_w - 24.0).max(80.0));
                                ui.horizontal(|ui| {
                                    let lang_label =
                                        language.split_whitespace().next().unwrap_or("");
                                    ui.label(
                                        RichText::new(if lang_label.is_empty() {
                                            "code"
                                        } else {
                                            lang_label
                                        })
                                        .font(FontId::monospace(11.0))
                                        .color(
                                            if lang_label.is_empty() {
                                                colors.muted
                                            } else {
                                                colors.inline_code_text
                                            },
                                        ),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if crate::icons::button(
                                                ui,
                                                crate::icons::Icon::Copy,
                                                "Copy code",
                                            )
                                            .clicked()
                                            {
                                                ui.ctx().copy_text(code_text.clone());
                                            }
                                            if reply
                                                && let Some(command) =
                                                    is_runnable_shell_block(&language, &code_text)
                                            {
                                                let run_btn = crate::icons::button(
                                                    ui,
                                                    crate::icons::Icon::Play,
                                                    "Run in Terminal",
                                                );
                                                #[cfg(test)]
                                                ui.ctx().data_mut(|d| {
                                                    let mut rects = d
                                                        .get_temp::<Vec<(String, egui::Rect)>>(
                                                            egui::Id::new("markdown-run-buttons"),
                                                        )
                                                        .unwrap_or_default();
                                                    rects.push((command.clone(), run_btn.rect));
                                                    d.insert_temp(
                                                        egui::Id::new("markdown-run-buttons"),
                                                        rects,
                                                    );
                                                });
                                                if run_btn.clicked() {
                                                    request_terminal_command(ui.ctx(), command);
                                                }
                                            }
                                            if is_mermaid {
                                                let toggle_label = if show_mermaid_source {
                                                    "Diagram"
                                                } else {
                                                    "Source"
                                                };
                                                if ui
                                                    .add(
                                                        egui::Button::new(theme::small(
                                                            ui,
                                                            toggle_label,
                                                        ))
                                                        .frame(false),
                                                    )
                                                    .clicked()
                                                {
                                                    show_mermaid_source = !show_mermaid_source;
                                                    ui.ctx().data_mut(|d| {
                                                        d.insert_temp(
                                                            mermaid_src_id,
                                                            show_mermaid_source,
                                                        );
                                                    });
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                        let div_y = ui.cursor().top();
                        let left = ui.min_rect().left();
                        ui.painter().line_segment(
                            [egui::pos2(left, div_y), egui::pos2(left + inner_w, div_y)],
                            egui::Stroke::new(1.0, colors.border.gamma_multiply(0.75)),
                        );
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width((inner_w - 28.0).max(80.0));
                                let rendered_diagram = is_mermaid
                                    && !show_mermaid_source
                                    && mermaid::show(ui, &code_text);
                                if !rendered_diagram {
                                    egui::ScrollArea::horizontal()
                                        .id_salt(ui.next_auto_id())
                                        .show(ui, |ui| {
                                            let text = code_text.trim_end();
                                            let code_job = highlight_code_block(
                                                text, &language, colors, block_fg,
                                            );
                                            let response =
                                                ui.add(egui::Label::new(code_job).selectable(true));
                                            capture::offer(ui, &response, text);
                                        });
                                }
                            });
                    });
                code_text.clear();
                code = false;
                has_emitted_block = true;
                ui.add_space(8.0);
            }
            Event::Start(Tag::List(start)) => {
                flush(ui, &mut job, &mut links);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                in_item = false;
                ui.add_space(4.0);
            }
            Event::Start(Tag::Item) => {
                flush(ui, &mut job, &mut links);
                in_item = true;
                let marker = if let Some(Some(number)) = lists.last_mut() {
                    let s = format!("{number}. ");
                    *number += 1;
                    s
                } else {
                    "•  ".into()
                };
                job.append(
                    &marker,
                    0.0,
                    text_format(ui.ctx(), false, false, None, false, false),
                );
            }
            Event::End(TagEnd::Item) => {
                flush(ui, &mut job, &mut links);
                in_item = false;
                has_emitted_block = true;
            }
            Event::End(TagEnd::Paragraph) => {
                if !in_item {
                    flush(ui, &mut job, &mut links);
                    has_emitted_block = true;
                    ui.add_space(if top_level { 5.5 } else { 4.0 });
                }
            }
            Event::Text(text) if image_dest.is_some() => {
                if let Some((_, alt)) = &mut image_dest {
                    alt.push_str(&text);
                }
            }
            Event::Code(text) if image_dest.is_some() => {
                if let Some((_, alt)) = &mut image_dest {
                    alt.push_str(&text);
                }
            }
            Event::Text(text) if code => code_text.push_str(&text),
            Event::Text(_) | Event::Code(_) if capsule_link => {}
            Event::Code(text) => {
                if link.is_none()
                    && crate::jira::parse_key(text.trim()).is_some()
                    && let Some(capsule) = pr_capsule::Capsule::new_jira(ui, text.trim())
                {
                    capsule.append(
                        &mut job,
                        &mut links,
                        text_format(ui.ctx(), false, false, heading, false, false),
                    );
                    continue;
                }
                let start = job.text.len();
                let is_styled_link = if reply {
                    link.is_some()
                } else {
                    link.is_some() || local_file(&text)
                };
                job.append(
                    &text,
                    0.0,
                    text_format(ui.ctx(), false, false, heading, true, is_styled_link),
                );
                if let Some(url) = link
                    .as_deref()
                    .or_else(|| local_file(&text).then_some(text.as_ref()))
                {
                    links.push(Link {
                        range: start..job.text.len(),
                        url: url.into(),
                        capsule: None,
                    });
                }
            }
            Event::Text(text) => {
                if link.is_none()
                    && pr_capsule::append_bare(
                        ui,
                        &mut job,
                        &mut links,
                        &text,
                        text_format(
                            ui.ctx(),
                            bold || table_header,
                            italic,
                            heading,
                            false,
                            false,
                        ),
                    )
                {
                    continue;
                }
                let start = job.text.len();
                job.append(
                    &text,
                    0.0,
                    text_format(
                        ui.ctx(),
                        bold || table_header,
                        italic,
                        heading,
                        false,
                        link.is_some(),
                    ),
                );
                if let Some(url) = &link {
                    links.push(Link {
                        range: start..job.text.len(),
                        url: url.clone(),
                        capsule: None,
                    });
                } else {
                    for (offset, word) in
                        text.split_inclusive(char::is_whitespace)
                            .scan(0, |offset, word| {
                                let o = *offset;
                                *offset += word.len();
                                Some((o, word))
                            })
                    {
                        let url = word.trim().trim_end_matches(['.', ',', ')', ']', ';']);
                        if url.starts_with("https://")
                            || url.starts_with("http://")
                            || url.starts_with("mailto:")
                            || local_file(url)
                        {
                            links.push(Link {
                                range: start + offset..start + offset + url.len(),
                                url: url.into(),
                                capsule: None,
                            });
                        }
                    }
                }
            }
            Event::SoftBreak => job.append(
                " ",
                0.0,
                text_format(ui.ctx(), bold, italic, heading, false, link.is_some()),
            ),
            Event::HardBreak => job.append(
                "\n",
                0.0,
                text_format(ui.ctx(), bold, italic, heading, false, link.is_some()),
            ),
            Event::Rule => {
                flush(ui, &mut job, &mut links);
                ui.add_space(6.0);
                let y = ui.cursor().top();
                let left = ui.min_rect().left();
                let w = ui.available_width();
                ui.painter().line_segment(
                    [egui::pos2(left, y), egui::pos2(left + w, y)],
                    egui::Stroke::new(1.0, colors.border.gamma_multiply(0.75)),
                );
                ui.add_space(8.0);
                has_emitted_block = true;
            }
            _ => {}
        }
    }
    flush(ui, &mut job, &mut links);
    table::show_expanded_modal(ui.ctx());
}

fn blockquote(ui: &mut Ui, events: &[Event<'static>], reply: bool) {
    let colors = theme::palette(ui.ctx());
    let response = egui::Frame::new()
        .fill(colors.surface.gamma_multiply(0.45))
        .corner_radius(egui::CornerRadius {
            nw: 3,
            sw: 3,
            ne: 7,
            se: 7,
        })
        .inner_margin(egui::Margin {
            left: 14,
            right: 12,
            top: 7,
            bottom: 5,
        })
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 2.0).max(0.0));
            show_events(ui, events, reply, None);
        });
    let rect = response.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_size(rect.left_top(), egui::vec2(3.0, rect.height())),
        2,
        colors.accent.gamma_multiply(0.65),
    );
    ui.add_space(6.0);
}

fn alert(ui: &mut Ui, kind: pulldown_cmark::BlockQuoteKind, events: &[Event<'static>]) {
    use pulldown_cmark::BlockQuoteKind;
    let colors = theme::palette(ui.ctx());
    let (title, tint) = match kind {
        BlockQuoteKind::Note => ("Note", colors.blue),
        BlockQuoteKind::Tip => ("Tip", colors.green),
        BlockQuoteKind::Important => ("Important", colors.accent),
        BlockQuoteKind::Warning => ("Warning", colors.amber),
        BlockQuoteKind::Caution => ("Caution", colors.red),
    };
    egui::Frame::new()
        .fill(tint.gamma_multiply(0.08))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 2.0).max(0.0));
            ui.label(RichText::new(title).size(12.0).strong().color(tint));
            let mut job = LayoutJob::default();
            let mut links = Vec::new();
            let (mut bold, mut italic) = (false, false);
            let mut link = None;
            for event in events {
                match event {
                    Event::Start(Tag::Strong) => bold = true,
                    Event::End(TagEnd::Strong) => bold = false,
                    Event::Start(Tag::Emphasis) => italic = true,
                    Event::End(TagEnd::Emphasis) => italic = false,
                    Event::Start(Tag::Link { dest_url, .. }) => link = Some(dest_url.to_string()),
                    Event::End(TagEnd::Link) => link = None,
                    Event::Text(text) | Event::Code(text) => {
                        let start = job.text.len();
                        job.append(
                            text,
                            0.0,
                            format(
                                ui.ctx(),
                                bold,
                                italic,
                                false,
                                matches!(event, Event::Code(_)),
                                link.is_some(),
                            ),
                        );
                        if let Some(url) = &link {
                            links.push(Link {
                                range: start..job.text.len(),
                                url: url.clone(),
                                capsule: None,
                            });
                        }
                    }
                    Event::SoftBreak => job.append(
                        " ",
                        0.0,
                        format(ui.ctx(), false, false, false, false, false),
                    ),
                    Event::HardBreak | Event::End(TagEnd::Paragraph) => {
                        flush(ui, &mut job, &mut links);
                    }
                    _ => {}
                }
            }
            flush(ui, &mut job, &mut links);
        });
    ui.add_space(4.0);
}

pub fn diff(ui: &mut Ui, source: &str) {
    let colors = crate::theme::palette(ui.ctx());
    let mut job = LayoutJob::default();
    let mut backgrounds = Vec::new();
    for line in source.split_inclusive('\n') {
        backgrounds.push(if line.starts_with('+') {
            Some(colors.diff_add_bg)
        } else if line.starts_with('-') {
            Some(colors.diff_remove_bg)
        } else {
            None
        });
        let color = if line.starts_with('+') {
            colors.green
        } else if line.starts_with('-') {
            colors.red
        } else if line.starts_with("@@") {
            colors.accent
        } else {
            colors.diff_text
        };
        job.append(
            &format!(
                " {}",
                if line.starts_with("@@ recorded replacement") {
                    "…\n"
                } else {
                    line
                }
            ),
            0.0,
            TextFormat {
                font_id: FontId::monospace(12.0),
                color,
                line_height: Some(19.0),
                ..Default::default()
            },
        );
    }
    let active = highlight_job(ui, &mut job);
    let background = ui.painter().add(egui::Shape::Noop);
    let galley = ui.fonts(|f| f.layout_job(job));
    let response = ui.add(egui::Label::new(galley.clone()).selectable(true).extend());
    if let Some(byte_start) = active {
        record_find_match_rect(ui, &galley, response.rect.left_top(), byte_start);
    }
    let width = response.rect.width().max(ui.available_width());
    let shapes = backgrounds
        .into_iter()
        .enumerate()
        .filter_map(|(index, color)| {
            color.map(|color| {
                egui::Shape::rect_filled(
                    egui::Rect::from_min_size(
                        response.rect.min + egui::vec2(0.0, index as f32 * 19.0),
                        egui::vec2(width, 19.0),
                    ),
                    0,
                    color,
                )
            })
        })
        .collect();
    ui.painter().set(background, egui::Shape::Vec(shapes));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::cache::ComputerMut;

    #[test]
    fn is_runnable_shell_block_accepts_single_line_shell_and_rejects_unsafe_or_multiline() {
        for (lang, code, expected) in [
            ("bash", "cargo test", "cargo test"),
            (
                " BASH ",
                "\n  git status && git log -1  \n\n",
                "git status && git log -1",
            ),
            ("sh", "echo hello", "echo hello"),
            ("ZSH", "ls -la", "ls -la"),
            ("shell", "pwd", "pwd"),
            ("bash title", "ls", "ls"),
            ("bash", "cat <<< 'here-string'", "cat <<< 'here-string'"),
        ] {
            assert_eq!(
                is_runnable_shell_block(lang, code).as_deref(),
                Some(expected),
                "expected runnable for lang={lang:?} code={code:?}"
            );
        }
        let max_len = "a".repeat(2000);
        assert_eq!(
            is_runnable_shell_block("bash", &max_len).as_deref(),
            Some(max_len.as_str())
        );

        for (lang, code) in [
            ("bash", "echo a\necho b"),
            ("bash", "echo a\n\necho b"),
            ("bash", "cat <<EOF\nhello\nEOF"),
            ("bash", "cat <<EOF"),
            ("bash", "cargo test \\"),
            ("bash", "$ cargo test"),
            ("bash", "$"),
            ("bash", "# comment line"),
            ("bash", "#!/bin/bash"),
            ("bash", ""),
            ("bash", "   \n  \n"),
            ("sh", &"a".repeat(2001)),
            ("", "git status"),
            ("rust", "fn main() {}"),
            ("json", "{\"ok\": true}"),
            ("python", "print(1)"),
            ("diff", "+line"),
            ("mermaid", "graph TD; A-->B;"),
        ] {
            assert!(
                is_runnable_shell_block(lang, code).is_none(),
                "expected None for lang={lang:?} code={code:?}"
            );
        }
    }

    #[test]
    fn run_button_renders_only_for_single_line_shell_and_emits_transcript_action() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let source = concat!(
            "```bash\ncargo test\n```\n\n",
            "```bash\necho one\necho two\n```\n\n",
            "```rust\nfn main() {}\n```\n",
        );
        let mut transcript = crate::transcript::Transcript::default();
        let messages = vec![crate::protocol::Message {
            role: "assistant".into(),
            text: source.into(),
            ..Default::default()
        }];
        let mut run_frame = |events: Vec<egui::Event>| {
            ctx.data_mut(|d| {
                d.remove::<Vec<(String, egui::Rect)>>(egui::Id::new("markdown-run-buttons"));
            });
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(720.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        transcript.show(ui, &messages, "model", "medium", false, "run-ui-test");
                    });
                },
            );
            ctx.data(|d| {
                d.get_temp::<Vec<(String, egui::Rect)>>(egui::Id::new("markdown-run-buttons"))
                    .unwrap_or_default()
            })
        };

        let buttons = run_frame(vec![]);
        assert_eq!(
            buttons.len(),
            1,
            "Only the single-line bash block should render a Run button: {buttons:?}"
        );
        assert_eq!(buttons[0].0, "cargo test");

        let pos = buttons[0].1.center();
        run_frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        run_frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert_eq!(
            transcript.action.take(),
            Some(crate::transcript::TranscriptAction::RunInTerminal(
                "cargo test".into()
            ))
        );
    }

    #[test]
    fn parse_terminal_link_accepts_valid_tab_ids_and_rejects_invalid_fragments() {
        assert_eq!(parse_terminal_link("#terminal/term-1"), Some("term-1"));
        assert_eq!(parse_terminal_link("#terminal/term_42"), Some("term_42"));
        assert!(safe_url("#terminal/term-1"));
        for bad in [
            "#terminal/",
            "#terminal/a/b",
            "#terminal/term 1",
            "#other/term-1",
            "terminal/term-1",
            "javascript:alert(1)",
        ] {
            assert!(parse_terminal_link(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn parse_agent_link_accepts_valid_agent_ids_and_rejects_invalid_fragments() {
        assert_eq!(parse_agent_link("#agent/agent-2"), Some("agent-2"));
        assert_eq!(parse_agent_link("#agent/session_42"), Some("session_42"));
        assert!(safe_url("#agent/agent-2"));
        let too_long = format!("#agent/{}", "a".repeat(65));
        for bad in [
            "#agent/",
            "#agent/a/b",
            "#agent/agent 1",
            "#other/agent-1",
            "agent/agent-1",
            "javascript:alert(1)",
            too_long.as_str(),
        ] {
            assert!(parse_agent_link(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn run_requests_are_taken_once() {
        let ctx = egui::Context::default();
        request_terminal_command(&ctx, "ls".into());
        assert_eq!(take_terminal_command(&ctx).as_deref(), Some("ls"));
        assert!(take_terminal_command(&ctx).is_none());
    }

    #[test]
    fn github_callouts_render_titles_without_raw_markers_or_execution() {
        for mode in [theme::Theme::Light, theme::Theme::Dark] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            mode.apply(&ctx);
            for (marker, title) in [
                ("NOTE", "Note"),
                ("TIP", "Tip"),
                ("IMPORTANT", "Important"),
                ("WARNING", "Warning"),
                ("CAUTION", "Caution"),
            ] {
                let source = format!(
                    "> [!{marker}]\n> Keep **important** text and `code` readable.\n\nAfter alert."
                );
                let (texts, _) = render(&ctx, &source, 260.0);
                let combined = texts
                    .iter()
                    .map(|t| t.galley.job.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                assert!(combined.contains(title));
                assert!(
                    combined.contains("important")
                        && combined.contains("code")
                        && combined.contains("After alert.")
                );
                assert!(!combined.contains("[!"));
            }
        }
    }
    #[test]
    fn inline_code_and_prose_share_a_baseline() {
        for system_fonts in [false, true] {
            for scale in [1.0, 2.0] {
                let ctx = egui::Context::default();
                if system_fonts {
                    theme::install(&ctx);
                } else {
                    let mut fonts = egui::FontDefinitions::default();
                    fonts.families.insert(
                        egui::FontFamily::Name("body-bold".into()),
                        fonts.families[&egui::FontFamily::Proportional].clone(),
                    );
                    ctx.set_fonts(fonts);
                }
                ctx.set_pixels_per_point(scale);
                for source in [
                    "Switch to `master`, delete `main`, and keep other branches unchanged.",
                    "- `/Users/user/personal/pui` is now on `master`.",
                    "## Switch to `master` now",
                    "**Switch to `master` now**",
                ] {
                    for width in [230.0, 700.0] {
                        let (texts, _) = render(&ctx, source, width);
                        for text in texts {
                            for row in &text.galley.rows {
                                let baseline = row.glyphs[0].pos.y;
                                for glyph in &row.glyphs {
                                    assert!(
                                        (glyph.pos.y - baseline).abs() <= 1.0,
                                        "Inline glyph {:?} must share the prose baseline: {} != {baseline} ({source}, system={system_fonts}, scale={scale})",
                                        glyph.chr,
                                        glyph.pos.y,
                                    );
                                }
                                assert_eq!(row.height(), 22.0);
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn bold_links_italics_and_code_share_exact_baselines() {
        let source = "**Status:** [#69](https://example.com/pr/69) is merged, but this linked scan still contains the finding. It does **not prove an exploitable bypass**, nor does \"Passed\" prove resolution. The post-merge release is queued; *successful deployment* is not yet `verified`.";
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            ctx.set_pixels_per_point(scale);
            for markdown in [
                source.to_owned(),
                format!("- {source}"),
                format!("## {source}"),
                format!("| Result |\n| --- |\n| {source} |"),
                "שלום **מודגש** [קישור](https://example.com) *נטוי* `code` English".into(),
            ] {
                for width in [260.0, 760.0] {
                    let (texts, _) = render(&ctx, &markdown, width);
                    assert!(!texts.is_empty());
                    for text in texts {
                        for row in &text.galley.rows {
                            let Some(first) = row.glyphs.first() else {
                                continue;
                            };
                            for glyph in &row.glyphs {
                                assert_eq!(
                                    glyph.logical_rect().y_range(),
                                    first.logical_rect().y_range(),
                                    "Mixed style backgrounds and selection must share a row"
                                );
                                assert!(
                                    (glyph.pos.y - first.pos.y).abs() < 0.01,
                                    "Mixed-format glyph {:?} baseline {} != {} at scale {scale}, width {width}: {markdown}",
                                    glyph.chr,
                                    glyph.pos.y,
                                    first.pos.y
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn baseline_flag_is_cached_and_retained_when_paragraphs_are_split() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let mut job = LayoutJob::default();
            for _ in 0..3 {
                job.append(
                    "Status ",
                    0.0,
                    format(ctx, false, false, false, false, false),
                );
                job.append("bold ", 0.0, format(ctx, true, false, false, false, false));
                job.append("code\n", 0.0, format(ctx, false, false, false, true, false));
            }
            let original = ctx.fonts(|f| f.layout_job(job.clone()));
            job.align_baseline = true;
            let aligned = ctx.fonts(|f| f.layout_job(job.clone()));
            let cached = ctx.fonts(|f| f.layout_job(job));
            assert!(
                !Arc::ptr_eq(&original, &aligned),
                "Baseline mode must affect the layout cache key"
            );
            assert!(Arc::ptr_eq(&aligned, &cached));
            for row in &aligned.rows {
                for glyph in &row.glyphs {
                    assert_eq!(glyph.pos.y, row.glyphs[0].pos.y);
                    assert_eq!(glyph.logical_rect().top(), 0.0);
                    assert_eq!(glyph.logical_rect().bottom(), row.height());
                }
            }
        });
    }
    #[test]
    fn list_markers_inline_code_and_body_share_rows_without_double_spacing() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut jobs = Vec::new();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(
                    ui,
                    "- Removes dependency on `gh`.\n\n- Preserves checks.\n\n- **42 tests** pass.",
                )
            });
        });
        fn collect(shape: &egui::Shape, jobs: &mut Vec<(f32, Arc<LayoutJob>)>) {
            match shape {
                egui::Shape::Text(t) => jobs.push((t.pos.y, t.galley.job.clone())),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, jobs)
                    }
                }
                _ => {}
            }
        }
        for s in output.shapes {
            collect(&s.shape, &mut jobs);
        }
        assert_eq!(jobs.len(), 3);
        assert!(jobs[1].0 - jobs[0].0 <= 27.0, "Rows too tall: {jobs:?}");
        for (_, job) in jobs {
            for section in &job.sections {
                assert_eq!(section.format.line_height, Some(22.0));
                assert_eq!(section.format.valign, egui::Align::Center);
                assert_eq!(section.format.underline, egui::Stroke::NONE);
            }
        }
    }
    fn text_shapes(shape: &egui::Shape, texts: &mut Vec<egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.clone()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    text_shapes(shape, texts);
                }
            }
            _ => {}
        }
    }

    fn render(
        ctx: &egui::Context,
        source: &str,
        width: f32,
    ) -> (Vec<egui::epaint::TextShape>, egui::Rect) {
        let mut rect = egui::Rect::NOTHING;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 2000.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    rect = ui.scope(|ui| show(ui, source)).response.rect;
                });
            },
        );
        let mut texts = Vec::new();
        for shape in output.shapes {
            text_shapes(&shape.shape, &mut texts);
        }
        (texts, rect)
    }

    #[test]
    fn hebrew_markdown_preserves_source_and_has_glyphs_in_all_formats() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        for mode in [theme::Theme::Dark, theme::Theme::Light] {
            mode.apply(&ctx);
            let (texts, _) = render(
                &ctx,
                "שלום English 123\\n\\n**עברית מודגשת**\\n\\n`קוד בעברית`",
                500.0,
            );
            for expected in ["שלום English 123", "עברית מודגשת", "קוד בעברית"]
            {
                let text = texts
                    .iter()
                    .find(|t| t.galley.job.text.contains(expected))
                    .unwrap_or_else(|| {
                        panic!(
                            "Missing {expected:?}: {:?}",
                            texts.iter().map(|t| &t.galley.job.text).collect::<Vec<_>>()
                        )
                    });
                for section in &text.galley.job.sections {
                    ctx.fonts(|fonts| {
                        assert!(fonts.has_glyphs(
                            &section.format.font_id,
                            &text.galley.job.text[section.byte_range.clone()]
                        ))
                    });
                }
            }
        }
    }
    #[test]
    fn tables_render_rows_alignment_inline_styles_and_surrounding_prose() {
        let source = "Before.\n\n| Usage | Key | Entries |\n| :--- | :---: | ---: |\n| **Backend** | `mock-key` | *One* and [two](https://example.com) |\n| Tools | a \\| b | |\n\nAfter.";
        let ctx = egui::Context::default();
        theme::install(&ctx);
        for theme in [theme::Theme::Light, theme::Theme::Dark] {
            theme.apply(&ctx);
            let (texts, _) = render(&ctx, source, 700.0);
            let text = |value: &str| {
                texts
                    .iter()
                    .find(|text| text.galley.job.text == value)
                    .unwrap_or_else(|| panic!("Missing {value:?}: {texts:?}"))
            };
            assert_eq!(texts.len(), 11); // Includes the empty cell, but no table syntax.
            let headers = [text("Usage"), text("Key"), text("Entries")];
            for header in headers {
                assert_eq!(header.pos.y, headers[0].pos.y);
                assert_eq!(
                    header.galley.job.sections[0].format.font_id.family,
                    egui::FontFamily::Name("body-bold".into())
                );
                assert_eq!(
                    header.galley.job.sections[0].format.color,
                    theme.palette().text
                );
            }
            assert_eq!(text("Backend").pos.y, text("mock-key").pos.y);
            assert_eq!(text("Backend").pos.y, text("One and two").pos.y);
            assert!(text("Before.").pos.y < headers[0].pos.y);
            assert!(text("After.").pos.y > text("Tools").pos.y);
            assert_eq!(text("Usage").galley.job.halign, egui::Align::Min);
            assert_eq!(text("mock-key").galley.job.halign, egui::Align::Center);
            assert_eq!(text("One and two").galley.job.halign, egui::Align::Max);
            assert_eq!(text("a | b").galley.job.halign, egui::Align::Center);
            assert_eq!(
                text("mock-key").galley.job.sections[0]
                    .format
                    .font_id
                    .family,
                egui::FontFamily::Monospace
            );
            let inline = &text("One and two").galley.job;
            assert!(inline.sections[0].format.italics);
            assert_eq!(
                inline.sections.last().unwrap().format.color,
                theme.palette().accent
            );
            assert_eq!(
                text("After.").galley.job.sections[0].format.font_id.family,
                egui::FontFamily::Proportional
            );
        }
    }

    #[test]
    fn table_wrapping_and_overflow_keep_stable_bounded_geometry() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let source = format!(
            "| Usage | Key | Entries |\n| --- | --- | --- |\n| Backend | `{}` | {} |\n\nAfter.\n\n| Another | Table |\n| --- | --- |\n| A | B |",
            "mock-key-".repeat(20),
            "Long entries wrap without overlapping the next row. ".repeat(10)
        );
        for width in [240.0, 700.0] {
            let mut geometry = Vec::new();
            for _ in 0..4 {
                let (texts, rect) = render(&ctx, &source, width);
                assert!(
                    rect.width() <= width,
                    "Table widened the transcript: {rect:?}"
                );
                assert!(rect.height().is_finite());
                let wrapped = texts
                    .iter()
                    .find(|text| text.galley.job.text.starts_with("Long entries"))
                    .unwrap();
                assert!(wrapped.galley.rows.len() > 1);
                assert!(!wrapped.galley.elided);
                let after = texts
                    .iter()
                    .find(|text| text.galley.job.text == "After.")
                    .unwrap();
                assert!(after.pos.y > wrapped.pos.y + wrapped.galley.size().y);
                geometry.push((
                    rect,
                    texts
                        .iter()
                        .map(|text| (text.pos, text.galley.size()))
                        .collect::<Vec<_>>(),
                ));
            }
            assert!(
                geometry.windows(2).all(|pair| pair[0] == pair[1]),
                "Unstable table layout: {geometry:?}"
            );
        }
    }

    #[test]
    fn incomplete_streamed_tables_and_literal_pipes_render_without_panicking() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let source = "| Usage | Key |\n| --- | --- |\n| Backend | `clé` |\n| Tools |";
        for end in source
            .char_indices()
            .map(|(index, _)| index)
            .chain([source.len()])
        {
            let (_, rect) = render(&ctx, &source[..end], 500.0);
            assert!(rect.is_finite());
        }
        for literal in ["a | b", "`a | b`", "```\n| A | B |\n| --- | --- |\n```"] {
            let events = ParseMarkdown.compute(literal);
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::Start(Tag::Table(_))))
            );
        }
    }

    #[test]
    fn table_links_support_alignment_unicode_and_inline_code_but_block_unsafe_urls() {
        for (alignment, label, url) in [
            (":---:", "clé", "https://example.com"),
            ("---:", "`code`", "https://example.com/code"),
            ("---:", "unsafe", "javascript:bad"),
        ] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let source = format!("| Link |\n| {alignment} |\n| [{label}]({url}) |");
            let (texts, _) = render(&ctx, &source, 500.0);
            let text = texts
                .iter()
                .find(|text| text.galley.job.text == label.trim_matches('`'))
                .unwrap();
            let pos = text.pos + text.galley.rect.center().to_vec2();
            let mut commands = Vec::new();
            for pressed in [true, false] {
                let output = ctx.run(
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.scope(|ui| show(ui, &source));
                        });
                    },
                );
                commands.extend(output.platform_output.commands);
            }
            let opened = commands.iter().any(
                |command| matches!(command, egui::OutputCommand::OpenUrl(open) if open.url == url),
            );
            assert_eq!(
                opened,
                safe_url(url),
                "Unexpected navigation for {label}: {commands:?}"
            );
        }
    }

    #[test]
    fn inline_report_paths_and_document_relative_links_are_openable() {
        for (source, base, expected) in [
            ("`/tmp/review.md`", None, "/tmp/review.md"),
            (
                "[Notes](notes.md)",
                Some("/tmp/report.md"),
                "file:///tmp/notes.md",
            ),
        ] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let pos = egui::pos2(35.0, 18.0);
            let mut commands = Vec::new();
            for pressed in [None, Some(true), Some(false)] {
                let output = ctx.run(
                    egui::RawInput {
                        events: pressed
                            .map(|pressed| {
                                vec![
                                    egui::Event::PointerMoved(pos),
                                    egui::Event::PointerButton {
                                        pos,
                                        button: egui::PointerButton::Primary,
                                        pressed,
                                        modifiers: egui::Modifiers::NONE,
                                    },
                                ]
                            })
                            .unwrap_or_default(),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            if let Some(path) = base {
                                show_file(ui, source, std::path::Path::new(path));
                            } else {
                                show(ui, source);
                            }
                        });
                    },
                );
                commands.extend(output.platform_output.commands);
            }
            assert!(
                commands
                    .iter()
                    .any(|c| matches!(c, egui::OutputCommand::OpenUrl(url) if url.url == expected)),
                "{source}"
            );
        }
    }

    #[test]
    fn links_open_browser_only_on_click_not_selection_drag() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let pos = egui::pos2(35.0, 18.0);
        let mut commands = Vec::new();
        for pressed in [None, Some(true), Some(false)] {
            let output = ctx.run(
                egui::RawInput {
                    events: pressed
                        .map(|pressed| {
                            vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ]
                        })
                        .unwrap_or_default(),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        show(ui, "[PR #59](https://github.com/a/b/pull/59)")
                    });
                },
            );
            commands.extend(output.platform_output.commands);
        }
        assert!(commands.iter().any(|c|matches!(c,egui::OutputCommand::OpenUrl(u) if u.url=="https://github.com/a/b/pull/59")));
        assert!(!safe_url("javascript:alert(1)"));
    }

    #[test]
    fn split_file_line_and_local_file_handle_relative_paths_and_line_anchors() {
        assert_eq!(split_file_line("src/app.rs:120"), ("src/app.rs", Some(120)));
        assert_eq!(
            split_file_line("src/app.rs:120:15"),
            ("src/app.rs", Some(120))
        );
        assert_eq!(
            split_file_line("src/app.rs#L42-L60"),
            ("src/app.rs", Some(42))
        );
        assert_eq!(split_file_line("ASSETS.md"), ("ASSETS.md", None));

        assert!(local_file("src/app.rs:120"));
        assert!(local_file("./README.md#L10"));
        assert!(local_file("ASSETS.md"));
        assert!(local_file("/tmp/demo.rs:42"));
        assert!(safe_url("src/app.rs:120"));
        assert!(!local_file("self.state"));
        assert!(!local_file("https://example.com/a.rs"));
    }
}
