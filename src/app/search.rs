//! Unified, local Spotlight search; never alters the sidebar's geometry or Pi history.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod attention_order;
#[cfg(test)]
mod attention_tests;
mod catalog;
mod files;
mod index;
#[cfg(test)]
mod tests;
mod view;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Scope {
    #[default]
    All,
    Chats,
    Messages,
    Tasks,
    Settings,
    Commands,
    Files,
}
impl Scope {
    const ALL: [Self; 7] = [
        Self::All,
        Self::Chats,
        Self::Messages,
        Self::Tasks,
        Self::Settings,
        Self::Commands,
        Self::Files,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Chats => "Chats",
            Self::Messages => "Messages",
            Self::Tasks => "Tasks",
            Self::Settings => "Settings",
            Self::Commands => "Commands",
            Self::Files => "Files",
        }
    }
    fn messages(self) -> bool {
        matches!(self, Self::All | Self::Messages)
    }
    fn step(self, forward: bool) -> Self {
        let count = Self::ALL.len();
        let at = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(at + if forward { 1 } else { count - 1 }) % count]
    }
}
#[derive(Clone)]
pub(super) struct Candidate {
    pub title: String,
    pub project: PathBuf,
    pub cwd: PathBuf,
    pub path: Option<PathBuf>,
    pub target: sidebar_tree::Target,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Chat,
    Message,
    Setting,
    File,
    Command,
    Slash,
    Model,
    Provider,
    Job,
    Factory,
}
impl Kind {
    /// The filter that lists every result of this kind.
    fn scope(self) -> Scope {
        match self {
            Self::Chat => Scope::Chats,
            Self::Message => Scope::Messages,
            Self::Setting | Self::Model | Self::Provider => Scope::Settings,
            Self::Command | Self::Slash => Scope::Commands,
            Self::Job | Self::Factory => Scope::Tasks,
            Self::File => Scope::Files,
        }
    }
}
/// Consecutive results of one kind; `total` counts matches left out of All.
struct Group {
    kind: Kind,
    shown: usize,
    total: usize,
}
#[derive(Clone)]
struct Hit {
    candidate: Candidate,
    detail: String,
    kind: Kind,
    message: Option<Locator>,
    attention: Option<attention::SearchEvent>,
    action: Option<catalog::Action>,
}
impl Hit {
    fn same(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.candidate.target == other.candidate.target
            && self.candidate.path == other.candidate.path
            && self.candidate.title == other.candidate.title
            && self.detail == other.detail
            && self.message.as_ref().map(|m| (m.timestamp, m.fingerprint))
                == other.message.as_ref().map(|m| (m.timestamp, m.fingerprint))
    }
}
#[derive(Clone)]
struct Locator {
    role: String,
    timestamp: i64,
    fingerprint: u64,
}
struct Jump {
    path: Option<PathBuf>,
    agent: String,
    target: sidebar_tree::Target,
    message: Locator,
}
#[derive(Default)]
pub(super) struct Search {
    scope: Scope,
    selected: usize,
    hits: Vec<Hit>,
    groups: Vec<Group>,
    scroll_top: bool,
    messages: index::Found,
    files: files::Files,
    rx: Option<Receiver<index::Found>>,
    cancel: Arc<AtomicBool>,
    requested: Option<(String, Scope)>,
    /// What `hits` was built for. Results stay put until this changes or a
    /// background search finishes; chat activity never rebuilds an open list.
    built: Option<(String, Scope, bool)>,
    changed_at: f64,
    jump: Option<Jump>,
    pub(super) notice: Option<String>,
    attention_order: attention_order::Order,
}
impl Search {
    fn cancel(&mut self) {
        self.files.cancel();
        self.cancel_messages();
        self.built = None;
    }
    fn cancel_messages(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.rx = None;
        self.requested = None;
    }
}
impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(super) fn text_fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.chars()
        .take(64 * 1024)
        .collect::<String>()
        .hash(&mut hasher);
    hasher.finish()
}

