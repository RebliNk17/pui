//! Where a chat runs, and sending a local chat to the connected cloud host.
//! Sending makes a copy: the local chat, branch and files are never changed.
use super::*;
use crate::{
    remote::{CloudHostConfig, cloud::SentSession},
    teleport,
};

const MAX_LISTED_FILES: usize = 8;

#[derive(Default)]
pub(super) struct Handoff {
    review: Option<Review>,
    sending: Option<Sending>,
}

struct Review {
    host: CloudHostConfig,
    agent: String,
    rx: Option<Receiver<Result<teleport::Handoff, String>>>,
    prepared: Option<Result<teleport::Handoff, String>>,
}

struct Sending {
    host: CloudHostConfig,
    agent: String,
    title: String,
    repo_name: String,
    rx: Receiver<Result<SentSession, String>>,
}

impl Handoff {
    pub(super) fn dialog_open(&self) -> bool {
        self.review.is_some()
    }
    pub(super) fn sending(&self) -> bool {
        self.sending.is_some()
    }
}

impl Pui {
    /// The Local/Remote control exists only once a cloud host is connected.
    pub(super) fn run_location_visible(&self) -> bool {
        !self.side_chat.rendering
            && (self.prefs.remote.cloud_host.is_some() || self.active_cloud_host().is_some())
    }

