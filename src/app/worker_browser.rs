//! An explicit, in-memory grant for one worker to inspect one visible page.
use super::*;

const APPROVAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(100);

struct Grant {
    worker: String,
    owner: String,
    url: String,
    owner_session: Option<String>,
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
}

impl Access {
    pub(in crate::app) fn showing(&self) -> bool {
        self.approved.is_some()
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
                    },
                    rpc_id: rpc_id.into(),
                    expires: std::time::Instant::now() + APPROVAL_TIMEOUT,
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
        let key = self
            .files
            .active_browser_key()
            .filter(|key| *key == grant.url)
            .ok_or("The approved page is no longer visible. Ask to navigate to it again.")?;
        let (location, _, loading) = self.files.web().page_info(key);
        if loading && location == grant.url {
            return Err(
                "The approved page is still loading. Try reading again once it is visible.".into(),
            );
        }
        if location != grant.url {
            return Err("The Browser is no longer at the approved URL. If sign-in is needed, ask the user to sign in in Pui’s Browser and return to the approved URL, then retry reading.".into());
        }
        let mut params = webview::automation::parse_read_page_params(request)?;
        params.include_elements = false;
        let key = key.to_owned();
        self.files
            .web_mut()
            .start_scoped_automation_read(worker, rpc_id, &key, params)?;
        self.ctx.request_repaint();
        Ok(())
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
                    && self.files.web().page_info(&grant.url).0 == grant.url
                    && value["url"].as_str() == Some(grant.url.as_str())
                    && value["elements"].as_array().is_none_or(Vec::is_empty)
            });
        grant
            .map(|_| value)
            .ok_or_else(|| "The approved page changed before inspection completed.".into())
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
            }
        }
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
                "Pui will open the approved address in its Browser. The worker can read visible text on that page, including signed-in content. It cannot click, type, or read other pages. Sign in yourself if the site asks.",
                "Cancel",
                "Open page",
            )
            .destructive(false)
            .enabled(owner_selected)
            .width(450.0)
            .show(ctx, |ui| {
                ui.add(egui::Label::new(theme::small(ui, worker)).wrap());
                prompt_ui::note(ui, &grant.url);
                if !owner_selected {
                    prompt_ui::note(ui, "Cancel, then select the chat that launched the worker before requesting browser access again.");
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
            confirmations::Choice::Confirm => self.open_worker_browser(grant),
        };
        self.send_browser_result(&worker, &rpc_id, result);
    }

    fn open_worker_browser(&mut self, grant: Grant) -> Result<Value, String> {
        self.present_preview(&grant.url)?;
        self.files
            .web_mut()
            .navigate_existing(&grant.url, &grant.url);
        if let Some(previous) = self.agents.worker_browser.approved.replace(grant) {
            self.files
                .web_mut()
                .cancel_automation_for_source(&previous.worker);
        }
        self.ctx.request_repaint();
        Ok(json!({"opened": true, "loading": true, "scope": "approved page only"}))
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
        // Replacing the parent's session revokes consent even if the ID and tab stay.
        app.state.session_file = Some("/fixture/different.jsonl".into());
        app.worker_browser_dialog(&ctx);
        assert!(!app.agents.worker_browser.showing());
        assert!(
            app.filter_worker_browser_result(&worker, Ok(json!({"url":page})))
                .is_err()
        );
    }
}
