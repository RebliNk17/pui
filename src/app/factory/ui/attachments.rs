//! Design files are scoped to the open Factory draft, never the chat composer.
use super::*;
use crate::factory::attachments::{self as files, Attachment, Role};
use std::{
    path::Path,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};

#[cfg(test)]
mod tests;

type IntakeResult = (Vec<Attachment>, Vec<String>);
#[derive(Default)]
pub(in crate::app::factory) struct IntakeState {
    pending: Option<Receiver<IntakeResult>>,
    errors: Vec<String>,
}
impl IntakeState {
    pub(in crate::app::factory) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    fn poll(&mut self, attachments: &mut Vec<Attachment>) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((files, errors)) => {
                    *attachments = files;
                    self.errors = errors;
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.errors = vec![
                        "File intake stopped before it finished. Existing files were kept.".into(),
                    ];
                    self.pending = None;
                }
            }
        }
    }
}

enum Source {
    Path(PathBuf),
    Bytes(String, Arc<[u8]>),
    Unavailable,
}
impl From<egui::DroppedFile> for Source {
    fn from(file: egui::DroppedFile) -> Self {
        if let Some(path) = file.path {
            Self::Path(path)
        } else if let Some(bytes) = file.bytes {
            Self::Bytes(file.name, bytes)
        } else {
            Self::Unavailable
        }
    }
}

fn ingest(mut attached: Vec<Attachment>, inputs: impl IntoIterator<Item = Source>) -> IntakeResult {
    let mut errors = Vec::new();
    for (n, input) in inputs.into_iter().enumerate() {
        if n >= files::MAX_FILES || attached.len() == files::MAX_FILES {
            errors.push("Remaining files were not read. Select at most 8 files per intake and keep at most 8 per task.".into());
            break;
        }
        let result = match input {
            Source::Path(path) => files::add_selected(&mut attached, &path),
            Source::Bytes(name, bytes) => files::add_bytes(&mut attached, &name, bytes),
            Source::Unavailable => Err("The dropped file could not be opened.".into()),
        };
        if let Err(e) = result {
            errors.push(e);
        }
    }
    (attached, errors)
}
fn size(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{} KiB", n.div_ceil(1024))
    } else {
        format!("{:.1} MiB", n as f64 / (1024.0 * 1024.0))
    }
}
fn worker_disclosure(ui: &mut egui::Ui, f: &Attachment) {
    match f.worker_text() {
        None => {
            ui.label(theme::small(ui, "Original only · stage workers get its name, role and size, not its contents. Attach a UTF-8 text version for them to read."));
        }
        Some(text) => {
            let note = if text.len() < f.size {
                format!(
                    "Stage workers get the first {} of {} bytes",
                    text.len(),
                    f.size
                )
            } else {
                format!("Stage workers get the full text ({} bytes)", f.size)
            };
            ui.collapsing(note, |ui| {
                if text.is_empty() {
                    ui.label("(empty file)");
                } else {
                    ui.add(
                        egui::Label::new(RichText::new(text).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
            });
        }
    }
}

pub(super) fn draft(
    ui: &mut egui::Ui,
    draft: &mut IntentDraft,
    io_blocked: Option<&str>,
) -> egui::Rect {
    draft.attachment_intake.poll(&mut draft.attachments);
    let busy = draft.attachment_intake.busy();
    ui.strong("Design files");
    ui.label(theme::small(
        ui,
        "Attach task-owned copies of PRDs, HLDs, LLDs or coding rules. No repository path needed.",
    ));
    let c = theme::palette(ui.ctx());
    let zone = egui::Frame::new()
        .fill(c.bg)
        .stroke(Stroke::new(1.0, c.border))
        .corner_radius(7)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let pick = action_pill(
                    ui,
                    "Attach files…",
                    c.accent,
                    true,
                    io_blocked.is_none() && !busy && draft.attachments.len() < files::MAX_FILES,
                )
                .on_disabled_hover_text(
                    io_blocked.unwrap_or("Wait for intake, or remove a file to make room."),
                )
                .clicked();
                ui.label(theme::small(
                    ui,
                    "or drop files here · 8 files · 2 MiB each · 3 MiB total",
                ));
                pick
            })
            .inner
        });
    // Only claim OS drops within this visible, unobscured target, not other Factory panes.
    let over = io_blocked.is_none()
        && ui.rect_contains_pointer(zone.response.rect)
        && ui.memory(|m| m.top_modal_layer().is_none());
    if over && ui.input(|i| !i.raw.hovered_files.is_empty()) {
        ui.painter().rect_stroke(
            zone.response.rect,
            7,
            Stroke::new(1.5, c.accent),
            egui::StrokeKind::Inside,
        );
    }
    let dropped = if over && !busy {
        ui.input_mut(|i| std::mem::take(&mut i.raw.dropped_files))
    } else {
        Vec::new()
    };
    if !busy && (zone.inner || !dropped.is_empty()) {
        let existing = draft.attachments.clone();
        let (tx, rx) = mpsc::channel();
        draft.attachment_intake.pending = Some(rx);
        draft.attachment_intake.errors.clear();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let result = if dropped.is_empty() {
                let picked = rfd::FileDialog::new()
                    .set_title("Attach design files to this task")
                    .pick_files()
                    .unwrap_or_default();
                ingest(existing, picked.into_iter().map(Source::Path))
            } else {
                ingest(existing, dropped.into_iter().map(Source::from))
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    let busy = draft.attachment_intake.busy();
    if busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Waiting for files…");
        });
    }
    let mut remove = None;
    for (i, f) in draft.attachments.iter_mut().enumerate() {
        ui.push_id(f.name.clone(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&f.name);
                ui.label(theme::small(ui, size(f.size)));
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt("design-file-role")
                        .selected_text(f.role.label())
                        .show_ui(ui, |ui| {
                            for r in Role::ALL {
                                ui.selectable_value(&mut f.role, r, r.label());
                            }
                        })
                        .response
                        .on_hover_text(format!("Role for {}", f.name));
                    if action_pill(ui, "Remove", c.muted, false, true)
                        .on_hover_text(format!("Remove {} from this draft", f.name))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            });
            worker_disclosure(ui, f);
        });
    }
    if let Some(i) = remove {
        draft.attachments.remove(i);
        draft.attachment_intake.errors.clear();
    }
    for err in &draft.attachment_intake.errors {
        ui.colored_label(c.red, err);
    }
    ui.label(theme::small(
        ui,
        io_blocked.unwrap_or(
            "Submitting saves originals privately on this device, outside the repository.",
        ),
    ));
    ui.label(theme::small(ui,"Picking files does not upload them. When the task runs, its configured provider receives names, roles, sizes and up to 4 KiB per supported UTF-8 text file (TXT, Markdown, CSV, JSON, YAML, log). PDF, Office, images and other formats are metadata only. The intake refiner does not receive files."));
    zone.response.rect
}