/// Lower is closer; `None` when some query word is missing.
fn score(title: &str, extra: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let title = title.to_lowercase();
    if title.trim_start_matches('/').starts_with(query) {
        Some(0)
    } else if title.contains(query) {
        Some(1)
    } else if index::matches(&title, query) {
        Some(2)
    } else {
        index::matches(&format!("{title} {extra}"), query).then_some(3)
    }
}

impl Pui {
    /// Explicit in-memory preview; no real history/provider requests.
    pub(in crate::app) fn demo_search_attention(&mut self) {
        if !self.demo {
            return;
        }
        self.demo_attention();
        self.attention.open = false;
        self.search.clear();
        self.spotlight.scope = Scope::Chats;
        self.open_search();
    }
    pub(super) fn search_blocked(&self) -> bool {
        self.attention.open
            || self.changes.review_comments.confirming()
            || self.agents.close_prompt
            || self.tasks.attachment_confirming()
            || self.task_operations_confirming()
            || self.section_view.confirming()
            || self.terminals.confirming_stop()
            || self.history_view.is_open()
            || self.resource_reload.confirming()
            || self.deletion.confirming()
            || self.deletion.in_progress()
            || self.automation.confirming()
            || self.menu.about
            || self.updates.open
            || self.bypass_pending.is_some()
            || !self.state.dialogs.is_empty()
            || self.tasks.search_dialogs_pending()
            || self.transcript.gallery.is_open()
            || self.draft_images.gallery.is_open()
            || (self.settings_open && self.settings_view.navigation_blocked())
    }
    pub(super) fn open_search(&mut self) {
        if self.search_blocked() {
            return;
        }
        if self.quick_entry.is_open() {
            self.quick_entry.close(&self.ctx);
        }
        self.search_open = true;
        // Claim keyboard ownership before composer/terminal render this frame.
        self.ctx
            .memory_mut(|m| m.request_focus(egui::Id::new("spotlight-query")));
        self.focus_search = true;
        self.focus_composer = false;
        self.close_model_popovers();
        self.spotlight.cancel();
        let snapshot = self.search_attention_snapshot();
        self.spotlight.attention_order = attention_order::Order::snapshot(
            self.search_candidates().into_iter().map(|candidate| {
                let event = self.search_attention(&candidate, &snapshot);
                (candidate, event)
            }),
        );
        self.spotlight.messages = Default::default();
        self.spotlight.selected = 0;
        self.spotlight.scroll_top = true;
        self.spotlight.notice = None;
        self.spotlight.changed_at = self.ctx.input(|i| i.time) - 1.0;
        self.files.hide_web();
        egui::Popup::close_all(&self.ctx);
    }
    fn close_search(&mut self) {
        self.search_open = false;
        self.focus_search = false;
        self.search.clear();
        self.spotlight.cancel();
        self.spotlight.hits.clear();
        self.spotlight.groups.clear();
        self.spotlight.scope = Scope::All;
        self.spotlight.attention_order = Default::default();
        self.spotlight.messages = Default::default();
        self.ctx
            .memory_mut(|m| m.surrender_focus(egui::Id::new("spotlight-query")));
        self.ctx.request_repaint();
    }
    pub(super) fn search_inputs(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::P)) {
            self.open_quick_files();
        }
        let shortcut = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K));
        if shortcut && self.search_open {
            self.spotlight.scope = Scope::All;
        }
        if shortcut || (self.focus_search && !self.search_open) {
            self.open_search();
        }
        if self.search_open
            && !self.search_blocked()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.close_search();
        }
    }
    fn search_candidates(&self) -> Vec<Candidate> {
        fn collect(branch: sidebar_tree::Branch, out: &mut Vec<Candidate>) {
            if !branch.hidden {
                out.push(Candidate {
                    title: branch.title,
                    project: branch.project,
                    cwd: branch.cwd,
                    path: branch.path,
                    target: branch.target,
                });
            }
            // Hidden ancestors do not hide independently visible child chats.
            for child in branch.children {
                collect(child, out);
            }
        }
        let mut out = Vec::new();
        for branch in sidebar_tree::forest(self) {
            collect(branch, &mut out);
        }
        if !out.iter().any(|c| {
            matches!(&c.target, sidebar_tree::Target::Agent(id) if id == &self.agents.active)
                || c.path.as_ref().is_some_and(|p| {
                    self.state.session_file.as_deref().is_some_and(|s| {
                        sync::identity(p) == sync::identity(std::path::Path::new(s))
                    })
                })
        }) && (self.state.session_file.is_some() || !self.state.messages.is_empty())
            && self
                .state
                .session_file
                .as_ref()
                .and_then(|s| self.prefs.chats.get(std::path::Path::new(s)))
                .is_none_or(|meta| !meta.hidden)
        {
            out.insert(
                0,
                Candidate {
                    title: self
                        .state
                        .chat_title()
                        .unwrap_or_else(|| "Current conversation".into()),
                    project: self.prefs.cwd.clone(),
                    cwd: self.prefs.cwd.clone(),
                    path: self.state.session_file.as_ref().map(PathBuf::from),
                    target: sidebar_tree::Target::Agent(self.agents.active.clone()),
                },
            );
        }
        out
    }
    fn search_sources(&self, candidates: Vec<Candidate>) -> Vec<index::Source> {
        // Snapshot only a bounded text tail on the UI thread; parsing/matching
        // runs on the worker. No tools, attachments, or full State clones.
        let mut budget = 8 * 1024 * 1024;
        candidates.into_iter().take(512).filter_map(|candidate| {
            let same = |state: &State| candidate.path.as_ref().is_some_and(|path| state.session_file.as_deref().is_some_and(|s| sync::identity(path) == sync::identity(std::path::Path::new(s))));
            let active = same(&self.state) || matches!(&candidate.target, sidebar_tree::Target::Agent(id) if id == &self.agents.active);
            let state = if active { Some(&self.state) } else {
                self.agents.parked.iter().find(|(id, chat)| same(&chat.state) || matches!(&candidate.target, sidebar_tree::Target::Agent(target) if target == *id)).and_then(|(_, chat)| chat.search_state())
            };
            let state = match &candidate.target {
                sidebar_tree::Target::Task(_, Some(run)) => self.tasks.search_state(run).or(state),
                _ => state,
            };
            // Never guess a different window's in-memory selected leaf.
            if candidate.path.as_ref().is_some_and(|p| self.other_window_status(p).is_some()) && state.is_none() { return None; }
            let mut limited = false;
            // Demo mode never reads real sessions. A loaded empty branch stays
            // empty; do not fall back to disk merely because it has no matches.
            let live = state.map(|state| {
                let mut messages = Vec::new();
                let mut local = 2 * 1024 * 1024;
                for message in state.messages.iter().rev().filter(|m| matches!(m.role.as_str(), "user" | "assistant")) {
                    let cost = message.text.len().min(256 * 1024);
                    if cost > budget || cost > local || messages.len() >= 1024 { limited = true; break; }
                    budget -= cost;
                    local -= cost;
                    limited |= message.text.chars().count() > 64 * 1024;
                    if let Some(text) = index::Text::from_message(message) { messages.push(text); }
                }
                messages.reverse();
                messages
            }).or_else(|| self.demo.then(Vec::new));
            Some(index::Source { candidate, live, limited })
        }).collect()
    }
    fn refresh_search(&mut self, ctx: &egui::Context) {
        let scope = self.spotlight.scope;
        if self
            .spotlight
            .built
            .as_ref()
            .is_some_and(|(_, built, _)| *built != scope)
        {
            self.spotlight.files.cancel();
        }
        if scope == Scope::Files {
            self.spotlight.cancel_messages();
            self.spotlight.messages = Default::default();
            if self.refresh_quick_files(ctx) {
                let hits = self.file_hits();
                self.show_hits(vec![(hits, usize::MAX)]);
            }
            self.spotlight.built = Some((String::new(), scope, false));
            return;
        }
        let query = self.search.trim().to_lowercase();
        let mut arrived = false;
        if scope == Scope::All && query.chars().count() >= 2 {
            arrived |= self.refresh_quick_files(ctx);
        } else {
            self.spotlight.files.cancel();
        }
        let key = (query.clone(), scope);
        if self.spotlight.requested.as_ref() != Some(&key) {
            self.spotlight.cancel_messages();
            if query.is_empty() || !scope.messages() {
                self.spotlight.messages = Default::default();
                self.spotlight.requested = Some(key);
            } else {
                // Passages that still match stay visible while the new search runs.
                self.spotlight
                    .messages
                    .hits
                    .retain(|hit| index::matches(&hit.detail, &query));
                if ctx.input(|i| i.time) - self.spotlight.changed_at >= 0.15 {
                    self.spotlight.requested = Some(key);
                    self.start_message_search(ctx, query.clone());
                } else {
                    ctx.request_repaint_after(Duration::from_millis(160));
                }
            }
        }
        match self.spotlight.rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(found)) => {
                self.spotlight.messages = found;
                self.spotlight.rx = None;
                arrived = true;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.spotlight.rx = None,
            _ => {}
        }
        // Chats can still be loading when Search opens during launch.
        let built = (query, scope, self.sessions.is_empty());
        if arrived || self.spotlight.built.as_ref() != Some(&built) {
            self.build_search_hits();
            self.spotlight.built = Some(built);
        }
    }
    fn start_message_search(&mut self, ctx: &egui::Context, query: String) {
        self.spotlight.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.spotlight.cancel.clone();
        let sources = self.search_sources(self.search_candidates());
        let (tx, rx) = mpsc::channel();
        self.spotlight.rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let found = index::search(sources, &query, &cancel);
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(found);
                ctx.request_repaint();
            }
        });
    }
    fn chat_hits(&self, query: &str) -> Vec<(u8, Hit)> {
        let mut chats: Vec<_> = self
            .search_candidates()
            .into_iter()
            .filter_map(|candidate| {
                let project = candidate.project.display().to_string();
                let score = score(&candidate.title, &project, query)?;
                let (rank, event) = self.spotlight.attention_order.get(&candidate);
                Some((score, rank, event, candidate))
            })
            .collect();
        chats.sort_by_key(|(_, rank, event, _)| {
            (
                event.map_or((3, std::cmp::Reverse(0)), |event| event.order()),
                *rank,
            )
        });
        chats
            .into_iter()
            .map(|(score, _, attention, candidate)| {
                let hit = Hit {
                    detail: format!("Chat · {}", sessions::project_name(&candidate.project)),
                    candidate,
                    kind: Kind::Chat,
                    message: None,
                    attention,
                    action: None,
                };
                (score, hit)
            })
            .collect()
    }
    fn build_search_hits(&mut self) {
        let query = self.search.trim().to_lowercase();
        let scope = self.spotlight.scope;
        let all = scope == Scope::All;
        // (best title match, results): in All, the closest matches come first.
        let mut groups: Vec<(u8, Vec<Hit>)> = Vec::new();
        if all || scope == Scope::Chats {
            let chats = self.chat_hits(&query);
            let best = chats.iter().map(|(score, _)| *score).min().unwrap_or(9);
            groups.push((best, chats.into_iter().map(|(_, hit)| hit).collect()));
        }
        // An empty All shows recent chats, not an unasked-for list of settings.
        if !(all && query.is_empty()) {
            let mut entries: Vec<_> = self
                .search_catalog()
                .into_iter()
                .filter(|entry| all || entry.kind.scope() == scope)
                .filter_map(|entry| {
                    let extra = format!("{} {}", entry.context, entry.keywords);
                    Some((score(&entry.title, &extra, &query)?, entry))
                })
                .collect();
            if !query.is_empty() {
                entries.sort_by_key(|(score, _)| *score);
            }
            for kind in [
                Kind::Setting,
                Kind::Command,
                Kind::Slash,
                Kind::Model,
                Kind::Provider,
                Kind::Job,
                Kind::Factory,
            ] {
                let mut best = 9;
                let hits = entries
                    .iter()
                    .filter(|(_, entry)| entry.kind == kind)
                    .map(|(score, entry)| {
                        best = best.min(*score);
                        Hit {
                            candidate: Candidate {
                                title: entry.title.clone(),
                                project: PathBuf::new(),
                                cwd: PathBuf::new(),
                                path: None,
                                target: sidebar_tree::Target::Saved(PathBuf::new()),
                            },
                            detail: entry.context.clone(),
                            kind,
                            message: None,
                            attention: None,
                            action: Some(entry.action.clone()),
                        }
                    })
                    .collect();
                groups.push((best, hits));
            }
        }
        if all && !query.is_empty() {
            groups.sort_by_key(|(best, _)| *best);
        }
        let limit = match scope {
            Scope::All if !query.is_empty() => 5,
            Scope::All => 20,
            Scope::Chats if query.is_empty() => 20,
            _ => usize::MAX,
        };
        let mut groups: Vec<_> = groups.into_iter().map(|(_, hits)| (hits, limit)).collect();
        // These arrive later, so they go last and never push other results down.
        if scope.messages() && !query.is_empty() {
            groups.push((
                self.spotlight.messages.hits.clone(),
                if all { 8 } else { usize::MAX },
            ));
        }
        if all {
            groups.push((self.file_hits(), 5));
        }
        self.show_hits(groups);
    }
    /// Replaces the list, keeping the user's selection on the same result.
    fn show_hits(&mut self, groups: Vec<(Vec<Hit>, usize)>) {
        let search = &mut self.spotlight;
        let selected = (search.selected > 0)
            .then(|| search.hits.get(search.selected).cloned())
            .flatten();
        search.hits.clear();
        search.groups.clear();
        for (hits, limit) in groups {
            let total = hits.len();
            let Some(kind) = hits.first().map(|hit| hit.kind) else {
                continue;
            };
            search.groups.push(Group {
                kind,
                shown: total.min(limit),
                total,
            });
            search.hits.extend(hits.into_iter().take(limit));
        }
        search.selected = selected
            .and_then(|old| search.hits.iter().position(|hit| hit.same(&old)))
            .unwrap_or(search.selected)
            .min(search.hits.len().saturating_sub(1));
    }
    fn activate_search_hit(&mut self, hit: Hit) {
        if self.search_blocked() {
            return;
        }
        if hit.kind == Kind::File {
            self.activate_quick_file(&hit);
            return;
        }
        if let Some(action) = hit.action {
            self.run_search_action(action);
            return;
        }
        if !self.search_candidates().iter().any(|candidate| {
            candidate.target == hit.candidate.target && candidate.path == hit.candidate.path
        }) {
            self.spotlight.notice =
                Some("That conversation was hidden, deleted or is no longer available.".into());
            return;
        }
        if self.open_search_candidate(&hit.candidate) {
            if let Some(message) = hit.message {
                self.spotlight.jump = Some(Jump {
                    path: hit.candidate.path,
                    agent: self.agents.active.clone(),
                    target: hit.candidate.target,
                    message,
                });
            }
            self.close_search();
        } else {
            self.spotlight.notice = Some("That conversation is no longer available.".into());
        }
    }
    pub(super) fn search_jump(&mut self) {
        let Some(jump) = &self.spotlight.jump else {
            return;
        };
        if let sidebar_tree::Target::Task(task, Some(run)) = &jump.target {
            if self.tasks.search_jump(
                task,
                run,
                &jump.message.role,
                jump.message.timestamp,
                jump.message.fingerprint,
            ) {
                self.spotlight.jump = None;
            }
            return;
        }
        let same = match &jump.path {
            Some(path) => {
                self.pending_session.as_ref() == Some(path)
                    || self.state.session_file.as_deref().is_some_and(|p| {
                        sync::identity(path) == sync::identity(std::path::Path::new(p))
                    })
            }
            None => self.agents.active == jump.agent,
        };
        if !same {
            self.spotlight.jump = None;
            return;
        }
        // Wait for canonical full history, not an incomplete preview index.
        if self.loading_chat {
            return;
        }
        let matches: Vec<_> = self
            .state
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                m.role == jump.message.role
                    && m.timestamp == jump.message.timestamp
                    && text_fingerprint(&m.text) == jump.message.fingerprint
            })
            .map(|(index, _)| index)
            .take(2)
            .collect();
        if matches.len() == 1 {
            self.transcript.jump_to_message(matches[0]);
        } else {
            self.state.notice =
                Some("The matching passage is not on this chat's current branch.".into());
        }
        self.spotlight.jump = None;
    }
}
