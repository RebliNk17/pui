//! An explicit, in-memory grant for one worker to inspect one visible page.
use super::*;

/// Long enough to notice the request and finish an SSO sign-in. The adapter waits longer.
const USER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(900);

struct Grant {
    worker: String,
    owner: String,
    /// The approved address. It is also the browser tab's key.
    url: String,
    owner_session: Option<String>,
    /// The page the user chose to share. Nothing is readable before that.
    shared: Option<String>,
}

/// A read held until the user has signed in and shared the page.
struct HeldRead {
    worker: String,
    rpc_id: String,
    params: webview::automation::ReadPageParams,
    expires: std::time::Instant,
}

fn same_site(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

/// The query and fragment often choose the document, so any change needs sharing again.
fn same_page(a: &str, b: &str) -> bool {
    a == b
}

struct Request {
    grant: Grant,
    rpc_id: String,
    expires: std::time::Instant,
}

#[derive(Default)]
pub(in crate::app) struct Access {
    pending: Option<Request>,
    approved: Option<Grant>,
    held: Option<HeldRead>,
}

impl Access {
    pub(in crate::app) fn showing(&self) -> bool {
        self.approved.is_some()
    }

    /// What the user has to do before this worker can go on.
    pub(in crate::app) fn waiting_on_user(&self, worker: &str) -> Option<&'static str> {
        if self
            .pending
            .as_ref()
            .is_some_and(|r| r.grant.worker == worker)
        {
            Some("Waiting for you · allow it to open a page")
        } else if self.held.is_some() && self.approved.as_ref().is_some_and(|g| g.worker == worker)
        {
            Some("Waiting for you · sign in if asked, then share the page")
        } else {
            None
        }
    }
}

impl Pui {
    fn worker_can_inspect(&self, worker: &str, owner: &str) -> bool {
        self.agents.nodes.get(worker).is_some_and(|node| {
            node.access == "read-only"
                && !node.stopped
                && !node.settled
                && node.parent.as_deref() == Some(owner)
                && !matches!(node.factory_owner, Some(FactoryWorkerOwner::Refiner))
                && match &node.factory_owner {
                    Some(FactoryWorkerOwner::Stage { run_id, .. }) => {
                        self.agents.factory_runs.get(run_id).is_some_and(|context| {
                            self.factory_dispatch_allowed(node, &context.authority)
                                .is_ok()
                        })
                    }
                    _ => true,
                }
        })
    }

    fn worker_browser_owner_session(&self, owner: &str) -> Option<&str> {
        if self.agents.active == owner {
            self.state.session_file.as_deref()
        } else {
            self.agents.parked.get(owner)?.state.session_file.as_deref()
        }
    }

    fn worker_browser_grant_live(&self, grant: &Grant) -> bool {
        self.worker_can_inspect(&grant.worker, &grant.owner)
            && self.worker_browser_owner_session(&grant.owner) == grant.owner_session.as_deref()
    }

    pub(super) fn worker_browser_request(
        &mut self,
        worker: &str,
        rpc_id: &str,
        request: &Value,
    ) -> Option<Result<Value, String>> {
        let result = match protocol::string(request, "action") {
            "browser_navigate" => {
                let Some(owner) = self.agents.nodes.get(worker).and_then(|node| node.parent.clone()) else {
                    return Some(Err("A browser inspection request needs a live parent chat.".into()));
                };
                if !self.worker_can_inspect(worker, &owner) || self.demo {
                    return Some(Err("This worker has no active browser inspection assignment.".into()));
                }
                let url = match webview::automation::validate_url(protocol::string(request, "url")) {
                    Ok(url) => url,
                    Err(error) => return Some(Err(error)),
                };
                if self.agents.worker_browser.pending.is_some() {
                    return Some(Err("Another browser request is waiting for user approval.".into()));
                }
                self.agents.worker_browser.pending = Some(Request {
                    grant: Grant {
                        worker: worker.into(),
                        owner_session: self.worker_browser_owner_session(&owner).map(str::to_owned),
                        owner,
                        url,
                        shared: None,
                    },
                    rpc_id: rpc_id.into(),
                    expires: std::time::Instant::now() + USER_TIMEOUT,
                });
                self.ctx.request_repaint();
                return None;
            }
            "browser_read" => self.read_worker_browser(worker, rpc_id, request),
            _ => Err("Read-only browser access allows only navigation and visible text. Ask the user to sign in or interact manually.".into()),
        };
        match result {
            Ok(()) => None,
            Err(error) => Some(Err(error)),
        }
    }