    fn handoff_blocked(&self) -> Option<&'static str> {
        if self.handoff.sending() {
            Some("Another chat is being sent. Wait for it to finish.")
        } else if self.demo || self.is_mirror() {
            Some("Open this chat in its own window to send it.")
        } else if self.loading_chat || !self.state.ready() || !self.deliveries.is_empty() {
            Some("Wait for the current response to finish, or stop it.")
        } else if self.state.session_file.is_none() || self.state.messages.is_empty() {
            Some("Send a first message, or start a new chat on the cloud host.")
        } else {
            None
        }
    }

    pub(super) fn open_handoff(&mut self) {
        let Some(host) = self.prefs.remote.cloud_host.clone() else {
            return;
        };
        if self.active_cloud_host().is_some() {
            self.state.notice = Some("This chat already runs on the cloud host.".into());
            return;
        }
        if let Some(reason) = self.handoff_blocked() {
            self.state.notice = Some(reason.into());
            return;
        }
        let Some(session) = self.state.session_file.as_ref().map(PathBuf::from) else {
            return;
        };
        let title = self
            .state
            .chat_title()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "Conversation".into());
        let cwd = self.prefs.cwd.clone();
        let agent = self.ensure_agent();
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(teleport::prepare_handoff(&cwd, &session, &title));
            ctx.request_repaint();
        });
        self.handoff.review = Some(Review {
            host,
            agent,
            rx: Some(rx),
            prepared: None,
        });
    }

    pub(super) fn handoff_dialog(&mut self, ctx: &egui::Context) {
        self.poll_handoff();
        let Some(review) = &mut self.handoff.review else {
            return;
        };
        if let Some(rx) = &review.rx {
            match rx.try_recv() {
                Ok(result) => {
                    review.prepared = Some(result);
                    review.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    review.prepared = Some(Err("Reading this chat was interrupted.".into()));
                    review.rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let title = format!("Send this chat to {}?", review.host.name);
        let ready = matches!(review.prepared, Some(Ok(_)));
        let choice = confirmations::Dialog::new(
            "send-chat-to-cloud",
            &title,
            "A copy continues there in its own worktree, in Auto mode. This chat and your local files stay as they are.",
            "Cancel",
            "Send chat",
        )
        .destructive(false)
        .enabled(ready)
        .width(420.0)
        .show(ctx, |ui| {
            let colors = theme::palette(ui.ctx());
            match &review.prepared {
                None => {
                    ui.label(theme::small(ui, "Checking the repository…"));
                }
                Some(Err(error)) => {
                    ui.add(
                        egui::Label::new(RichText::new(error).size(12.0).color(colors.red)).wrap(),
                    );
                }
                Some(Ok(handoff)) => {
                    prompt_ui::note(ui, &handoff_summary(handoff));
                }
            }
        });
        match choice {
            Some(confirmations::Choice::Confirm) if ready => {
                if let Some(Review {
                    host,
                    agent,
                    prepared: Some(Ok(handoff)),
                    ..
                }) = self.handoff.review.take()
                {
                    self.send_handoff(host, agent, handoff);
                }
            }
            Some(_) => self.handoff.review = None,
            None => {}
        }
    }

    fn send_handoff(&mut self, host: CloudHostConfig, agent: String, handoff: teleport::Handoff) {
        let (tx, rx) = mpsc::channel();
        self.state.notice = Some(format!("Sending this chat to {}…", host.name));
        self.handoff.sending = Some(Sending {
            host: host.clone(),
            agent,
            title: handoff.title.clone(),
            repo_name: handoff.repo_name.clone(),
            rx,
        });
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::remote::cloud::send_handoff(&host, &handoff));
            ctx.request_repaint();
        });
    }

    fn poll_handoff(&mut self) {
        let Some(result) = self
            .handoff
            .sending
            .as_ref()
            .and_then(|s| match s.rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Sending was interrupted.".into()))
                }
            })
        else {
            return;
        };
        let Some(sending) = self.handoff.sending.take() else {
            return;
        };
        match result {
            Ok(sent) => self.open_sent_chat(sending, sent),
            Err(error) => {
                self.state.error = Some(format!(
                    "Could not send “{}” to {}. {error}",
                    sending.title, sending.host.name
                ));
            }
        }
    }

    fn open_sent_chat(&mut self, sending: Sending, sent: SentSession) {
        let path = PathBuf::from(&sent.path);
        let project = crate::remote::cloud::project_path_for_cloud_session(
            &sent.cwd,
            &sending.repo_name,
            &sent.cwd,
        );
        // Known immediately, so the chat opens without waiting for the next list refresh.
        self.cloud_session_meta.insert(
            path.clone(),
            CloudSessionMeta {
                host: sending.host.clone(),
                status: "Idle".into(),
                busy: false,
                has_pending_dialog: false,
                cwd: sent.cwd.clone(),
                repo_name: sending.repo_name,
                branch: sent.branch,
            },
        );
        let session = Session {
            path,
            cwd: PathBuf::from(&sent.cwd),
            project,
            title: sending.title.clone(),
            created: Some(std::time::SystemTime::now()),
            modified: std::time::SystemTime::now(),
        };
        self.cloud_sessions.push(session.clone());
        self.merge_sessions();
        if self.agents.active != sending.agent {
            self.state.notice = Some(format!(
                "“{}” now continues on {}. Open it from Sessions.",
                sending.title, sending.host.name
            ));
            return;
        }
        // An unsent message belongs to the chat the user is about to continue.
        let draft = std::mem::take(&mut self.draft);
        let chips = std::mem::take(&mut self.context_chips);
        let images = std::mem::take(&mut self.draft_images);
        self.publish_live();
        self.park_tree();
        self.connect(&self.ctx.clone(), Some(session.path));
        self.ensure_agent();
        self.enter_session_layout();
        self.draft = draft;
        self.context_chips = chips;
        self.draft_images = images;
        self.state.notice = Some(format!("This chat now runs on {}.", sending.host.name));
    }

    /// Local/Remote: a choice in a new chat; in a running local chat, Remote sends a copy.
    pub(super) fn run_location_chip(&mut self, ui: &mut egui::Ui, compact: bool) {
        let cloud = self.active_cloud_host();
        let remote = cloud.is_some();
        let label = Self::run_location_label(remote);
        let host = cloud
            .or_else(|| self.prefs.remote.cloud_host.clone())
            .map(|h| h.name)
            .unwrap_or_else(|| "Cloud".into());
        let tip = if remote {
            format!("Runs on {host}")
        } else {
            "Runs on this computer".to_owned()
        };
        let chip = composer_toolbar::chip(
            ui,
            "composer-location",
            composer_toolbar::Chip {
                icon: if remote { Icon::Cloud } else { Icon::Desktop },
                label,
                a11y: &format!("Runs: {label}"),
                tip: &tip,
                compact,
                highlight: false,
            },
        );
        let blocked = self.handoff_blocked();
        let can_switch = self.new_chat && self.deliveries.is_empty();
        let mut choose = None;
        composer_menu::popup(ui, &chip, 250.0, |ui| {
            let local_tip = (remote && !can_switch)
                .then_some("This chat runs remotely. Start a new chat to work locally.");
            if composer_menu::item(
                ui,
                composer_menu::Item {
                    icon: Icon::Desktop,
                    label: "Local",
                    trailing: "",
                    selected: !remote,
                    disabled: local_tip,
                },
            )
            .clicked()
            {
                choose = Some(false);
            }
            let send = format!("Send this chat to {host}…");
            let remote_label = if remote || can_switch {
                format!("Remote · {host}")
            } else {
                send
            };
            if composer_menu::item(
                ui,
                composer_menu::Item {
                    icon: Icon::Cloud,
                    label: &remote_label,
                    trailing: "",
                    selected: remote,
                    disabled: blocked.filter(|_| !remote && !can_switch),
                },
            )
            .clicked()
            {
                choose = Some(true);
            }
        });
        match choose {
            Some(target) if target != remote && can_switch => {
                let host = target
                    .then(|| self.prefs.remote.cloud_host.clone())
                    .flatten();
                self.set_new_chat_cloud_target(host);
            }
            Some(true) if !remote => self.open_handoff(),
            _ => {}
        }
    }

    pub(super) fn run_location_label(remote: bool) -> &'static str {
        if remote { "Remote" } else { "Local" }
    }
}

fn handoff_summary(handoff: &teleport::Handoff) -> String {
    let short = &handoff.base_commit[..handoff.base_commit.len().min(8)];
    let mut out = format!("{} · {} at {short}", handoff.repo_name, handoff.branch);
    if handoff.files.is_empty() {
        out.push_str("\nNo uncommitted changes.");
        return out;
    }
    let count = handoff.files.len();
    out.push_str(&format!(
        "\n{count} uncommitted {}",
        if count == 1 { "file" } else { "files" }
    ));
    if handoff.untracked > 0 {
        out.push_str(&format!(", {} not tracked by Git", handoff.untracked));
    }
    out.push(':');
    for file in handoff.files.iter().take(MAX_LISTED_FILES) {
        out.push_str(&format!("\n  {file}"));
    }
    if count > MAX_LISTED_FILES {
        out.push_str(&format!("\n  and {} more", count - MAX_LISTED_FILES));
    }
    out
}

#[cfg(test)]
#[path = "remote_handoff_tests.rs"]
mod tests;
