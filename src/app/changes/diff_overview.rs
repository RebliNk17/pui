//! Deterministic local diff overview ("Explain changes") and side-chat walkthrough actions.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const MAX_OVERVIEW_CONTEXT_BYTES: usize = 22 * 1024;
const MAX_EXCERPT_PER_FILE_BYTES: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileKind {
    New,
    Modified,
    Removed,
}

impl FileKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Modified => "Modified",
            Self::Removed => "Removed",
        }
    }

    fn color(self, colors: &theme::Palette) -> Color32 {
        match self {
            Self::New => colors.green,
            Self::Modified => colors.accent,
            Self::Removed => colors.red,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OverviewFile {
    pub path: String,
    pub display_name: String,
    pub area: String,
    pub added: usize,
    pub removed: usize,
    pub kind: FileKind,
    pub unread: bool,
    pub git: bool,
    summary_sig: u64,
    diff_sig: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AreaGroup {
    pub area: String,
    pub added: usize,
    pub removed: usize,
    pub files: Vec<OverviewFile>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DiffOverviewSnapshot {
    pub source_label: String,
    pub total_files: usize,
    pub total_added: usize,
    pub total_removed: usize,
    pub new_count: usize,
    pub modified_count: usize,
    pub removed_count: usize,
    pub unread_files: Vec<String>,
    pub groups: Vec<AreaGroup>,
}

impl DiffOverviewSnapshot {
    #[cfg(test)]
    pub(super) fn unread_count(&self) -> usize {
        self.unread_files.len()
    }

    pub(super) fn unread_banner_title(&self) -> Option<String> {
        match self.unread_files.len() {
            0 => None,
            1 => Some("Agent didn't read 1 changed file".into()),
            n => Some(format!("Agent didn't read {n} changed files")),
        }
    }

    /// Bounded summary + condensed per-file diff excerpts suitable for `[Context: ...]`.
    pub(super) fn format_context<'a>(
        &self,
        diff_lookup: impl Fn(&str) -> Option<&'a str>,
    ) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Source: {}\nTotal: {} file{} (+{} / -{}) · {} new, {} modified, {} removed\n",
            self.source_label,
            self.total_files,
            if self.total_files == 1 { "" } else { "s" },
            self.total_added,
            self.total_removed,
            self.new_count,
            self.modified_count,
            self.removed_count,
        ));
        if let Some(banner) = self.unread_banner_title() {
            out.push_str(&format!(
                "Warning: {} ({})\n",
                banner,
                self.unread_files
                    .iter()
                    .take(8)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        out.push_str("\nBy area/module:\n");
        for group in &self.groups {
            let line = format!(
                "- {} ({} file{}, +{} / -{})\n",
                group.area,
                group.files.len(),
                if group.files.len() == 1 { "" } else { "s" },
                group.added,
                group.removed,
            );
            if !push_bounded(&mut out, &line, MAX_OVERVIEW_CONTEXT_BYTES) {
                return out;
            }
            for file in &group.files {
                let unread_note = if file.unread { " · UNREAD" } else { "" };
                let entry = format!(
                    "  • [{}] {} (+{} / -{}{})\n",
                    file.kind.label(),
                    file.path,
                    file.added,
                    file.removed,
                    unread_note,
                );
                if !push_bounded(&mut out, &entry, MAX_OVERVIEW_CONTEXT_BYTES) {
                    return out;
                }
            }
        }
        out.push_str("\nDiff excerpts:\n");
        for group in &self.groups {
            for file in &group.files {
                let Some(diff) = diff_lookup(&file.path).filter(|d| !d.trim().is_empty()) else {
                    continue;
                };
                let snippet = truncate_utf8(diff, MAX_EXCERPT_PER_FILE_BYTES);
                let header = format!("\n--- {} ({}) ---\n", file.path, file.kind.label());
                if !push_bounded(&mut out, &header, MAX_OVERVIEW_CONTEXT_BYTES) {
                    return out;
                }
                if !push_bounded(&mut out, snippet, MAX_OVERVIEW_CONTEXT_BYTES) {
                    return out;
                }
                if diff.len() > snippet.len()
                    && !push_bounded(
                        &mut out,
                        "\n…[file diff truncated]\n",
                        MAX_OVERVIEW_CONTEXT_BYTES,
                    )
                {
                    return out;
                }
            }
        }
        out
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn push_bounded(out: &mut String, part: &str, limit: usize) -> bool {
    if out.len() >= limit {
        return false;
    }
    let remaining = limit - out.len();
    if part.len() <= remaining {
        out.push_str(part);
        true
    } else {
        out.push_str(truncate_utf8(part, remaining));
        out.push_str("\n[Overview limited]");
        false
    }
}

fn normalize_rel_path(cwd: &std::path::Path, raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches("./");
    let candidate = std::path::Path::new(trimmed);
    let rel = if candidate.is_absolute() {
        candidate
            .strip_prefix(cwd)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| trimmed.to_owned())
    } else {
        trimmed.to_owned()
    };
    rel.replace('\\', "/")
}

/// Group changed paths deterministically by module/area, coalescing Rust-style
/// `dir/mod_name.rs` with `dir/mod_name/...` when both exist in the change set.
pub(super) fn compute_area_map(paths: &[&str]) -> BTreeMap<String, String> {
    let mut dir_prefixes: BTreeSet<String> = BTreeSet::new();
    for raw in paths {
        let clean = raw.trim_start_matches("./").replace('\\', "/");
        let segs: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
        for depth in 1..segs.len() {
            dir_prefixes.insert(segs[..depth].join("/"));
        }
    }

    let mut result = BTreeMap::new();
    for &raw in paths {
        let clean = raw.trim_start_matches("./").replace('\\', "/");
        let segs: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
        let area = match segs.as_slice() {
            [] | [_] => "root".to_owned(),
            [dir, file] => {
                let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
                let candidate = format!("{dir}/{stem}");
                if dir_prefixes.contains(&candidate) {
                    candidate
                } else {
                    (*dir).to_owned()
                }
            }
            [a, b, file] => {
                let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
                let candidate = format!("{a}/{b}/{stem}");
                if dir_prefixes.contains(&candidate) {
                    candidate
                } else {
                    format!("{a}/{b}")
                }
            }
            [a, b, c, ..] => format!("{a}/{b}/{c}"),
        };
        result.insert((*raw).to_owned(), area);
    }
    result
}

pub(super) fn classify_recorded(file: &RecordedFile) -> FileKind {
    if file.added == 0 && file.removed > 0 {
        FileKind::Removed
    } else if file.removed == 0
        && file.added > 0
        && !file.diff.contains("@@ recorded replacement @@")
    {
        FileKind::New
    } else {
        FileKind::Modified
    }
}

pub(super) fn classify_git(status: &str) -> FileKind {
    if status == "??" || status.contains('A') {
        FileKind::New
    } else if status.contains('D') {
        FileKind::Removed
    } else {
        FileKind::Modified
    }
}

#[derive(Default)]
pub(super) struct DiffOverview {
    pub(super) open: bool,
    agent_read_paths: BTreeSet<String>,
    synced_key: Option<(PathBuf, usize, u64)>,
}

impl DiffOverview {
    pub(super) fn reset(&mut self) {
        self.open = false;
        self.agent_read_paths.clear();
        self.synced_key = None;
    }

    pub(super) fn sync_session_reads(
        &mut self,
        cwd: &std::path::Path,
        messages: &[Message],
        outputs_revision: u64,
    ) {
        let key = (cwd.to_path_buf(), messages.len(), outputs_revision);
        if self.synced_key.as_ref() == Some(&key) {
            return;
        }
        self.synced_key = Some(key);
        self.agent_read_paths.clear();
        for tool in messages
            .iter()
            .flat_map(|m| &m.tools)
            .flat_map(|t| std::iter::once(t).chain(t.children.iter()))
        {
            if tool.name == "read" && tool.finished && !tool.failed && !tool.path.is_empty() {
                self.agent_read_paths
                    .insert(normalize_rel_path(cwd, &tool.path));
            }
        }
    }

    fn was_read_by_agent(&self, cwd: &std::path::Path, path: &str) -> bool {
        let norm = normalize_rel_path(cwd, path);
        self.agent_read_paths.contains(&norm) || self.agent_read_paths.contains(path)
    }
}

impl Changes {
    pub(in crate::app) fn sync_session_reads(
        &mut self,
        cwd: &std::path::Path,
        messages: &[Message],
        outputs_revision: u64,
    ) {
        self.diff_overview
            .sync_session_reads(cwd, messages, outputs_revision);
    }

    pub(super) fn explain_changes_button(&mut self, ui: &mut egui::Ui) {
        let colors = theme::palette(ui.ctx());
        let active_bg = ui.visuals().selection.bg_fill;
        let compact = ui.max_rect().width() < 360.0;
        let size = if compact {
            Vec2::splat(26.0)
        } else {
            egui::vec2(74.0, 26.0)
        };
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::new("changes-explain-toggle"), rect);
        });
        if self.diff_overview.open {
            ui.painter().rect_filled(rect, 6, active_bg);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 6, colors.surface);
            ui.painter().rect_stroke(
                rect,
                6,
                Stroke::new(1.0, colors.border),
                egui::StrokeKind::Inside,
            );
        }
        let fg = if self.diff_overview.open {
            Color32::WHITE
        } else if resp.hovered() {
            colors.text
        } else {
            colors.muted
        };
        if compact {
            icons::draw(ui, rect.shrink(6.0), Icon::Spark, fg);
        } else {
            let icon_rect = egui::Rect::from_center_size(
                rect.left_center() + egui::vec2(13.0, 0.0),
                Vec2::splat(13.0),
            );
            icons::draw(ui, icon_rect, Icon::Spark, fg);
            ui.painter().text(
                rect.left_center() + egui::vec2(23.0, 0.0),
                egui::Align2::LEFT_CENTER,
                "Explain",
                FontId::proportional(11.5),
                fg,
            );
        }
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Explain changes · deterministic diff overview & side-chat walkthrough")
            .clicked()
        {
            self.diff_overview.open = !self.diff_overview.open;
        }
    }

    pub(super) fn build_diff_overview(
        &mut self,
        workspace: &Workspace,
        outputs: &[RecordedFile],
    ) -> DiffOverviewSnapshot {
        let query = self.query.trim().to_lowercase();
        let cwd = self.identity.0.clone();
        let mut raw_files: Vec<OverviewFile> = Vec::new();
        let source_label = match self.source {
            Source::Recorded => "Recorded edits".to_owned(),
            Source::Git => match self.git_mode {
                workspace::DiffMode::Combined => "Working tree vs HEAD".to_owned(),
                workspace::DiffMode::Staged => "Staged vs HEAD".to_owned(),
                workspace::DiffMode::Unstaged => "Unstaged vs index".to_owned(),
            },
        };

        match self.source {
            Source::Recorded => {
                let paths: Vec<&str> = outputs
                    .iter()
                    .rev()
                    .filter(|f| f.path.to_lowercase().contains(&query))
                    .map(|f| f.path.as_str())
                    .collect();
                let area_map = compute_area_map(&paths);
                for file in outputs
                    .iter()
                    .rev()
                    .filter(|f| f.path.to_lowercase().contains(&query))
                {
                    let summary_sig =
                        read_state::recorded_summary_sig(file.added, file.removed, &file.diff);
                    let diff_sig = Some(read_state::hash_str(&file.diff));
                    let marked_read =
                        self.read_state
                            .reconcile(false, &file.path, summary_sig, diff_sig);
                    let agent_read = self.diff_overview.was_read_by_agent(&cwd, &file.path);
                    let kind = classify_recorded(file);
                    let unread = !marked_read && !agent_read;
                    let display_name = std::path::Path::new(&file.path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&file.path)
                        .to_owned();
                    let area = area_map
                        .get(&file.path)
                        .cloned()
                        .unwrap_or_else(|| "root".into());
                    raw_files.push(OverviewFile {
                        path: file.path.clone(),
                        display_name,
                        area,
                        added: file.added,
                        removed: file.removed,
                        kind,
                        unread,
                        git: false,
                        summary_sig,
                        diff_sig,
                    });
                }
            }
            Source::Git => {
                let matching: Vec<&workspace::FileChange> = workspace
                    .files
                    .iter()
                    .filter(|f| f.path.to_lowercase().contains(&query) && self.git_mode_includes(f))
                    .collect();
                let paths: Vec<&str> = matching.iter().map(|f| f.path.as_str()).collect();
                let area_map = compute_area_map(&paths);
                for file in matching {
                    let summary_sig =
                        read_state::git_summary_sig(&file.status, &file.added, &file.removed);
                    let loaded_diff = self
                        .diffs
                        .get(&file.path)
                        .and_then(|d| d.content.as_ref())
                        .and_then(|r| r.as_ref().ok());
                    let diff_sig = loaded_diff.map(|s| read_state::hash_str(s));
                    let marked_read =
                        self.read_state
                            .reconcile(true, &file.path, summary_sig, diff_sig);
                    let agent_read = self.diff_overview.was_read_by_agent(&cwd, &file.path);
                    let (added, removed) = if self.git_mode == workspace::DiffMode::Combined {
                        (
                            file.added.parse::<usize>().unwrap_or(0),
                            file.removed.parse::<usize>().unwrap_or(0),
                        )
                    } else if let Some(diff_body) = loaded_diff {
                        lines::rows(diff_body).fold((0, 0), |(a, r), row| {
                            (a + usize::from(row.added), r + usize::from(row.removed))
                        })
                    } else {
                        (0, 0)
                    };
                    let kind = classify_git(&file.status);
                    let unread = !marked_read && !agent_read;
                    let display_name = std::path::Path::new(&file.path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&file.path)
                        .to_owned();
                    let area = area_map
                        .get(&file.path)
                        .cloned()
                        .unwrap_or_else(|| "root".into());
                    raw_files.push(OverviewFile {
                        path: file.path.clone(),
                        display_name,
                        area,
                        added,
                        removed,
                        kind,
                        unread,
                        git: true,
                        summary_sig,
                        diff_sig,
                    });
                }
            }
        }

        let mut snapshot = DiffOverviewSnapshot {
            source_label,
            total_files: raw_files.len(),
            ..Default::default()
        };
        let mut grouped: BTreeMap<String, AreaGroup> = BTreeMap::new();
        for file in raw_files {
            snapshot.total_added += file.added;
            snapshot.total_removed += file.removed;
            match file.kind {
                FileKind::New => snapshot.new_count += 1,
                FileKind::Modified => snapshot.modified_count += 1,
                FileKind::Removed => snapshot.removed_count += 1,
            }
            if file.unread {
                snapshot.unread_files.push(file.path.clone());
            }
            let entry = grouped
                .entry(file.area.clone())
                .or_insert_with(|| AreaGroup {
                    area: file.area.clone(),
                    added: 0,
                    removed: 0,
                    files: Vec::new(),
                });
            entry.added += file.added;
            entry.removed += file.removed;
            entry.files.push(file);
        }
        let mut groups: Vec<AreaGroup> = grouped.into_values().collect();
        groups.sort_by(|a, b| {
            (b.added + b.removed)
                .cmp(&(a.added + a.removed))
                .then_with(|| a.area.cmp(&b.area))
        });
        snapshot.groups = groups;
        snapshot
    }

    pub(super) fn diff_overview_panel(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &Workspace,
        outputs: &[RecordedFile],
    ) {
        if !self.diff_overview.open {
            return;
        }
        let snapshot = self.build_diff_overview(workspace, outputs);
        let ctx = ui.ctx().clone();
        let colors = theme::palette(&ctx);
        let enabled =
            !egui::Popup::is_any_open(&ctx) && ctx.memory(|m| m.top_modal_layer().is_none());

        let mut close_overview = false;
        let mut mark_all_read = false;
        let mut jump_to_file: Option<(bool, String)> = None;
        let mut ask_side = false;
        let mut generate_walkthrough = false;
        let mut not_what_i_meant = false;

        egui::Frame::new()
            .outer_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 4,
                bottom: 8,
            })
            .inner_margin(egui::Margin::same(10))
            .fill(colors.surface)
            .stroke(Stroke::new(1.0, colors.border))
            .corner_radius(8)
            .show(ui, |ui| {
                ui.set_width((ui.available_width()).max(40.0));
                ui.spacing_mut().item_spacing.y = 6.0;

                // Header row
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    icons::inline(ui, Icon::Spark, colors.accent);
                    ui.label(
                        RichText::new("Explain changes")
                            .size(12.0)
                            .strong()
                            .color(colors.text),
                    );
                    ui.label(
                        RichText::new(format!("· {}", snapshot.source_label))
                            .size(10.5)
                            .color(colors.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icons::button(ui, Icon::Close, "Hide overview").clicked() {
                            close_overview = true;
                        }
                        if snapshot.total_files > 0 {
                            ui.label(
                                RichText::new(format!("−{}", snapshot.total_removed))
                                    .size(11.0)
                                    .monospace()
                                    .color(colors.red),
                            );
                            ui.label(
                                RichText::new(format!("+{}", snapshot.total_added))
                                    .size(11.0)
                                    .monospace()
                                    .color(colors.green),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} file{}",
                                    snapshot.total_files,
                                    if snapshot.total_files == 1 { "" } else { "s" }
                                ))
                                .size(10.5)
                                .color(colors.muted),
                            );
                        }
                    });
                });

                if snapshot.total_files == 0 {
                    ui.label(theme::small(
                        ui,
                        "No changed files to summarize in this view.",
                    ));
                    return;
                }

                // Kind count badges row
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                    for (count, kind) in [
                        (snapshot.new_count, FileKind::New),
                        (snapshot.modified_count, FileKind::Modified),
                        (snapshot.removed_count, FileKind::Removed),
                    ] {
                        if count == 0 {
                            continue;
                        }
                        let tint = kind.color(colors);
                        egui::Frame::new()
                            .fill(tint.gamma_multiply(0.14))
                            .stroke(Stroke::new(1.0, tint.gamma_multiply(0.35)))
                            .corner_radius(99)
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{count} {}", kind.label()))
                                        .size(10.0)
                                        .color(tint),
                                );
                            });
                    }
                });

                // Unread / uninspected files warning banner
                if let Some(banner_title) = snapshot.unread_banner_title() {
                    egui::Frame::new()
                        .fill(colors.amber.gamma_multiply(0.12))
                        .stroke(Stroke::new(1.0, colors.amber.gamma_multiply(0.42)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&banner_title)
                                        .size(11.0)
                                        .strong()
                                        .color(colors.amber),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let mark = ui.add_enabled(
                                        enabled,
                                        egui::Button::new(
                                            RichText::new("Mark read")
                                                .size(10.5)
                                                .color(colors.amber),
                                        )
                                        .frame(false),
                                    );
                                    #[cfg(test)]
                                    ctx.data_mut(|data| {
                                        data.insert_temp(
                                            egui::Id::new("overview-mark-read"),
                                            mark.rect,
                                        );
                                    });
                                    if mark
                                        .on_hover_text("Mark these changed files as reviewed")
                                        .clicked()
                                    {
                                        mark_all_read = true;
                                    }
                                });
                            });
                            let preview_list = {
                                let shown: Vec<&str> = snapshot
                                    .unread_files
                                    .iter()
                                    .take(3)
                                    .map(String::as_str)
                                    .collect();
                                let extra = snapshot.unread_files.len().saturating_sub(3);
                                if extra > 0 {
                                    format!("{} (+{extra} more)", shown.join(", "))
                                } else {
                                    shown.join(", ")
                                }
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(preview_list)
                                        .size(10.5)
                                        .monospace()
                                        .color(colors.muted),
                                )
                                .wrap(),
                            );
                        });
                }

                // Module / Area groups
                for group in &snapshot.groups {
                    egui::Frame::new()
                        .fill(colors.sidebar)
                        .stroke(Stroke::new(1.0, colors.border.gamma_multiply(0.75)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.horizontal(|ui| {
                                icons::inline(ui, Icon::Folder, colors.muted);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&group.area)
                                            .size(11.0)
                                            .strong()
                                            .monospace()
                                            .color(colors.text),
                                    )
                                    .truncate(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!("−{}", group.removed))
                                            .size(10.5)
                                            .monospace()
                                            .color(colors.red),
                                    );
                                    ui.label(
                                        RichText::new(format!("+{}", group.added))
                                            .size(10.5)
                                            .monospace()
                                            .color(colors.green),
                                    );
                                });
                            });
                            for file in &group.files {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let badge_color = file.kind.color(colors);
                                    egui::Frame::new()
                                        .fill(badge_color.gamma_multiply(0.14))
                                        .corner_radius(4)
                                        .inner_margin(egui::Margin::symmetric(4, 1))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(file.kind.label())
                                                    .size(9.5)
                                                    .color(badge_color),
                                            );
                                        });
                                    let btn = ui
                                        .add_enabled(
                                            enabled,
                                            egui::Button::new(
                                                RichText::new(&file.display_name)
                                                    .size(11.0)
                                                    .monospace()
                                                    .color(if file.unread {
                                                        colors.text
                                                    } else {
                                                        colors.muted
                                                    }),
                                            )
                                            .truncate()
                                            .frame(false),
                                        )
                                        .on_hover_text(&file.path);
                                    if btn.clicked() {
                                        jump_to_file = Some((file.git, file.path.clone()));
                                    }
                                    if file.unread {
                                        ui.label(
                                            RichText::new("unread")
                                                .size(9.5)
                                                .color(colors.amber),
                                        );
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format!("−{}", file.removed))
                                                .size(10.0)
                                                .monospace()
                                                .color(colors.red),
                                        );
                                        ui.label(
                                            RichText::new(format!("+{}", file.added))
                                                .size(10.0)
                                                .monospace()
                                                .color(colors.green),
                                        );
                                    });
                                });
                            }
                        });
                }

                // Action buttons row
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    let ask = prompt_ui::button(
                        ui,
                        "Ask in side chat",
                        prompt_ui::Button::Secondary,
                        enabled,
                    )
                    .on_hover_text(
                        "Open docked side chat (btw) with this bounded diff overview attached · leaves main chat untouched",
                    );
                    #[cfg(test)]
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::new("overview-ask-side-chat"), ask.rect);
                    });
                    if ask.clicked() {
                        ask_side = true;
                    }

                    let walkthrough = prompt_ui::button(
                        ui,
                        "Generate AI walkthrough",
                        prompt_ui::Button::Secondary,
                        enabled,
                    )
                    .on_hover_text(
                        "Query docked side chat (btw) for a structured walkthrough of these changes without polluting or interrupting main chat",
                    );
                    #[cfg(test)]
                    ctx.data_mut(|data| {
                        data.insert_temp(
                            egui::Id::new("overview-generate-walkthrough"),
                            walkthrough.rect,
                        );
                    });
                    if walkthrough.clicked() {
                        generate_walkthrough = true;
                    }

                    let correction = ui
                        .add_enabled(
                            enabled,
                            egui::Button::new(theme::small(ui, "Not what I meant")).frame(false),
                        )
                        .on_hover_text(
                            "Stage a correction draft with this overview in the main composer without sending",
                        );
                    #[cfg(test)]
                    ctx.data_mut(|data| {
                        data.insert_temp(
                            egui::Id::new("overview-not-what-i-meant"),
                            correction.rect,
                        );
                    });
                    if correction.clicked() {
                        not_what_i_meant = true;
                    }
                });
            });

        if close_overview {
            self.diff_overview.open = false;
        }
        if mark_all_read {
            for group in &snapshot.groups {
                for file in &group.files {
                    self.read_state.mark_read(
                        file.git,
                        &file.path,
                        file.summary_sig,
                        file.diff_sig,
                    );
                }
            }
        }
        if let Some((git, path)) = jump_to_file {
            if self.can_expand_inline(&path) {
                self.open_rows.insert((git, path));
            }
        }
        if ask_side || generate_walkthrough || not_what_i_meant {
            let diffs = &self.diffs;
            let context_body = snapshot.format_context(|path| {
                if self.source == Source::Recorded {
                    outputs
                        .iter()
                        .find(|f| f.path == path)
                        .map(|f| f.diff.as_str())
                } else {
                    diffs
                        .get(path)
                        .and_then(|d| d.content.as_ref())
                        .and_then(|r| r.as_ref().ok())
                        .map(String::as_str)
                }
            });
            let label = format!(
                "Changes overview ({} file{}) · {} diff",
                snapshot.total_files,
                if snapshot.total_files == 1 { "" } else { "s" },
                snapshot.source_label
            );
            if ask_side {
                side_chat::actions::queue_diff_ask(&ctx, &label, &context_body);
            } else if generate_walkthrough {
                side_chat::actions::queue_diff_walkthrough(
                    &ctx,
                    &label,
                    &context_body,
                    "Walk me through these changes by module, explain the key behavior updates, and highlight any risks or unread files.",
                );
            } else if not_what_i_meant {
                context_capture::queue_review_feedback(
                    &ctx,
                    &self.identity.0,
                    &self.identity.1,
                    &label,
                    &context_body,
                    "That's not what I meant — please revise these changes: ",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click_rect(ctx: &egui::Context, app: &mut Pui, rect: egui::Rect) {
        let pos = rect.center();
        for pressed in [true, false] {
            crate::app::files::tests::frame(
                ctx,
                app,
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
    fn groups_by_module_classifies_badges_and_tracks_unread_files() {
        let mut changes = Changes::default();
        let cwd = PathBuf::from("/fixture/repo");
        changes.bind(&cwd, "session-1");

        // Simulate agent having read only `src/app/changes/read_state.rs`
        let messages = vec![Message {
            role: "assistant".into(),
            tools: vec![Tool {
                id: "r1".into(),
                name: "read".into(),
                path: "/fixture/repo/src/app/changes/read_state.rs".into(),
                finished: true,
                failed: false,
                ..Default::default()
            }],
            ..Default::default()
        }];
        changes.sync_session_reads(&cwd, &messages, 1);

        let outputs = vec![
            // Newest-first in outputs (Changes reverses to recorded order)
            RecordedFile {
                path: "Cargo.toml".into(),
                added: 0,
                removed: 2,
                diff: "@@ recorded replacement @@\n-old = 1\n-old2 = 2\n".into(),
            },
            RecordedFile {
                path: "src/app/changes/diff_overview.rs".into(),
                added: 40,
                removed: 0,
                diff: "+pub struct DiffOverview;\n".into(),
            },
            RecordedFile {
                path: "src/app/changes.rs".into(),
                added: 5,
                removed: 1,
                diff: "@@ recorded replacement @@\n-old\n+new\n".into(),
            },
            RecordedFile {
                path: "src/app/changes/read_state.rs".into(),
                added: 8,
                removed: 2,
                diff: "@@ recorded replacement @@\n-a\n+b\n".into(),
            },
        ];

        let snap = changes.build_diff_overview(&Workspace::default(), &outputs);
        assert_eq!(snap.total_files, 4);
        assert_eq!(snap.total_added, 53);
        assert_eq!(snap.total_removed, 5);
        assert_eq!(snap.new_count, 1);
        assert_eq!(snap.modified_count, 2);
        assert_eq!(snap.removed_count, 1);

        // `src/app/changes.rs` coalesces with `src/app/changes/*` into module `src/app/changes`!
        assert_eq!(snap.groups.len(), 2);
        assert_eq!(snap.groups[0].area, "src/app/changes");
        assert_eq!(snap.groups[0].files.len(), 3);
        assert_eq!(snap.groups[1].area, "root");
        assert_eq!(snap.groups[1].files[0].kind, FileKind::Removed);

        // 3 files were NOT read by the agent (`changes.rs`, `diff_overview.rs`, `Cargo.toml`)
        assert_eq!(snap.unread_count(), 3);
        assert_eq!(
            snap.unread_banner_title().as_deref(),
            Some("Agent didn't read 3 changed files")
        );
        assert!(
            !snap
                .unread_files
                .contains(&"src/app/changes/read_state.rs".to_owned())
        );

        // Bounded context formatting stays well under 24 KiB and includes module breakdown
        let formatted = snap.format_context(|p| {
            outputs
                .iter()
                .find(|f| f.path == p)
                .map(|f| f.diff.as_str())
        });
        assert!(formatted.contains("Agent didn't read 3 changed files"));
        assert!(formatted.contains("src/app/changes (3 files, +53 / -3)"));
        assert!(formatted.len() <= MAX_OVERVIEW_CONTEXT_BYTES + 64);
    }

    #[test]
    fn overview_actions_open_side_chat_walkthrough_and_stage_correction_without_polluting_main() {
        for dark in [false, true] {
            let ctx = egui::Context::default();
            if dark {
                ctx.set_visuals(egui::Visuals::dark());
            } else {
                ctx.set_visuals(egui::Visuals::light());
            }
            let mut app = crate::app::files::tests::app(&ctx);
            app.demo = false;
            app.connected = true;
            app.new_chat = false;
            app.client = Some(rpc::Client::stub());
            app.state.busy = true;
            app.state.run_observed = true;
            app.ensure_agent();
            app.prefs.hide_sidebar = true;
            app.inspector_panel = true;
            app.draft = "Keep main draft untouched".into();
            app.outputs = vec![RecordedFile {
                path: "src/feature.rs".into(),
                added: 12,
                removed: 3,
                diff: "@@ -1,3 +1,12 @@\n-old\n+new feature line\n".into(),
            }];
            app.output_revision = app.state.outputs_revision;

            for _ in 0..3 {
                crate::app::files::tests::frame(&ctx, &mut app, vec![]);
            }
            let toggle = ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("changes-explain-toggle")))
                .expect("Explain changes toggle rendered");
            click_rect(&ctx, &mut app, toggle);
            assert!(app.changes.diff_overview.open);

            for _ in 0..2 {
                crate::app::files::tests::frame(&ctx, &mut app, vec![]);
            }

            // 1. Click "Ask in side chat" -> opens docked side chat, attaches overview card to side chat, keeps main draft!
            let ask_rect = ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("overview-ask-side-chat")))
                .expect("Ask in side chat button rendered");
            click_rect(&ctx, &mut app, ask_rect);
            for _ in 0..2 {
                crate::app::files::tests::frame(&ctx, &mut app, vec![]);
            }

            let side = app
                .docked_side_chat_target()
                .expect("docked side chat opened");
            assert_eq!(app.draft, "Keep main draft untouched");
            assert!(!app.context_chips.has_quotes());
            let side_chat = &app.agents.parked[&side];
            assert!(
                side_chat
                    .context_chips
                    .labels()
                    .iter()
                    .any(|l| l.starts_with("Changes overview")),
                "side chat received overview context card"
            );
            assert!(
                side_chat.draft.is_empty(),
                "Ask in side chat never auto-fills or sends"
            );

            // 2. Reopen Changes & click "Not what I meant" -> stages correction draft + card in main composer without sending!
            app.inspector_panel = true;
            for _ in 0..2 {
                crate::app::files::tests::frame(&ctx, &mut app, vec![]);
            }
            let correction_rect = ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("overview-not-what-i-meant")))
                .expect("Not what I meant button rendered");
            click_rect(&ctx, &mut app, correction_rect);
            assert!(
                app.draft
                    .starts_with("Keep main draft untouched\n\nThat's not what I meant"),
                "correction appended to main draft: {}",
                app.draft
            );
            assert!(
                app.context_chips
                    .labels()
                    .iter()
                    .any(|l| l.starts_with("Changes overview"))
            );
            assert!(app.deliveries.is_empty(), "never auto-sends on main chat");
        }
    }

    #[test]
    fn git_mode_mark_read_and_walkthrough_auto_send_to_side_chat() {
        let ctx = egui::Context::default();
        let mut app = crate::app::files::tests::app(&ctx);
        app.demo = false;
        app.connected = true;
        app.new_chat = false;
        let (main_client, _, main_records) = rpc::Client::stub_with_records();
        app.client = Some(main_client);
        app.state.busy = true;
        app.state.run_observed = true;
        let main = app.ensure_agent();

        // Prepare a ready docked side chat with recorded commands
        assert!(app.start_docked_side_chat(""));
        let side = app.docked_side_chat_target().unwrap();
        app.view_agent(&side);
        let (side_client, _, side_records) = rpc::Client::stub_with_records();
        app.client = Some(side_client);
        app.loading_chat = false;
        app.connected = true;
        app.ultracode_ready = true;
        app.view_agent(&main);
        app.workspace_rx = None;
        app.workspace_retry = false;

        app.prefs.hide_sidebar = true;
        app.draft = "Main work in progress".into();
        app.workspace = Workspace {
            root: app.prefs.cwd.clone(),
            branch: "main".into(),
            is_git: true,
            files: vec![
                workspace::FileChange {
                    path: "src/new_file.rs".into(),
                    status: "??".into(),
                    added: "10".into(),
                    removed: "0".into(),
                },
                workspace::FileChange {
                    path: "src/mod_file.rs".into(),
                    status: " M".into(),
                    added: "4".into(),
                    removed: "2".into(),
                },
                workspace::FileChange {
                    path: "src/old_file.rs".into(),
                    status: " D".into(),
                    added: "0".into(),
                    removed: "9".into(),
                },
            ],
            error: None,
        };
        let owner = app.review_comment_owner();
        app.changes.bind(&app.prefs.cwd, &owner);
        app.changes.source = Source::Git;
        app.changes.diff_overview.open = true;
        app.changes
            .test_diff("src/mod_file.rs", "@@ -1,2 +1,4 @@\n-old\n+new\n");
        app.inspector_panel = true;

        for _ in 0..3 {
            crate::app::files::tests::frame(&ctx, &mut app, vec![]);
        }
        let snap = app.changes.build_diff_overview(&app.workspace, &[]);
        assert_eq!(snap.new_count, 1);
        assert_eq!(snap.modified_count, 1);
        assert_eq!(snap.removed_count, 1);
        assert_eq!(snap.unread_count(), 3);

        // Click "Mark read" -> clears unread files in overview
        let mark_rect = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("overview-mark-read")))
            .expect("Mark read button rendered");
        click_rect(&ctx, &mut app, mark_rect);
        let snap_after = app.changes.build_diff_overview(&app.workspace, &[]);
        assert_eq!(snap_after.unread_count(), 0);
        assert!(snap_after.unread_banner_title().is_none());

        // Click "Generate AI walkthrough" -> sends walkthrough prompt to side chat only, main untouched!
        for _ in 0..2 {
            crate::app::files::tests::frame(&ctx, &mut app, vec![]);
        }
        let wt_rect = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("overview-generate-walkthrough")))
            .expect("Generate AI walkthrough button rendered");
        click_rect(&ctx, &mut app, wt_rect);
        for _ in 0..2 {
            crate::app::files::tests::frame(&ctx, &mut app, vec![]);
        }

        assert_eq!(app.draft, "Main work in progress");
        assert!(
            main_records
                .try_iter()
                .all(|r| r["type"] != "prompt" && r["type"] != "abort")
        );
        let sent_prompt = side_records
            .try_iter()
            .find(|r| r["type"] == "prompt")
            .expect("walkthrough prompt sent to side chat");
        let msg = sent_prompt["message"].as_str().unwrap();
        assert!(msg.contains("Walk me through these changes by module"));
        assert!(msg.contains("[Context: Changes overview (3 files)"));
    }
}