pub(super) fn brief(
    ui: &mut egui::Ui,
    store: Option<&Path>,
    intent: &Intent,
    io_blocked: Option<&str>,
) {
    if intent.attachments.is_empty() {
        return;
    }
    ui.strong("Attached design files");
    for (i, f) in intent.attachments.iter().enumerate() {
        ui.push_id((&intent.id, &f.name), |ui| {
            let id = ui.id().with("attachment-preview");
            let msg_id = id.with("result");
            let mut msg: Option<String> = None;
            ui.horizontal_wrapped(|ui| {
                ui.strong(&f.name);
                ui.label(format!("{} · {}", f.role.label(), size(f.size)));
                if f.worker_text().is_some()
                    && action_pill(ui, "Read", theme::palette(ui.ctx()).muted, false, true)
                        .clicked()
                {
                    match files::for_follow_up(store, intent) {
                        Ok(originals) => {
                            let text = originals[i].preview().unwrap_or("");
                            let note = if text.len() < f.size {
                                "Local preview · first 64 KiB (rounded down to a whole character)"
                            } else {
                                "Local preview · complete text"
                            };
                            ui.data_mut(|d| d.insert_temp(id, (note.to_owned(), text.to_owned())));
                        }
                        Err(e) => msg = Some(e),
                    }
                }
                if action_pill(
                    ui,
                    "Export original…",
                    theme::palette(ui.ctx()).muted,
                    false,
                    io_blocked.is_none(),
                )
                .on_disabled_hover_text(io_blocked.unwrap_or_default())
                .on_hover_text("Save the exact original bytes to a new file you choose.")
                .clicked()
                {
                    match files::for_follow_up(store, intent) {
                        Err(e) => msg = Some(e),
                        Ok(originals) => {
                            if let Some(dest) = rfd::FileDialog::new()
                                .set_title("Export original to a new file")
                                .set_file_name(&f.name)
                                .save_file()
                            {
                                msg = Some(match files::export(&originals[i], &dest) {
                                    Ok(()) => "Original bytes exported.".into(),
                                    Err(e) => e,
                                });
                            }
                        }
                    }
                }
            });
            worker_disclosure(ui, f);
            if let Some((note, text)) = ui.data(|d| d.get_temp::<(String, String)>(id)) {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(note);
                    if action_pill(
                        ui,
                        "Close preview",
                        theme::palette(ui.ctx()).muted,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        ui.data_mut(|d| d.remove::<(String, String)>(id));
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("original-text-preview")
                    .max_height(210.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(text).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    });
            }
            if let Some(m) = msg {
                ui.data_mut(|d| d.insert_temp(msg_id, m));
            }
            if let Some(m) = ui.data(|d| d.get_temp::<String>(msg_id)) {
                ui.label(m);
            }
        });
    }
}
