//! Read-only local branch popup. Selection is inspection, never a diff base or checkout.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use workspace::branches::{Current, Snapshot};
mod history;

fn popup_id() -> egui::Id {
    egui::Id::new("changes-local-branches")
}
fn history_filter_id() -> egui::Id {
    popup_id().with("history-filter")
}
fn search_id() -> egui::Id {
    popup_id().with("search")
}
fn trigger_id() -> egui::Id {
    popup_id().with("trigger")
}
fn guard_trigger(ctx: &egui::Context) {
    ctx.input_mut(|input| input.events.retain(|event| !matches!(event,
        egui::Event::Key { key: egui::Key::Enter, modifiers, .. } if *modifiers != egui::Modifiers::NONE
    ) && !matches!(event,
        egui::Event::Key { key: egui::Key::Backspace, modifiers, .. } if modifiers.command
    ) && !matches!(event, egui::Event::Key { key: egui::Key::Escape, .. })));
}
#[derive(Clone, PartialEq, Eq)]
struct Owner {
    identity: (PathBuf, String),
    root: PathBuf,
    observed: String,
}
impl Owner {
    fn new(identity: &(PathBuf, String), workspace: &Workspace) -> Option<Self> {
        (workspace.is_git
            && identity.0.as_os_str().len() <= 8192
            && identity.1.len() <= 8192
            && workspace.root.as_os_str().len() <= 8192
            && workspace.branch.len() <= 1024
            && !workspace.branch.chars().any(char::is_control))
        .then(|| Self {
            identity: identity.clone(),
            root: workspace.root.clone(),
            observed: workspace.branch.clone(),
        })
    }
}
struct Pending {
    rx: Receiver<Result<Snapshot, String>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
#[derive(Default)]
pub(super) struct Branches {
    open: bool,
    owner: Option<Owner>,
    pending: Option<Pending>,
    snapshot: Option<Snapshot>,
    error: Option<String>,
    stale: bool,
    demo: bool,
    query: String,
    hits: Vec<usize>,
    selected: usize,
    focus: bool,
    reveal: bool,
    trigger: Option<egui::Id>,
    trigger_rect: Option<egui::Rect>,
    refresh_key: bool,
    refresh_id: Option<egui::Id>,
    rows: Vec<egui::Id>,
    focus_search: bool,
    keys: Vec<egui::Event>,
    history: history::History,
    tabs: [Option<egui::Id>; 2],
    tab_key: Option<bool>, // false branches, true history
    switch_control: Option<egui::Id>,
    switch_key: Option<egui::Id>,
    request_open: bool,
    #[cfg(test)]
    requests: usize,
}
impl Branches {
    pub(super) fn request_open_popup(&mut self) {
        self.request_open = true;
    }
    pub(super) fn cancel(&mut self) {
        *self = Self::default(); // drops delivery, signals active child; no background retry
    }
    fn project(&mut self) {
        let query = self.query.trim().to_lowercase();
        self.hits = self
            .snapshot
            .as_ref()
            .map(|snapshot| {
                snapshot
                    .local
                    .iter()
                    .enumerate()
                    .filter_map(|(n, name)| name.to_lowercase().contains(&query).then_some(n))
                    .collect()
            })
            .unwrap_or_default();
        self.selected = self.selected.min(self.hits.len().saturating_sub(1));
    }
    fn request(&mut self, ctx: &egui::Context, owner: Owner) {
        #[cfg(test)]
        {
            self.requests += 1;
        }
        self.pending = None;
        self.history = Default::default();
        self.owner = Some(owner.clone());
        self.snapshot = None;
        self.hits.clear();
        self.error = None;
        self.stale = false;
        let Some(permit) = permit(ctx) else {
            self.error = Some("A local branch read is still finishing. Refresh to retry.".into());
            return;
        };
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending = Some(Pending {
            rx,
            cancel: cancel.clone(),
        });
        let repaint = ctx.clone();
        if std::thread::Builder::new()
            .name("pui-local-branches".into())
            .spawn(move || {
                let result = workspace::branches::read(&owner.root, &cancel);
                drop(permit);
                if !cancel.load(Ordering::Acquire) {
                    let _ = tx.send(result);
                    repaint.request_repaint();
                }
            })
            .is_err()
        {
            self.pending = None;
            self.error = Some("Cannot start local branch worker. Refresh to retry.".into());
        }
    }
    fn poll(&mut self, owner: Option<Owner>) {
        self.history.poll(owner.clone());
        if self.owner != owner && self.open {
            self.pending = None;
            self.snapshot = None;
            self.hits.clear();
            self.stale = true;
        }
        if self.stale {
            return;
        }
        let result = self
            .pending
            .as_ref()
            .and_then(|pending| match pending.rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(
                    "Local branch worker ended without a result. Refresh to retry.".into(),
                )),
            });
        if let Some(result) = result {
            self.pending = None;
            match result {
                Ok(snapshot) => self.snapshot = Some(snapshot),
                Err(error) => self.error = Some(error),
            }
            self.project();
        }
    }
    fn close(&mut self, ctx: &egui::Context, restore: bool) {
        let trigger = self.trigger;
        let trigger_rect = self.trigger_rect;
        self.cancel();
        self.trigger_rect = trigger_rect;
        egui::Popup::close_id(ctx, popup_id());
        if restore && let Some(trigger) = trigger {
            ctx.memory_mut(|memory| memory.request_focus(trigger));
        }
    }
}
fn bounded_key(event: &egui::Event) -> egui::Event {
    let clipped = |text: &str| text.chars().take(128).collect();
    match event {
        egui::Event::Text(text) => egui::Event::Text(clipped(text)),
        egui::Event::Paste(text) => egui::Event::Paste(clipped(text)),
        egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
            egui::Event::Ime(egui::ImeEvent::Commit(clipped(text)))
        }
        egui::Event::Ime(egui::ImeEvent::Preedit(text)) => {
            egui::Event::Ime(egui::ImeEvent::Preedit(clipped(text)))
        }
        _ => event.clone(),
    }
}
fn keyboard_event(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key { .. }
            | egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Ime(_)
    )
}
pub(super) struct Permit(Arc<AtomicBool>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(super) fn permit(ctx: &egui::Context) -> Option<Permit> {
    let gate = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<AtomicBool>>(popup_id().with("worker"))
            .clone()
    });
    gate.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .ok()
        .map(|_| Permit(gate))
}