    fn read_worker_browser(
        &mut self,
        worker: &str,
        rpc_id: &str,
        request: &Value,
    ) -> Result<(), String> {
        let grant = self
            .agents
            .worker_browser
            .approved
            .as_ref()
            .filter(|grant| grant.worker == worker && self.worker_browser_grant_live(grant))
            .ok_or("No page has been approved for this worker. Call pui_browser_navigate first.")?;
        if self.files.active_browser_key() != Some(grant.url.as_str()) {
            return Err("The approved page is no longer open. Ask to navigate to it again.".into());
        }
        if self.agents.worker_browser.held.is_some() {
            return Err("A read of this page is already waiting for the user.".into());
        }
        let mut params = webview::automation::parse_read_page_params(request)?;
        params.include_elements = false;
        // Sign-in, redirects and slow loads are normal here: wait instead of failing.
        self.agents.worker_browser.held = Some(HeldRead {
            worker: worker.into(),
            rpc_id: rpc_id.into(),
            params,
            expires: std::time::Instant::now() + USER_TIMEOUT,
        });
        self.ctx.request_repaint();
        Ok(())
    }

    /// Starts a held read once its page is shared and loaded.
    fn pump_worker_read(&mut self, ctx: &egui::Context) {
        let access = &self.agents.worker_browser;
        let (Some(grant), Some(held)) = (&access.approved, &access.held) else {
            return;
        };
        let (location, _, loading) = self.files.web().page_info(&grant.url);
        let ready = !loading
            && grant
                .shared
                .as_deref()
                .is_some_and(|shared| same_page(shared, &location));
        let expired = std::time::Instant::now() >= held.expires;
        if !ready && !expired {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
            return;
        }
        let (worker, key) = (grant.worker.clone(), grant.url.clone());
        let Some(held) = self.agents.worker_browser.held.take() else {
            return;
        };
        let result = if ready {
            self.files.web_mut().start_scoped_automation_read(
                &worker,
                &held.rpc_id,
                &key,
                &location,
                held.params,
            )
        } else {
            Err("The user did not share the page in time. Report the page as unread.".into())
        };
        if let Err(error) = result {
            self.send_browser_result(&worker, &held.rpc_id, Err(error));
        }
    }

