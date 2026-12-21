//! Pillar 6: Observability, Auditability & Control — immutable audit trail,
//! factory throughput/assurance/cost metrics, and compliance export.
use super::{
    intent::{Capability, Intent, IntentStatus},
    orchestrator::{FactoryRun, RunStatus, StageStatus},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditActor {
    System,
    Agent,
    Human,
}

impl AuditActor {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Agent => "Agent",
            Self::Human => "Human",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: String,
    pub timestamp: u64,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub intent_id: Option<String>,
    #[serde(default)]
    pub capability: Option<Capability>,
    pub actor: AuditActor,
    pub kind: String,
    pub summary: String,
}

#[derive(Clone, Debug, Default)]
pub struct FactoryMetrics {
    pub total_intents: usize,
    pub queued_intents: usize,
    pub active_lanes: usize,
    pub needs_human: usize,
    pub shipped: usize,
    pub failed: usize,
    pub first_pass_assurance_pct: f32,
    pub repair_rate_pct: f32,
    pub avg_lead_time_secs: u64,
    pub total_spend_usd: f64,
    pub today_spend_usd: f64,
    pub active_by_capability: BTreeMap<Capability, usize>,
    pub waiting_by_capability: BTreeMap<Capability, usize>,
    pub bottleneck: Option<Capability>,
}

pub fn compute_metrics(intents: &[Intent], runs: &[FactoryRun], now: u64) -> FactoryMetrics {
    let mut m = FactoryMetrics {
        total_intents: intents.len(),
        queued_intents: intents
            .iter()
            .filter(|i| i.status == IntentStatus::Queued)
            .count(),
        ..Default::default()
    };
    let day_ago = now.saturating_sub(86_400);
    let mut lead_sum = 0u64;
    let mut lead_count = 0u64;
    let mut finished_runs = 0usize;
    let mut first_pass = 0usize;
    let mut repaired = 0usize;

    for run in runs {
        m.total_spend_usd += run.total_cost_usd;
        if run.last_cost_at.unwrap_or(run.started_at) >= day_ago {
            m.today_spend_usd += run.total_cost_usd;
        }
        match run.status {
            RunStatus::Running => {
                m.active_lanes += 1;
                if let Some(cap) = run.current_capability() {
                    *m.active_by_capability.entry(cap).or_default() += 1;
                }
            }
            RunStatus::NeedsHuman => {
                m.active_lanes += 1;
                m.needs_human += 1;
                if let Some(cap) = run.current_capability() {
                    *m.waiting_by_capability.entry(cap).or_default() += 1;
                }
            }
            RunStatus::Shipped => {
                m.shipped += 1;
                finished_runs += 1;
                if run.repairs_used == 0 {
                    first_pass += 1;
                } else {
                    repaired += 1;
                }
                if let Some(end) = run.finished_at
                    && end >= run.started_at
                {
                    lead_sum += end - run.started_at;
                    lead_count += 1;
                }
            }
            RunStatus::Failed => {
                m.failed += 1;
                finished_runs += 1;
                if run.repairs_used > 0 {
                    repaired += 1;
                }
            }
            RunStatus::Queued | RunStatus::Cancelled => {}
        }
    }

    if finished_runs > 0 {
        m.first_pass_assurance_pct = (first_pass as f32 / finished_runs as f32) * 100.0;
        m.repair_rate_pct = (repaired as f32 / finished_runs as f32) * 100.0;
    }
    if lead_count > 0 {
        m.avg_lead_time_secs = lead_sum / lead_count;
    }

    // Bottleneck = capability with the most active + waiting runs.
    let mut best: Option<(Capability, usize)> = None;
    for cap in Capability::ALL {
        let count = m.active_by_capability.get(&cap).copied().unwrap_or(0)
            + m.waiting_by_capability.get(&cap).copied().unwrap_or(0);
        if count > 0 && best.is_none_or(|(_, prev)| count > prev) {
            best = Some((cap, count));
        }
    }
    m.bottleneck = best.map(|(c, _)| c);
    m
}

pub fn export_audit_markdown(
    intents: &[Intent],
    runs: &[FactoryRun],
    audit: &[AuditEvent],
    now: u64,
) -> String {
    let metrics = compute_metrics(intents, runs, now);
    let mut out = String::new();
    out.push_str("# Pui Software Factory — Audit & Telemetry Report\n\n");
    out.push_str(&format!(
        "- **Intents**: {} total ({} queued)\n\
         - **Runs**: {} lanes in use ({} awaiting approval), {} shipped, {} failed\n\
         - **First-pass assurance**: {:.0}% (repair loop rate: {:.0}%)\n\
         - **Spend**: ${:.2} total (${:.2} last 24h)\n\n",
        metrics.total_intents,
        metrics.queued_intents,
        metrics.active_lanes,
        metrics.needs_human,
        metrics.shipped,
        metrics.failed,
        metrics.first_pass_assurance_pct,
        metrics.repair_rate_pct,
        metrics.total_spend_usd,
        metrics.today_spend_usd,
    ));

    out.push_str("## Runs & Evidence Summary (up to 30 recent runs)\n\n");
    for run in runs.iter().take(30) {
        let passed = run
            .stages
            .iter()
            .filter(|s| s.status == StageStatus::Passed)
            .count();
        out.push_str(&format!(
            "### {} (`{}`) — {}\n\
             - Blueprint: `{}` · Stages: {}/{} · Repairs: {} · Cost: ${:.2}\n\
             - Scorecard: Quality={}, Security={}, Architecture={}, Policy={}, Budget={}\n",
            run.intent_title,
            run.id,
            run.status.label(),
            run.blueprint_id,
            passed,
            run.stages.len(),
            run.repairs_used,
            run.total_cost_usd,
            run.evidence.scorecard.quality.status.label(),
            run.evidence.scorecard.security.status.label(),
            run.evidence.scorecard.architecture.status.label(),
            run.evidence.scorecard.policy.status.label(),
            run.evidence.scorecard.budget.status.label(),
        ));
        if let Some(pr) = &run.pr_url {
            out.push_str(&format!("- PR: {pr}\n"));
        }
        if let Some(ov) = &run.evidence.scorecard.override_note {
            if intents
                .iter()
                .any(|i| i.id == run.intent_id && !i.attachments.is_empty())
            {
                out.push_str("- Human override recorded; see the task’s gate history for the operator note.\n");
            } else {
                out.push_str(&format!("- Human Override: {ov}\n"));
            }
        }
        out.push('\n');
    }

    out.push_str(&format!(
        "## Audit log ({} retained events)\n\n",
        audit.len()
    ));
    out.push_str("| Timestamp | Actor | Capability | Kind | Summary |\n");
    out.push_str("|---|---|---|---|---|\n");
    for ev in audit.iter().rev() {
        let cap = ev.capability.map(|c| c.label()).unwrap_or("—");
        out.push_str(&format!(
            "| {} | {} | {} | `{}` | {} |\n",
            ev.timestamp,
            ev.actor.label(),
            cap,
            ev.kind,
            ev.summary.replace('|', "\\|")
        ));
    }
    out
}