impl Changes {
    /// Explicit screenshot fixture only: seeds one bounded snapshot; no worker,
    /// repository inspection, provider call, timer or repeated popup reopening.
    pub(in crate::app) fn demo_branches(
        &mut self,
        ctx: &egui::Context,
        cwd: &std::path::Path,
        session: &str,
        workspace: &Workspace,
    ) {
        self.bind(cwd, session);
        self.branches = Branches {
            open: true,
            demo: true,
            focus: true,
            owner: Owner::new(&self.identity, workspace),
            snapshot: Some(Snapshot {
                current: Current::Local("fixture/main".into()),
                local: ["fixture/main", "fixture/read-only-review", "fixture/日本語"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            }),
            ..Default::default()
        };
        self.branches.project();
        egui::Popup::open_id(ctx, popup_id());
        ctx.memory_mut(|memory| memory.request_focus(search_id()));
    }
    pub(in crate::app) fn close_branches(&mut self, ctx: &egui::Context) {
        self.branches.close(ctx, false);
    }
    pub(super) fn poll_branches(&mut self, workspace: &Workspace) {
        self.branches.poll(Owner::new(&self.identity, workspace));
    }
    pub(super) fn branch_inputs(
        &mut self,
        ctx: &egui::Context,
        visible: bool,
        workspace: &Workspace,
    ) {
        if !visible {
            self.branches.close(ctx, false);
            return;
        }
        if !self.branches.open || !egui::Popup::is_id_open(ctx, popup_id()) {
            self.branches.close(ctx, false);
            // A closed, keyboard-focused trigger owns modified activation too;
            // native clickable widgets otherwise synthesize Cmd-Enter clicks.
            if !egui::Popup::is_any_open(ctx)
                && ctx.memory(|memory| memory.top_modal_layer().is_none())
                && (ctx.memory(|memory| memory.focused()) == Some(trigger_id())
                    || self.branches.trigger_rect.is_some_and(|rect| {
                        ctx.input(|input| {
                            input.pointer.any_click()
                                && input
                                    .pointer
                                    .interact_pos()
                                    .is_some_and(|pos| rect.contains(pos))
                        })
                    }))
            {
                guard_trigger(ctx);
            }
            return;
        }
        self.branches.poll(Owner::new(&self.identity, workspace));
        if ctx.memory(|memory| memory.top_modal_layer().is_some()) {
            self.close_branches(ctx);
            return;
        }
        let branch = &mut self.branches;
        let focused = ctx.memory(|memory| memory.focused());
        let row_focus =
            focused.and_then(|focused| branch.rows.iter().position(|id| *id == focused));
        if !branch.history.active
            && focused != Some(search_id())
            && focused != branch.refresh_id
            && focused != branch.switch_control
            && row_focus.is_none()
            && !branch.tabs.contains(&focused)
        {
            branch.focus_search = true;
            ctx.memory_mut(|memory| memory.request_focus(search_id()));
        }
        if focused.is_some()&&focused==branch.switch_control&&ctx.input(|i|i.events.iter().any(|e|matches!(e,egui::Event::Key{key:egui::Key::Enter|egui::Key::Space,pressed:true,repeat:false,modifiers,..}if *modifiers==egui::Modifiers::NONE))){branch.switch_key=focused;}
        let mut close = false;
        let mut delta = 0isize;
        // Runs before global Stop, approvals/questions, composer and presets.
        // Strip activation keys on every popup subview, not just the search field.
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                match key {
                    egui::Key::Escape => {
                        close |= *pressed;
                        false
                    }
                    egui::Key::Enter => {
                        if *pressed && !repeat && *modifiers == egui::Modifiers::NONE {
                            branch.history.filter_key(focused);
                            branch.history.detail_inputs(focused, *key);
                            if let Some(tab) = focused.and_then(|focused| {
                                branch.tabs.iter().position(|id| *id == Some(focused))
                            }) {
                                branch.tab_key = Some(tab == 1);
                            }
                            branch.refresh_key |=
                                branch.refresh_id.is_some() && focused == branch.refresh_id;
                            if let Some(position) = row_focus {
                                branch.selected = position;
                            } else {
                                branch.focus_search |= !branch.history.active
                                    && focused != branch.refresh_id
                                    && focused != branch.switch_control
                                    && !branch.tabs.contains(&focused);
                            }
                        }
                        false
                    }
                    egui::Key::Backspace if modifiers.command => false,
                    egui::Key::ArrowUp | egui::Key::ArrowDown => {
                        if *pressed && *modifiers == egui::Modifiers::NONE {
                            delta += if *key == egui::Key::ArrowUp { -1 } else { 1 };
                        }
                        false
                    }
                    egui::Key::ArrowLeft | egui::Key::ArrowRight if modifiers.alt => false,
                    egui::Key::Space
                        if focused != Some(search_id()) && focused != Some(history_filter_id()) =>
                    {
                        if *pressed && !repeat && *modifiers == egui::Modifiers::NONE {
                            branch.history.filter_key(focused);
                            branch.history.detail_inputs(focused, *key);
                            if let Some(tab) = focused.and_then(|focused| {
                                branch.tabs.iter().position(|id| *id == Some(focused))
                            }) {
                                branch.tab_key = Some(tab == 1);
                            }
                            if let Some(position) = row_focus {
                                branch.selected = position;
                            }
                            branch.refresh_key |=
                                branch.refresh_id.is_some() && focused == branch.refresh_id;
                        }
                        false
                    }
                    _ => true,
                }
            })
        });
        if focused != Some(search_id()) && focused != Some(history_filter_id()) {
            ctx.input_mut(|input| {
                input
                    .events
                    .retain(|event| !matches!(event, egui::Event::Text(text) if text == " "))
            });
        }
        branch.keys.clear();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                if keyboard_event(event) {
                    if branch.keys.len() < 128 {
                        branch.keys.push(bounded_key(event));
                    }
                    false
                } else {
                    true
                }
            })
        });
        if !branch.history.active && delta != 0 && !branch.hits.is_empty() {
            branch.selected = branch
                .selected
                .saturating_add_signed(delta)
                .min(branch.hits.len() - 1);
            branch.reveal = true;
            branch.focus_search = true;
        }
        if close {
            branch.close(ctx, true);
        }
    }
    pub(super) fn branch_button(&mut self, ui: &mut egui::Ui, workspace: &Workspace) {
        let ctx = ui.ctx().clone();
        let owner = Owner::new(&self.identity, workspace);
        let draft_available = self.branch_draft_available();
        let branch = &mut self.branches;
        branch.history.branch_enabled =
            draft_available && !branch.stale && !branch.demo && branch.owner == owner;
        branch.history.branch_draft = None;
        let label = branch
            .snapshot
            .as_ref()
            .filter(|_| branch.owner == owner && !branch.stale)
            .map(|s| match &s.current {
                Current::Local(name) => name.as_str(),
                Current::Detached => "detached HEAD",
            })
            .unwrap_or(if owner.is_some() {
                &workspace.branch
            } else {
                "Branches"
            });
        let full = format!(
            "Local branches · read-only\nLast observed: {label}\n{}\nPrepare switch fills a draft; review and confirmation are required. Does not choose the Changes diff base.",
            workspace.root.display()
        );
        let colors = theme::palette(&ctx);
        let display_label = format!("{label} ▾");
        let measured = ui.painter().layout_no_wrap(
            display_label.clone(),
            FontId::proportional(11.5),
            colors.text,
        );
        let width = (measured.size().x + 34.0)
            .min((ui.available_width() - 8.0).max(28.0))
            .clamp(28.0, 150.0);
        let (_, rect) = ui.allocate_space(egui::vec2(width, 26.0));
        branch.trigger_rect = Some(rect);
        if ctx.memory(|memory| memory.focused()) == Some(trigger_id())
            || ctx.input(|input| {
                input
                    .pointer
                    .interact_pos()
                    .is_some_and(|pos| rect.contains(pos))
            })
        {
            guard_trigger(&ctx);
        }
        let response = ui
            .interact(rect, trigger_id(), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(full);
        ui.painter().rect_filled(
            rect,
            6,
            if response.hovered() || branch.open {
                colors.hover
            } else {
                colors.surface
            },
        );
        ui.painter().rect_stroke(
            rect,
            6,
            Stroke::new(
                1.0,
                if response.has_focus() {
                    colors.accent
                } else {
                    colors.border
                },
            ),
            egui::StrokeKind::Inside,
        );
        icons::draw(
            ui,
            egui::Rect::from_center_size(
                rect.left_center() + egui::vec2(12.0, 0.0),
                Vec2::splat(13.0),
            ),
            Icon::Branch,
            colors.muted,
        );
        let mut job = egui::text::LayoutJob::simple_singleline(
            display_label,
            FontId::proportional(11.5),
            colors.text,
        );
        job.wrap.max_width = (width - 29.0).max(0.0);
        job.wrap.max_rows = 1;
        let galley = ui.painter().layout_job(job);
        if width > 40.0 {
            ui.painter().galley(
                rect.left_center() + egui::vec2(26.0, -galley.size().y / 2.0),
                galley,
                colors.muted,
            );
        }
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                owner.is_some(),
                "Local branches · read-only",
            )
        });
        #[cfg(test)]
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::new("branch-trigger"),
                (response.id, response.rect),
            )
        });
        if owner.is_none() {
            let unavail_id = egui::Id::new("changes-branches-unavailable-popup");
            let width = (ctx.screen_rect().width() - 32.0).clamp(220.0, 290.0);
            egui::Popup::from_toggle_button_response(&response)
                .id(unavail_id)
                .width(width)
                .frame(prompt_ui::popup(&ctx))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    let inner_w = (width - 20.0).max(1.0);
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if let Some(err) = &workspace.error {
                        ui.add(egui::Label::new(theme::small(ui, err)).wrap());
                        if Self::dropdown_item(
                            ui,
                            unavail_id.with("refresh"),
                            inner_w,
                            "Refresh workspace",
                            None,
                        )
                        .clicked()
                        {
                            self.refresh = true;
                            self.invalidate();
                            egui::Popup::close_id(ui.ctx(), unavail_id);
                        }
                    } else {
                        ui.label(theme::small(ui, "Not a Git repository."));
                        if Self::dropdown_item(
                            ui,
                            unavail_id.with("init"),
                            inner_w,
                            "Initialize Git repository…",
                            None,
                        )
                        .clicked()
                        {
                            self.repo_sheet = Some(RepoSheet::Initialize);
                            egui::Popup::close_id(ui.ctx(), unavail_id);
                        }
                    }
                });
            return;
        }
        let requested_open = std::mem::take(&mut branch.request_open);
        if (response.clicked() || (requested_open && !branch.open)) && owner.is_some() {
            if branch.open && !requested_open {
                branch.close(&ctx, true);
            } else {
                // Pointer-open plus an approval/send chord in the same frame
                // must not reach the underlying entry, presets or composer.
                ctx.input_mut(|input| input.events.retain(|event| !keyboard_event(event)));
                branch.open = true;
                branch.focus = true;
                branch.trigger = Some(response.id);
                branch.request(&ctx, owner.clone().unwrap());
                egui::Popup::open_id(&ctx, popup_id());
                ctx.memory_mut(|memory| memory.request_focus(search_id()));
            }
        }
        if !branch.open {
            return;
        }
        if ctx.memory(|memory| memory.top_modal_layer().is_some()) {
            branch.close(&ctx, false);
            return;
        }
        let mut switch_draft = None;
        let mut quick_switch_now = None;
        let mut open_create_branch = false;
        let switch_key = branch.switch_key.take();
        branch.switch_control = None;
        let width = (ctx.screen_rect().width() - 32.0).clamp(220.0, 290.0);
        egui::Popup::from_response(&response).id(popup_id()).open_memory(None)
            .width(width).layout(Layout::top_down_justified(Align::Min))
            .frame(prompt_ui::popup(&ctx)).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.input_mut(|input| input.events.append(&mut branch.keys));
                let inner_w = (width - 20.0).max(1.0);
                ui.set_width(inner_w);
                prompt_ui::style(ui);
                let active_bg = ui.visuals().selection.bg_fill;
                let selected_tint = egui::Color32::from_rgba_unmultiplied(
                    active_bg.r(),
                    active_bg.g(),
                    active_bg.b(),
                    64,
                );
                egui::ScrollArea::vertical().animated(false).max_height((ctx.screen_rect().height() - 100.0).clamp(80.0, 440.0)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    // 50/50 segmented tab bar matching Design A
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.spacing_mut().interact_size.y = 26.0;
                        let tab_w = ((inner_w - 4.0) / 2.0).max(60.0);
                        let mk_tab = |ui: &mut egui::Ui, label: &str, active: bool| {
                            let text = if active {
                                RichText::new(label)
                                    .size(11.5)
                                    .strong()
                                    .color(egui::Color32::WHITE)
                            } else {
                                RichText::new(label).size(11.5).color(colors.muted)
                            };
                            ui.add_sized(
                                [tab_w, 26.0],
                                egui::Button::new(text)
                                    .fill(if active {
                                        active_bg
                                    } else {
                                        egui::Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(5),
                            )
                        };
                        let branches = mk_tab(ui, "Branches", !branch.history.active);
                        let history = mk_tab(ui, "History", branch.history.active);
                        branch.tabs = [Some(branches.id), Some(history.id)];
                        let tab_key = branch.tab_key.take();
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(popup_id().with("history-tab"), (history.id, history.rect))
                        });
                        if branches.clicked() || tab_key == Some(false) {
                            branch.history.active = false;
                            branch.history.cancel_read();
                            branch.focus = true;
                        }
                        if history.clicked() || tab_key == Some(true) {
                            branch.history.active = true;
                            branch.pending = None;
                            branch.rows.clear();
                            if !branch.history.loaded
                                && !branch.demo
                                && !branch.stale
                                && let Some(owner) = owner.clone()
                            {
                                branch.history.request(&ctx, owner);
                            }
                        }
                    });
                    if branch.demo {
                        ui.add(egui::Label::new(theme::small(ui, "Demo fixture · synthetic local/current names · no repository read")).wrap());
                    }
                    if branch.history.active {
                        branch.rows.clear();
                        branch.history.show(ui, branch.stale, branch.demo);
                    } else {
                        let search = egui::Frame::new()
                            .fill(colors.surface)
                            .stroke(Stroke::new(1.0, colors.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut branch.query)
                                        .frame(false)
                                        .id(search_id())
                                        .char_limit(128)
                                        .desired_width((inner_w - 18.0).max(40.0))
                                        .hint_text("Filter branches…"),
                                )
                            })
                            .inner;
                        if std::mem::take(&mut branch.focus)
                            || std::mem::take(&mut branch.focus_search)
                        {
                            search.request_focus();
                        }
                        if search.changed() {
                            branch.selected = 0;
                            branch.project();
                        }
                        branch.rows.clear();
                        if branch.stale {
                            ui.add(egui::Label::new(theme::small(ui, "Repository or workspace observation changed. Refresh to read this root; no old list is shown.")).wrap());
                        } else if branch.pending.is_some() {
                            ui.label(theme::small(ui, "Reading local branches…"));
                        } else if let Some(error) = &branch.error {
                            ui.add(egui::Label::new(theme::small(ui, error)).wrap());
                        } else if let Some(snapshot) = &branch.snapshot {
                            if snapshot.current == Current::Detached {
                                ui.label(theme::small(ui, "detached HEAD · no local branch selected"));
                            }
                            if branch.hits.is_empty() {
                                ui.label(theme::small(
                                    ui,
                                    if snapshot.local.is_empty() {
                                        "No local branches."
                                    } else {
                                        "No matching local branches."
                                    },
                                ));
                            }
                            for (position, &index) in branch.hits.iter().enumerate() {
                                let name = &snapshot.local[index];
                                let current = snapshot.current == Current::Local(name.clone());
                                let selected = position == branch.selected;
                                let (_, row_rect) =
                                    ui.allocate_space(egui::vec2(inner_w, 28.0));
                                let row = ui
                                    .interact(
                                        row_rect,
                                        popup_id().with(("branch-row", position)),
                                        Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if selected {
                                    ui.painter().rect_filled(row_rect, 5, selected_tint);
                                } else if row.hovered() {
                                    ui.painter().rect_filled(row_rect, 5, colors.hover);
                                }
                                icons::draw(
                                    ui,
                                    egui::Rect::from_center_size(
                                        row_rect.left_center() + egui::vec2(13.0, 0.0),
                                        Vec2::splat(13.0),
                                    ),
                                    Icon::Branch,
                                    if selected { colors.text } else { colors.muted },
                                );
                                let mut job = egui::text::LayoutJob::simple_singleline(
                                    name.clone(),
                                    FontId::proportional(12.0),
                                    colors.text,
                                );
                                job.wrap.max_width =
                                    (inner_w - if current { 78.0 } else { 32.0 }).max(30.0);
                                job.wrap.max_rows = 1;
                                let galley = ui.painter().layout_job(job);
                                ui.painter().galley(
                                    row_rect.left_center()
                                        + egui::vec2(26.0, -galley.size().y / 2.0),
                                    galley,
                                    colors.text,
                                );
                                if current {
                                    ui.painter().text(
                                        row_rect.right_center() - egui::vec2(8.0, 0.0),
                                        egui::Align2::RIGHT_CENTER,
                                        "current",
                                        FontId::proportional(10.5),
                                        colors.muted,
                                    );
                                }
                                branch.rows.push(row.id);
                                if row.clicked() {
                                    branch.selected = position;
                                }
                                if branch.reveal && position == branch.selected {
                                    branch.reveal = false;
                                    row.scroll_to_me(Some(Align::Center));
                                }
                                #[cfg(test)]
                                ctx.data_mut(|data| {
                                    data.insert_temp(
                                        popup_id().with(("row", position)),
                                        (row.id, row.rect),
                                    )
                                });
                            }
                            if let Some(name) =
                                branch.hits.get(branch.selected).map(|&n| &snapshot.local[n])
                            {
                                let enabled = draft_available
                                    && !branch.demo
                                    && !branch.stale
                                    && branch.owner == owner
                                    && snapshot.current != Current::Local(name.clone());
                                if enabled {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .push_id(("branch-switch-now", name), |ui| {
                                                prompt_ui::button(
                                                    ui,
                                                    "Switch branch",
                                                    prompt_ui::Button::Primary,
                                                    true,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            quick_switch_now = Some(name.clone());
                                        }
                                        let prepare = ui
                                            .push_id(("branch-switch-draft", name), |ui| {
                                                prompt_ui::button(
                                                    ui,
                                                    "Prepare switch…",
                                                    prompt_ui::Button::Secondary,
                                                    true,
                                                )
                                            })
                                            .inner;
                                        #[cfg(test)]
                                        ctx.data_mut(|d| {
                                            d.insert_temp(
                                                popup_id().with("branch-switch-draft"),
                                                (prepare.id, prepare.rect, prepare.enabled()),
                                            )
                                        });
                                        branch.switch_control = Some(prepare.id);
                                        if prepare.clicked() || switch_key == Some(prepare.id) {
                                            switch_draft = Some(name.clone());
                                        }
                                    });
                                } else {
                                    #[cfg(test)]
                                    {
                                        let id = ui.make_persistent_id(("branch-switch-draft", name));
                                        ctx.data_mut(|d| {
                                            d.insert_temp(
                                                popup_id().with("branch-switch-draft"),
                                                (id, egui::Rect::NOTHING, false),
                                            )
                                        });
                                        branch.switch_control = Some(id);
                                    }
                                }
                            }
                        }
                    }
                    #[allow(unused_mut)]
                    let mut refresh = std::mem::take(&mut branch.refresh_key);
                    if !branch.history.has_detail() {
                        ui.add_space(2.0);
                        let (sep_rect, _) =
                            ui.allocate_exact_size(egui::vec2(inner_w, 1.0), Sense::hover());
                        ui.painter().rect_filled(sep_rect, 0, colors.border);
                        ui.add_space(2.0);
                        let (_, create_rect) =
                            ui.allocate_space(egui::vec2(inner_w, 28.0));
                        let create_resp = ui
                            .interact(
                                create_rect,
                                popup_id().with("create-or-switch-branch"),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if create_resp.hovered() {
                            ui.painter().rect_filled(create_rect, 5, colors.hover);
                        }
                        ui.painter().text(
                            create_rect.left_center() + egui::vec2(8.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            "+ Create or switch branch…",
                            FontId::proportional(12.0),
                            colors.text,
                        );
                        if create_resp.clicked() {
                            open_create_branch = true;
                        }
                        #[cfg(test)]
                        {
                            let response = ui
                                .push_id("branch-refresh", |ui| {
                                    prompt_ui::button(
                                        ui,
                                        "Refresh",
                                        prompt_ui::Button::Secondary,
                                        !branch.demo
                                            && branch.pending.is_none()
                                            && !branch.history.pending()
                                            && !branch.history.has_detail()
                                            && owner.is_some(),
                                    )
                                })
                                .inner;
                            branch.refresh_id = Some(response.id);
                            refresh |= response.clicked();
                            ctx.data_mut(|data| {
                                data.insert_temp(
                                    popup_id().with("refresh-response"),
                                    (response.id, response.rect),
                                )
                            });
                        }
                    } else {
                        branch.refresh_id = None;
                    }
                    if refresh && !branch.demo && branch.pending.is_none() && !branch.history.pending() && !branch.history.has_detail() && let Some(owner) = owner.clone() {
                        if branch.history.active {branch.stale=false;branch.owner=Some(owner.clone());branch.history.request(&ctx,owner);}
                        else {branch.request(&ctx, owner);}
                    }
                });
                // Agent input/select questions render after Changes and must not
                // receive this popup's editing/preset keys, even after focus theft.
                ui.input_mut(|input| input.events.retain(|event| !keyboard_event(event)));
            });
        let draft = branch.history.branch_draft.take();
        if draft.is_some()
            || switch_draft.is_some()
            || quick_switch_now.is_some()
            || open_create_branch
        {
            branch.close(&ctx, false);
            egui::Popup::close_id(&ctx, popup_id());
            ctx.input_mut(|i| i.events.retain(|e| !keyboard_event(e)));
        }
        if !egui::Popup::is_id_open(&ctx, popup_id()) {
            branch.close(&ctx, false);
        }
        if let Some(name) = quick_switch_now {
            self.start_quick_branch_switch(&ctx, workspace.root.clone(), name);
            ctx.request_repaint();
        }
        if open_create_branch {
            self.repo_sheet = Some(RepoSheet::CreateBranch);
            ctx.request_repaint();
        }
        if let Some(name) = switch_draft {
            self.prepare_branch_switch(name);
            self.repo_sheet = Some(RepoSheet::CreateBranch);
            ctx.request_repaint();
        }
        if let Some(hash) = draft {
            self.prepare_history_branch(hash);
            self.repo_sheet = Some(RepoSheet::CreateBranch);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod interaction_tests;
#[cfg(test)]
mod tests;