    /// Shown above the Browser while a worker is waiting for, or reading, a page.
    pub(in crate::app) fn worker_browser_banner(&mut self, ctx: &egui::Context) {
        let Some(grant) = self.agents.worker_browser.approved.as_ref() else {
            return;
        };
        let (location, _, loading) = self.files.web().page_info(&grant.url);
        let on_site = same_site(&grant.url, &location);
        let shared = grant
            .shared
            .as_deref()
            .is_some_and(|page| same_page(page, &location));
        let text = if shared && loading {
            "Shared · waiting for the page to finish loading"
        } else if shared {
            "Shared with the worker · it can read the visible text of this page"
        } else if on_site {
            "Sign in if asked. When the page shows what the worker should read, share it."
        } else {
            "Finish signing in. You can share the page once you are back on the requested site."
        };
        let factory = self.factory.open;
        let (mut share, mut close) = (false, false);
        egui::TopBottomPanel::top("worker-browser-banner").show(ctx, |ui| {
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                let back = if factory {
                    "Back to Factory"
                } else {
                    "Stop sharing"
                };
                close = prompt_ui::text_link(ui, back, Icon::ArrowLeft, true)
                    .on_hover_text("Closes the Browser and ends the worker's access.")
                    .clicked();
                if !shared {
                    share = prompt_ui::button(
                        ui,
                        "Share this page",
                        prompt_ui::Button::Primary,
                        on_site,
                    )
                    .clicked();
                }
                ui.add(egui::Label::new(theme::small(ui, text)).wrap());
            });
            ui.add_space(5.0);
        });
        if share && let Some(grant) = self.agents.worker_browser.approved.as_mut() {
            grant.shared = Some(location);
            ctx.request_repaint();
        }
        if close {
            self.files.close();
        }
    }

    pub(super) fn filter_worker_browser_result(
        &self,
        worker: &str,
        result: Result<Value, String>,
    ) -> Result<Value, String> {
        if self
            .agents
            .nodes
            .get(worker)
            .is_none_or(|node| node.access != "read-only")
        {
            return result;
        }
        let value = result?;
        let grant = self
            .agents
            .worker_browser
            .approved
            .as_ref()
            .filter(|grant| {
                grant.worker == worker
                    && self.agents.active == grant.owner
                    && self.worker_browser_grant_live(grant)
                    && self.files.active_browser_key() == Some(grant.url.as_str())
                    && grant.shared.as_deref().is_some_and(|shared| {
                        same_page(shared, &self.files.web().page_info(&grant.url).0)
                            && value["url"]
                                .as_str()
                                .is_some_and(|url| same_page(shared, url))
                    })
                    && value["elements"].as_array().is_none_or(Vec::is_empty)
            });
        grant
            .map(|_| value)
            .ok_or_else(|| {
                "The page changed while it was being read. Read it again; the user may need to share it again."
                    .into()
            })
    }

    /// Called in the foreground after workers have been polled and their chats restored.
    pub(in crate::app) fn worker_browser_dialog(&mut self, ctx: &egui::Context) {
        if self
            .agents
            .worker_browser
            .approved
            .as_ref()
            .is_some_and(|grant| {
                self.agents.active != grant.owner
                    || !self.worker_browser_grant_live(grant)
                    || self.files.active_browser_key() != Some(grant.url.as_str())
            })
        {
            if let Some(grant) = self.agents.worker_browser.approved.take() {
                self.files
                    .web_mut()
                    .cancel_automation_for_source(&grant.worker);
                if let Some(held) = self.agents.worker_browser.held.take() {
                    self.send_browser_result(
                        &grant.worker,
                        &held.rpc_id,
                        Err("The user closed the page without sharing it. Report the page as unread.".into()),
                    );
                }
            }
        }
        self.pump_worker_read(ctx);
        let Some(request) = self.agents.worker_browser.pending.as_ref() else {
            return;
        };
        let grant = &request.grant;
        let owner_selected = self.agents.active == grant.owner;
        let choice = if !self.worker_browser_grant_live(grant)
            || std::time::Instant::now() >= request.expires
        {
            Some(confirmations::Choice::Cancel)
        } else {
            let worker = &self.agents.nodes[&grant.worker].name;
            confirmations::Dialog::new(
                "worker-browser-page",
                "Let this worker inspect a page?",
                "Pui opens this address in its Browser. Sign in if the site asks, then choose Share this page. The worker can read only the visible text of the page you share. It cannot click, type or open other pages.",
                "Cancel",
                "Open page",
            )
            .destructive(false)
            .width(450.0)
            .show(ctx, |ui| {
                ui.add(egui::Label::new(theme::small(ui, worker)).wrap());
                prompt_ui::note(ui, &grant.url);
                if !owner_selected {
                    prompt_ui::note(ui, "Pui switches to the chat that started this worker.");
                }
            })
        };
        let Some(choice) = choice else {
            ctx.request_repaint_after(
                request
                    .expires
                    .saturating_duration_since(std::time::Instant::now()),
            );
            return;
        };
        let Some(Request { grant, rpc_id, .. }) = self.agents.worker_browser.pending.take() else {
            return;
        };
        let worker = grant.worker.clone();
        let result = match choice {
            confirmations::Choice::Cancel => Err("Browser inspection was cancelled or expired. Do not ask again unless the user requests it.".into()),
            confirmations::Choice::Confirm => {
                if !owner_selected {
                    let factory = self.factory.open;
                    self.view_agent(&grant.owner);
                    self.factory.open = factory;
                }
                self.open_worker_browser(grant)
            }
        };
        self.send_browser_result(&worker, &rpc_id, result);
    }

    fn open_worker_browser(&mut self, grant: Grant) -> Result<Value, String> {
        if self.agents.active != grant.owner {
            return Err("The chat that started this worker could not be opened.".into());
        }
        self.present_preview(&grant.url)?;
        self.files
            .web_mut()
            .navigate_existing(&grant.url, &grant.url);
        if let Some(held) = self.agents.worker_browser.held.take() {
            self.send_browser_result(
                &held.worker,
                &held.rpc_id,
                Err(
                    "The Browser moved to another requested page. Ask to open this page again."
                        .into(),
                ),
            );
        }
        if let Some(previous) = self.agents.worker_browser.approved.replace(grant) {
            self.files
                .web_mut()
                .cancel_automation_for_source(&previous.worker);
        }
        self.ctx.request_repaint();
        Ok(
            json!({"opened": true, "loading": true, "next": "Call pui_browser_read. It waits while the user signs in and shares the page."}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricted_browser_requests_require_an_explicit_page_grant_and_stay_read_only() {
        let ctx = egui::Context::default();
        let mut app = super::super::tests::app(&ctx);
        let owner = app.agents.active.clone();
        let worker = super::super::tests::spawn(&mut app, &owner);
        let page = "https://example.com/evidence?scope=one";
        for action in [
            "browser_read",
            "browser_act",
            "browser_console",
            "browser_screenshot",
        ] {
            assert!(
                app.browser_control_request(&worker, "call", &json!({"action":action}))
                    .unwrap()
                    .is_err()
            );
        }
        assert!(
            app.browser_control_request(
                &worker,
                "invalid",
                &json!({"action":"browser_navigate","url":"file:///tmp/local.html"})
            )
            .unwrap()
            .is_err()
        );
        assert!(
            app.browser_control_request(
                &worker,
                "ask",
                &json!({"action":"browser_navigate","url":page})
            )
            .is_none()
        );
        assert!(!app.files.browser_open());
        assert!(app.agents.worker_browser.approved.is_none());
        let grant = app.agents.worker_browser.pending.take().unwrap().grant;
        assert_eq!(grant.url, page);
        assert_eq!(grant.owner, owner);
        app.open_worker_browser(grant).unwrap();
        assert_eq!(app.files.active_browser_key(), Some(page));
        // A read before sharing waits for the user instead of failing the worker.
        assert!(
            app.browser_control_request(&worker, "read", &json!({"action":"browser_read"}))
                .is_none()
        );
        app.worker_browser_dialog(&ctx);
        assert!(app.agents.worker_browser.held.is_some());
        assert!(
            app.agents
                .worker_browser
                .waiting_on_user(&worker)
                .is_some_and(|text| text.contains("share the page"))
        );
        assert!(
            app.filter_worker_browser_result(&worker, Ok(json!({"url":page,"text":"evidence"})))
                .is_err()
        );
        app.agents.worker_browser.approved.as_mut().unwrap().shared = Some(page.into());
        // Another query, fragment, path or site is another page.
        assert!(!same_page(page, "https://example.com/evidence?scope=two"));
        assert!(!same_page(
            page,
            "https://example.com/evidence?scope=one#row"
        ));
        assert!(!same_page(page, "https://example.com/login"));
        assert!(!same_page(page, "https://example.org/evidence"));
        assert!(
            app.filter_worker_browser_result(&worker, Ok(json!({"url":page,"text":"evidence"})))
                .is_ok()
        );
        assert!(
            app.filter_worker_browser_result(
                &worker,
                Ok(json!({"url":"https://example.com/other","text":"not approved"}))
            )
            .is_err()
        );
        assert!(
            app.browser_control_request(&worker, "act", &json!({"action":"browser_act"}))
                .unwrap()
                .is_err()
        );
        // Opening a page for another worker answers the read that was still waiting.
        app.browser_control_request(&worker, "again", &json!({"action":"browser_read"}));
        let (client, _, sent) = rpc::Client::stub_with_commands();
        app.agents.parked.get_mut(&worker).unwrap().client = Some(client);
        let other = super::super::tests::spawn(&mut app, &owner);
        let other_page = "https://example.com/other";
        app.browser_control_request(
            &other,
            "ask-2",
            &json!({"action":"browser_navigate","url":other_page}),
        );
        let grant = app.agents.worker_browser.pending.take().unwrap().grant;
        app.open_worker_browser(grant).unwrap();
        assert!(app.agents.worker_browser.held.is_none());
        let sent = format!("{:?}", sent.try_iter().collect::<Vec<_>>());
        assert!(sent.contains("again"), "{sent}");
        // Replacing the parent's session revokes consent even if the ID and tab stay.
        app.state.session_file = Some("/fixture/different.jsonl".into());
        app.worker_browser_dialog(&ctx);
        assert!(!app.agents.worker_browser.showing());
        assert!(app.agents.worker_browser.held.is_none());
        assert!(
            app.filter_worker_browser_result(&worker, Ok(json!({"url":page})))
                .is_err()
        );
    }
}
