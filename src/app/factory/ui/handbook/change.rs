//! One compare-before-apply path for both handwritten requests and manual controls.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::factory::ui) enum Flag {
    WorkerRestart,
    Relaunch,
    Watch,
    Assigned,
    JiraAuto,
    Checks,
    Conflicts,
    Reviewer,
    PrAuto,
    Protected,
    Findings,
    Critical,
    JobAuto(String),
    JobOn(String),
}
impl Flag {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::WorkerRestart => "Restart a disconnected worker",
            Self::Relaunch => "Resume eligible tasks on relaunch",
            Self::Watch => "Watch Jira status changes",
            Self::Assigned => "Only tickets assigned to me",
            Self::JiraAuto => "Start Jira tasks automatically",
            Self::Checks => "Failing checks",
            Self::Conflicts => "Merge conflicts",
            Self::Reviewer => "Review requests for changes",
            Self::PrAuto => "Start PR tasks automatically",
            Self::Protected => "Review protected-path changes",
            Self::Findings => "Review high or critical findings",
            Self::Critical => "Require human review for critical-risk work",
            Self::JobAuto(_) => "Start job tasks automatically",
            Self::JobOn(_) => "Enable rule",
        }
    }
    fn value<'a>(&self, store: &'a mut FactoryStore) -> Option<&'a mut bool> {
        let t = &mut store.triggers;
        let p = &mut store.policy;
        Some(match self {
            Self::WorkerRestart => &mut p.auto_restart_readonly_worker,
            Self::Relaunch => &mut p.recover_on_relaunch,
            Self::Watch => &mut t.jira.enabled,
            Self::Assigned => &mut t.jira.only_assigned_to_me,
            Self::JiraAuto => &mut t.jira.auto_launch,
            Self::Checks => &mut t.pr_ci_failures_enabled,
            Self::Conflicts => &mut t.pr_merge_conflicts_enabled,
            Self::Reviewer => &mut t.pr_review_changes_enabled,
            Self::PrAuto => &mut t.pr_auto_launch,
            Self::Protected => &mut p.escalate_on_protected_paths,
            Self::Findings => &mut p.escalate_on_high_security_finding,
            Self::Critical => &mut p.require_human_on_critical_risk,
            Self::JobAuto(id) => {
                &mut t
                    .scheduled_rules
                    .iter_mut()
                    .find(|r| r.id == *id)?
                    .auto_launch
            }
            Self::JobOn(id) => &mut t.scheduled_rules.iter_mut().find(|r| r.id == *id)?.enabled,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::factory::ui) enum Doc {
    Brief,
    Arch(PathBuf),
    Policies(PathBuf),
    Stage(PathBuf, Capability),
}
impl Doc {
    pub(super) fn starter(&self) -> String {
        match self {
            Self::Brief => context::default_worker_brief(),
            Self::Arch(_) => context::starter_architecture(),
            Self::Policies(_) => context::default_policies_template(),
            Self::Stage(_, cap) => context::starter_stage(*cap).into(),
        }
    }
    fn value<'a>(&self, s: &'a mut FactoryStore) -> Option<&'a mut String> {
        Some(match self {
            Self::Brief => &mut s.default_worker_brief,
            Self::Arch(repo) => {
                &mut s
                    .contexts
                    .get_mut(&repo.display().to_string())?
                    .architecture
            }
            Self::Policies(repo) => &mut s.contexts.get_mut(&repo.display().to_string())?.policies,
            Self::Stage(repo, cap) => {
                &mut s
                    .contexts
                    .get_mut(&repo.display().to_string())?
                    .capability_recipes
                    .get_mut(cap)?
                    .instructions
            }
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::factory::ui) enum Change {
    Retry(u8),
    Lanes(usize),
    Review(AutonomyMode),
    Toggle(Flag, bool),
    Append(String),
    Restore(Doc),
    Unprotect(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::factory::ui) struct Proposal {
    pub(in crate::app::factory::ui) change: Change,
    before: String,
    /// A preview of a draft-only rule cannot silently become a preview of an auto-start rule.
    auto_starts: bool,
}
impl Change {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Retry(_) => "Retry limit per task",
            Self::Lanes(_) => "Tasks at once",
            Self::Review(_) => "Review policy for new tasks",
            Self::Toggle(flag, _) => flag.label(),
            Self::Append(_) => "Append to the default worker brief",
            Self::Restore(_) => "Restore default",
            Self::Unprotect(_) => "Remove protected path",
        }
    }
    pub(super) fn proposed(&self) -> String {
        match self {
            Self::Retry(n) => n.to_string(),
            Self::Lanes(n) => n.to_string(),
            Self::Review(m) => m.label().into(),
            Self::Toggle(_, v) => on_off(*v).into(),
            Self::Append(text) => text.clone(),
            Self::Restore(_) => "Replace this document with its starter text".into(),
            Self::Unprotect(path) => format!("No longer protect {path}"),
        }
    }
    pub(super) fn preview(&self, s: &mut FactoryStore) -> Option<Proposal> {
        let before = match self {
            Self::Retry(n) if (1..=3).contains(n) && s.policy.recovery_retry_limit != *n => {
                s.policy.recovery_retry_limit.to_string()
            }
            Self::Lanes(n) if (1..=6).contains(n) && *n != s.policy.max_concurrent_lanes => {
                s.policy.max_concurrent_lanes.to_string()
            }
            Self::Review(m) if *m != s.policy.default_autonomy => {
                s.policy.default_autonomy.label().into()
            }
            Self::Toggle(f, v) if *f.value(s)? != *v => on_off(!*v).into(),
            Self::Append(t)
                if !t.trim().is_empty()
                    && !s
                        .default_worker_brief
                        .lines()
                        .any(|line| normalized(line) == normalized(t)) =>
            {
                s.default_worker_brief.clone()
            }
            Self::Restore(d) if *d.value(s)? != d.starter() => d.value(s)?.clone(),
            Self::Unprotect(path) if s.policy.protected_path_globs.contains(path) => path.clone(),
            _ => return None,
        };
        let auto_starts = match self {
            Self::Toggle(Flag::Watch, true) | Self::Toggle(Flag::Assigned, false) => {
                s.triggers.jira.auto_launch
            }
            Self::Toggle(Flag::Checks | Flag::Conflicts | Flag::Reviewer, true) => {
                s.triggers.pr_auto_launch
            }
            Self::Toggle(Flag::JobOn(id), true) => s
                .triggers
                .scheduled_rules
                .iter()
                .any(|r| r.id == *id && r.auto_launch),
            Self::Toggle(Flag::JiraAuto | Flag::PrAuto | Flag::JobAuto(_), true) => true,
            _ => false,
        };
        Some(Proposal {
            change: self.clone(),
            before,
            auto_starts,
        })
    }
    fn needs_confirmation(&self) -> bool {
        match self {
            Self::Toggle(Flag::Protected | Flag::Critical | Flag::Findings, false)
            | Self::Toggle(
                Flag::WorkerRestart
                | Flag::Relaunch
                | Flag::JiraAuto
                | Flag::PrAuto
                | Flag::JobAuto(_),
                true,
            )
            | Self::Unprotect(_)
            | Self::Restore(_) => true,

            Self::Review(m) => *m != AutonomyMode::StageGated,
            _ => false,
        }
    }
}
fn normalized(s: &str) -> String {
    let line = s.trim().trim_start_matches(['#', '-', '*', '>', ' ']);
    let line = line
        .split_once(". ")
        .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(line, |(_, rest)| rest);
    line.replace(['*', '`'], "")
        .trim_end_matches(['.', '?', '!', ' '])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn on_off(v: bool) -> &'static str {
    if v { "On" } else { "Off" }
}
impl Proposal {
    pub(in crate::app::factory::ui) fn summary(&self) -> String {
        let mut summary = match &self.change {
            Change::Append(_) => format!("Keep the existing brief and append:\n{}", self.change.proposed()),
            Change::Restore(_) => "Replace only this document. Existing task snapshots and Pui preferences are unchanged.".into(),
            _ => format!("{}: {} → {}", self.change.label(), self.before, self.change.proposed()),
        };
        if self.auto_starts {
            summary.push_str(". Matching events may start work under the existing task admission policy. This does not approve host actions or release.");
        }
        summary
    }
    pub(super) fn fresh(&self, s: &mut FactoryStore) -> bool {
        self.change.preview(s).as_ref() == Some(self)
    }
}
impl Pui {
    pub(in crate::app::factory::ui) fn handbook_switch(&mut self, ui: &mut egui::Ui, f: Flag) {
        let Some(old) = f.value(&mut self.factory.store).copied() else {
            return;
        };
        let mut new = old;
        settings::compact_setting_row(ui, f.label(), |ui| {
            settings::toggle_switch(ui, &mut new, f.label());
        });
        settings::page_separator(ui);
        if new != old {
            self.request_setting(ui.ctx(), Change::Toggle(f, new));
        }
    }
    pub(in crate::app::factory::ui) fn request_setting(&mut self, ctx: &egui::Context, c: Change) {
        if let Some(p) = c.preview(&mut self.factory.store) {
            self.review_setting(ctx, p);
        }
    }
    pub(super) fn review_setting(&mut self, ctx: &egui::Context, p: Proposal) {
        if self.factory.storage_blocked().is_some() || !p.fresh(&mut self.factory.store) {
            return;
        }
        if p.auto_starts || p.change.needs_confirmation() {
            request_confirm(
                ctx,
                FactoryConfirm::Setting {
                    tab: self.factory.tab,
                    proposal: p,
                },
            );
        } else {
            self.apply_setting(p);
        }
    }
    pub(in crate::app::factory::ui) fn apply_setting(&mut self, p: Proposal) {
        if self.factory.storage_blocked().is_some() || !p.fresh(&mut self.factory.store) {
            return;
        }
        let start_watch = matches!(p.change, Change::Toggle(Flag::Watch, true));
        let rescoped = matches!(p.change, Change::Toggle(Flag::Assigned, _));
        let label = p.change.label();
        let cwd = self.factory_context_repo();
        let s = &mut self.factory.store;
        match p.change {
            Change::Retry(n) => s.policy.recovery_retry_limit = n,
            Change::Lanes(n) => s.policy.max_concurrent_lanes = n,
            Change::Review(m) => s.policy.default_autonomy = m,
            Change::Toggle(f, v) => {
                *f.value(s).expect("revalidated setting") = v;
                if rescoped {
                    s.triggers.jira.primed = false;
                }
                if start_watch {
                    s.triggers.jira.primed = false;
                    s.triggers.jira.repo = Some(cwd.clone());
                }
            }
            Change::Append(t) => {
                if !s.default_worker_brief.is_empty() {
                    s.default_worker_brief.push_str("\n\n");
                }
                s.default_worker_brief.push_str(t.trim());
            }
            Change::Restore(d) => {
                if matches!(&d,Doc::Arch(repo)|Doc::Policies(repo)|Doc::Stage(repo,_) if *repo!=cwd)
                {
                    return;
                }
                *d.value(s).expect("revalidated document") = d.starter();
            }
            Change::Unprotect(path) => s.policy.protected_path_globs.retain(|s| s != &path),
        }
        self.factory.store.record_audit(
            AuditActor::Human,
            "handbook_setting",
            format!("Updated Factory setting: {label}."),
            None,
            None,
            None,
        );
        self.factory.persist();
        self.factory.handbook.proposal = None;
        if self.factory.storage_blocked().is_none() {
            self.factory.handbook.reply = "Change applied.".into();
            if start_watch {
                self.trigger_jira_poll_now();
            }
        }
    }
}
