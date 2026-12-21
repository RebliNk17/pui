//! Clean `pub(in crate::app)` agent read & control API for Pui's built-in Terminal.
//! Parent wires `pui_terminal_list`, `pui_terminal_read`, and `pui_terminal_send` into
//! `src/app/agents.rs` using these exact methods.
use super::*;

const MAX_AGENT_READ_LINES: usize = 200;
const MAX_AGENT_READ_BYTES: usize = 32 * 1024;
const MAX_AGENT_SEND_BYTES: usize = 16 * 1024;

pub(super) fn tab_cwd(tab: &Tab, root: &Path) -> PathBuf {
    if let Some(session) = &tab.session
        && let Ok(state) = session.state.lock()
        && let Ok(cwd) = state.live_cwd.lock()
        && let Some(path) = cwd.as_ref()
    {
        return path.clone();
    }
    root.to_path_buf()
}

impl Terminals {
    fn resolve_tab_ref<'a>(
        &'a self,
        root: &'a Path,
        tab_id: Option<&str>,
    ) -> Result<(&'a Path, &'a Tab), String> {
        if let Some(id) = tab_id.filter(|id| !id.trim().is_empty()) {
            let id = id.trim();
            if let Some(tab) = self
                .projects
                .get(root)
                .and_then(|project| project.tabs.iter().find(|tab| tab.tab_id == id))
            {
                return Ok((root, tab));
            }
            for (project_root, project) in &self.projects {
                if let Some(tab) = project.tabs.iter().find(|tab| tab.tab_id == id) {
                    return Ok((project_root.as_path(), tab));
                }
            }
            return Err(format!("Terminal tab '{id}' not found."));
        }
        self.projects
            .get(root)
            .and_then(Project::active)
            .map(|tab| (root, tab))
            .ok_or_else(|| {
                "No terminal tab is open for this workspace. Call pui_terminal_send or open Terminal first."
                    .into()
            })
    }

    pub(in crate::app) fn agent_list_tabs(&self, root: &Path) -> serde_json::Value {
        let project = self.projects.get(root);
        let active_tab_id = project
            .and_then(Project::active)
            .map(|tab| tab.tab_id.clone());
        let tabs: Vec<serde_json::Value> = project
            .map(|project| {
                project
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(index, tab)| {
                        let cwd = tab_cwd(tab, root);
                        json!({
                            "tab_id": tab.tab_id,
                            "label": format!("Shell {}", tab.label),
                            "shell_number": tab.label,
                            "cwd": cwd.to_string_lossy(),
                            "running": tab.running(),
                            "selected": index == project.selected,
                            "restored": tab.restored,
                            "demo": tab.demo.is_some(),
                            "agent_driving": tab.agent_driving,
                            "agent_paused": tab.agent_paused,
                            "command_blocks": tab.blocks.len(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        json!({
            "open": self.open,
            "root": root.to_string_lossy(),
            "active_tab_id": active_tab_id,
            "tabs": tabs,
        })
    }

    pub(in crate::app) fn agent_read_tab(
        &self,
        root: &Path,
        tab_id: Option<&str>,
        max_lines: usize,
    ) -> Result<serde_json::Value, String> {
        let (tab_root, tab) = self.resolve_tab_ref(root, tab_id)?;
        let max_lines = max_lines.clamp(1, MAX_AGENT_READ_LINES);
        let cwd = tab_cwd(tab, tab_root);
        let recent_blocks: Vec<serde_json::Value> = tab
            .blocks
            .iter()
            .rev()
            .take(10)
            .rev()
            .map(blocks::block_to_json)
            .collect();

        if tab.restored {
            return Ok(json!({
                "tab_id": tab.tab_id,
                "label": format!("Shell {}", tab.label),
                "cwd": cwd.to_string_lossy(),
                "running": false,
                "restored": true,
                "alternate_screen": false,
                "agent_driving": tab.agent_driving,
                "agent_paused": tab.agent_paused,
                "truncated": false,
                "line_count": 0,
                "output": "",
                "command_blocks": recent_blocks,
            }));
        }

        if let Some(session) = &tab.session {
            let mut state = session.state.lock().unwrap();
            let (rows, cols) = state.parser.screen().size();
            let (cursor_row, cursor_col) = state.parser.screen().cursor_position();
            let alternate_screen = state.parser.screen().alternate_screen();
            let exited = state.exited.clone();
            let error = state.error.clone();
            let (lines, truncated) = crate::terminal::extract_recent_lines(
                &mut state.parser,
                max_lines,
                MAX_AGENT_READ_BYTES,
            );
            drop(state);
            let output = lines.join("\n");
            return Ok(json!({
                "tab_id": tab.tab_id,
                "label": format!("Shell {}", tab.label),
                "cwd": cwd.to_string_lossy(),
                "running": tab.running(),
                "restored": false,
                "exited": exited,
                "error": error.or_else(|| tab.error.clone()),
                "alternate_screen": alternate_screen,
                "size": { "rows": rows.get(), "cols": cols.get() },
                "cursor": { "row": cursor_row, "col": cursor_col },
                "agent_driving": tab.agent_driving,
                "agent_paused": tab.agent_paused,
                "truncated": truncated,
                "line_count": lines.len(),
                "output": output,
                "command_blocks": recent_blocks,
            }));
        }

        if let Some(parser) = &tab.demo {
            let screen = parser.screen();
            let (rows, cols) = screen.size();
            let (cursor_row, cursor_col) = screen.cursor_position();
            let (lines, truncated) =
                crate::terminal::extract_visible_lines(screen, max_lines, MAX_AGENT_READ_BYTES);
            let output = lines.join("\n");
            return Ok(json!({
                "tab_id": tab.tab_id,
                "label": format!("Shell {}", tab.label),
                "cwd": cwd.to_string_lossy(),
                "running": false,
                "demo": true,
                "restored": false,
                "alternate_screen": screen.alternate_screen(),
                "size": { "rows": rows.get(), "cols": cols.get() },
                "cursor": { "row": cursor_row, "col": cursor_col },
                "agent_driving": tab.agent_driving,
                "agent_paused": tab.agent_paused,
                "truncated": truncated,
                "line_count": lines.len(),
                "output": output,
                "command_blocks": recent_blocks,
            }));
        }

        Ok(json!({
            "tab_id": tab.tab_id,
            "label": format!("Shell {}", tab.label),
            "cwd": cwd.to_string_lossy(),
            "running": tab.running(),
            "starting": tab.starting.is_some(),
            "restored": false,
            "error": tab.error,
            "alternate_screen": false,
            "agent_driving": tab.agent_driving,
            "agent_paused": tab.agent_paused,
            "truncated": false,
            "line_count": 0,
            "output": "",
            "command_blocks": recent_blocks,
        }))
    }

    pub(in crate::app) fn agent_send_tab(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        tab_id: Option<&str>,
        input: &str,
        submit: bool,
        demo: bool,
    ) -> Result<serde_json::Value, String> {
        if demo {
            return Err("Demo mode: agent cannot send input to a live terminal.".into());
        }
        if input.is_empty() {
            return Err("Terminal input must not be empty.".into());
        }
        if input.len() > MAX_AGENT_SEND_BYTES {
            return Err("Terminal input exceeds maximum length (16 KiB).".into());
        }

        let target_root: PathBuf;
        let target_index: usize;
        if let Some(id) = tab_id.filter(|id| !id.trim().is_empty()) {
            let id = id.trim();
            let found = self
                .projects
                .get(root)
                .and_then(|p| p.tabs.iter().position(|t| t.tab_id == id))
                .map(|idx| (root.to_path_buf(), idx))
                .or_else(|| {
                    self.projects.iter().find_map(|(r, p)| {
                        p.tabs
                            .iter()
                            .position(|t| t.tab_id == id)
                            .map(|idx| (r.clone(), idx))
                    })
                });
            let Some((found_root, idx)) = found else {
                return Err(format!("Terminal tab '{id}' not found."));
            };
            if self.root != found_root {
                capture::clear(ctx);
                self.root = found_root.clone();
                self.confirm_stop = None;
            }
            self.open = true;
            if let Some(project) = self.projects.get_mut(&found_root) {
                project.selected = idx;
            }
            if self
                .projects
                .get(&found_root)
                .and_then(|p| p.tabs.get(idx))
                .is_some_and(|t| t.restored)
            {
                self.activate_restored(ctx, false);
            }
            target_root = found_root;
            target_index = idx;
        } else {
            self.open_for_run(ctx, root, false);
            let Some(project) = self.projects.get(&self.root) else {
                return Err("Could not open a terminal shell for this workspace.".into());
            };
            if project.tabs.is_empty() {
                return Err("Terminal tab limit reached; close a tab to continue.".into());
            }
            target_root = self.root.clone();
            target_index = project.selected;
        }

        let Some(tab) = self
            .projects
            .get_mut(&target_root)
            .and_then(|project| project.tabs.get_mut(target_index))
        else {
            return Err("Target terminal tab is no longer available.".into());
        };

        if tab.agent_paused {
            return Err(
                "User took over control of this terminal tab. Ask the user to resume agent control before sending more input."
                    .into(),
            );
        }
        if tab.demo.is_some() {
            return Err("Demo tab: agent cannot send input to a demo terminal.".into());
        }
        if tab.starting.is_none() && !tab.session.as_ref().is_some_and(Session::running) {
            return Err(
                "The shell in this tab has exited. Start a new terminal tab to continue.".into(),
            );
        }

        let normalized = input.replace("\r\n", "\r").replace('\n', "\r");
        let mut bytes = normalized.as_bytes().to_vec();
        if submit && !bytes.ends_with(b"\r") {
            bytes.push(b'\r');
        }
        let sent_bytes = bytes.len();
        let queued = if let Some(session) = tab.session.as_ref().filter(|s| s.running()) {
            session.send(bytes)?;
            false
        } else {
            tab.pending.extend(bytes);
            true
        };

        tab.agent_driving = true;
        if submit || input.contains('\n') || input.contains('\r') {
            blocks::record_block(tab, input.trim(), blocks::BlockSource::Agent);
        }
        let cwd = tab_cwd(tab, &target_root);
        let result = json!({
            "ok": true,
            "tab_id": tab.tab_id,
            "label": format!("Shell {}", tab.label),
            "cwd": cwd.to_string_lossy(),
            "sent_bytes": sent_bytes,
            "submitted": submit,
            "queued": queued,
            "agent_driving": true,
        });
        ctx.request_repaint();
        Ok(result)
    }

    pub(in crate::app) fn clear_agent_driving(&mut self) {
        for tab in self
            .projects
            .values_mut()
            .flat_map(|project| project.tabs.iter_mut())
        {
            tab.agent_driving = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_list_and_read_work_and_enforce_bounds() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let root = PathBuf::from("/tmp/pui-agent-api");
        let empty = terminals.agent_list_tabs(&root);
        assert_eq!(empty["tabs"].as_array().unwrap().len(), 0);
        assert!(terminals.agent_read_tab(&root, None, 50).is_err());

        terminals.toggle(&ctx, &root, true);
        let tab = terminals
            .projects
            .get_mut(&root)
            .unwrap()
            .active_mut()
            .unwrap();
        tab.demo
            .as_mut()
            .unwrap()
            .process(b"\r\nHELLO_AGENT_LINE\r\n");
        blocks::record_block(tab, "echo HELLO_AGENT_LINE", blocks::BlockSource::User);
        blocks::sync_running_block(tab);

        let listed = terminals.agent_list_tabs(&root);
        let tabs = listed["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0]["tab_id"], "term-1");
        assert_eq!(tabs[0]["label"], "Shell 1");
        assert_eq!(tabs[0]["agent_paused"], false);
        assert_eq!(tabs[0]["command_blocks"], 1);

        let read = terminals
            .agent_read_tab(&root, Some("term-1"), 100)
            .unwrap();
        assert_eq!(read["tab_id"], "term-1");
        assert!(
            read["output"]
                .as_str()
                .unwrap()
                .contains("HELLO_AGENT_LINE")
        );
        assert_eq!(read["command_blocks"].as_array().unwrap().len(), 1);
        assert_eq!(
            read["command_blocks"][0]["command"],
            "echo HELLO_AGENT_LINE"
        );
        assert!(
            terminals
                .agent_read_tab(&root, Some("term-999"), 50)
                .is_err()
        );
    }

    #[test]
    fn agent_send_refuses_demo_and_paused_tabs_and_clears_driving() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let root = PathBuf::from("/tmp/pui-agent-send");

        // Refuses in demo mode.
        assert!(
            terminals
                .agent_send_tab(&ctx, &root, None, "ls", true, true)
                .is_err()
        );

        // Simulate a live starting tab where user clicked Take over (`agent_paused`).
        let (_tx, rx) = mpsc::channel();
        let tab = Tab {
            id: next_tab_id(),
            tab_id: terminals.next_short_tab_id(),
            label: 1,
            starting: Some(rx),
            ..Default::default()
        };
        terminals.projects.insert(
            root.clone(),
            Project {
                tabs: vec![tab],
                selected: 0,
                next_label: 1,
            },
        );
        terminals.root = root.clone();

        // Queued write succeeds while starting and marks agent_driving + records block.
        let sent = terminals
            .agent_send_tab(&ctx, &root, Some("term-1"), "git status", true, false)
            .unwrap();
        assert_eq!(sent["ok"], true);
        assert_eq!(sent["queued"], true);
        assert_eq!(sent["agent_driving"], true);
        let active = terminals.projects[&root].active().unwrap();
        assert!(active.agent_driving);
        assert_eq!(active.pending, b"git status\r");
        assert_eq!(active.blocks.len(), 1);
        assert_eq!(active.blocks[0].source, blocks::BlockSource::Agent);

        // User takes over -> agent_paused blocks further input.
        terminals
            .projects
            .get_mut(&root)
            .unwrap()
            .active_mut()
            .unwrap()
            .agent_paused = true;
        let err = terminals
            .agent_send_tab(&ctx, &root, Some("term-1"), "pwd", true, false)
            .unwrap_err();
        assert!(err.contains("took over"), "{err}");

        // clear_agent_driving resets driving across tabs without erasing user's pause.
        terminals.clear_agent_driving();
        let active = terminals.projects[&root].active().unwrap();
        assert!(!active.agent_driving);
        assert!(active.agent_paused);
    }
}
