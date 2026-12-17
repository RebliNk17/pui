//! `/insights` Session Analytics & Friction Dashboard — mines local Pi `.jsonl`
//! session logs on a background thread to compute spend, token/cache efficiency,
//! model & repo breakdown, tool failure hotspots, and actionable friction recommendations.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ModelStats {
    pub model: String,
    pub turns: usize,
    pub cost_usd: f64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RepoStats {
    pub repo: String,
    pub sessions: usize,
    pub turns: usize,
    pub cost_usd: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ToolStats {
    pub tool: String,
    pub calls: usize,
    pub failures: usize,
    pub sample_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum FrictionAction {
    AddHook {
        name: String,
        tool_matcher: String,
        command: String,
    },
    SaveMemory {
        content: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrictionRecommendation {
    pub title: String,
    pub detail: String,
    pub action_label: String,
    pub action: FrictionAction,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InsightsReport {
    pub sessions_scanned: usize,
    pub total_turns: usize,
    pub total_cost_usd: f64,
    pub total_input_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_output_tokens: u64,
    pub cache_hit_pct: f32,
    pub total_tool_calls: usize,
    pub total_tool_failures: usize,
    pub models: Vec<ModelStats>,
    pub repos: Vec<RepoStats>,
    pub tools: Vec<ToolStats>,
    pub recommendations: Vec<FrictionRecommendation>,
}

/// Scans up to `max_sessions` most recent `.jsonl` sessions under `root` without
/// blocking the UI thread.
pub fn analyze_sessions_in(root: &Path, max_sessions: usize) -> InsightsReport {
    let mut files = Vec::new();
    collect_jsonl(root, &mut files);
    // Sort newest first so analysis prioritizes recent engineering work.
    files.sort_by_key(|p| std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok()));
    files.truncate(max_sessions);

    let mut report = InsightsReport::default();
    let mut by_model: BTreeMap<String, ModelStats> = BTreeMap::new();
    let mut by_repo: BTreeMap<String, RepoStats> = BTreeMap::new();
    let mut by_tool: BTreeMap<String, ToolStats> = BTreeMap::new();

    for path in files {
        let Ok(file) = fs::File::open(&path) else {
            continue;
        };
        report.sessions_scanned += 1;
        let repo_name = infer_repo_name(&path);
        let repo_entry = by_repo
            .entry(repo_name.clone())
            .or_insert_with(|| RepoStats {
                repo: repo_name,
                ..Default::default()
            });
        repo_entry.sessions += 1;

        let mut reader = BufReader::new(file);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let trimmed = line.trim();
            if trimmed.starts_with('{')
                && let Ok(val) = serde_json::from_str::<Value>(trimmed)
            {
                let msg = val.get("message").unwrap_or(&val);
                let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("");
                if role == "assistant" {
                    report.total_turns += 1;
                    repo_entry.turns += 1;

                    let model = msg
                        .get("model")
                        .and_then(|m| m.as_str())
                        .or_else(|| val.get("model").and_then(|m| m.as_str()))
                        .unwrap_or("unknown")
                        .to_owned();
                    let usage = msg.get("usage").or_else(|| val.get("usage"));
                    let cost = usage
                        .and_then(|u| u.get("cost"))
                        .and_then(|c| {
                            c.get("total")
                                .and_then(|t| t.as_f64())
                                .or_else(|| c.as_f64())
                        })
                        .unwrap_or(0.0);
                    let input = usage
                        .and_then(|u| u.get("input").and_then(|v| v.as_u64()))
                        .unwrap_or(0);
                    let cache_read = usage
                        .and_then(|u| u.get("cacheRead").and_then(|v| v.as_u64()))
                        .unwrap_or(0);
                    let output = usage
                        .and_then(|u| u.get("output").and_then(|v| v.as_u64()))
                        .unwrap_or(0);

                    report.total_cost_usd += cost;
                    report.total_input_tokens += input;
                    report.total_cache_read_tokens += cache_read;
                    report.total_output_tokens += output;
                    repo_entry.cost_usd += cost;

                    let ms = by_model.entry(model.clone()).or_insert_with(|| ModelStats {
                        model,
                        ..Default::default()
                    });
                    ms.turns += 1;
                    ms.cost_usd += cost;
                    ms.input_tokens += input;
                    ms.cache_read_tokens += cache_read;
                    ms.output_tokens += output;

                    if let Some(content) = msg.get("content").and_then(|c| c.as_array()) {
                        for item in content {
                            if item.get("type").and_then(|t| t.as_str()) == Some("toolCall")
                                && let Some(name) = item.get("name").and_then(|n| n.as_str())
                            {
                                report.total_tool_calls += 1;
                                let ts =
                                    by_tool.entry(name.to_owned()).or_insert_with(|| ToolStats {
                                        tool: name.to_owned(),
                                        ..Default::default()
                                    });
                                ts.calls += 1;
                            }
                        }
                    }
                } else if role == "toolResult" {
                    let is_err = msg
                        .get("isError")
                        .and_then(|e| e.as_bool())
                        .unwrap_or(false);
                    if is_err {
                        report.total_tool_failures += 1;
                        let name = msg
                            .get("toolName")
                            .and_then(|n| n.as_str())
                            .unwrap_or("unknown")
                            .to_owned();
                        let ts = by_tool.entry(name.clone()).or_insert_with(|| ToolStats {
                            tool: name,
                            ..Default::default()
                        });
                        ts.failures += 1;
                        if ts.sample_error.is_none()
                            && let Some(err_txt) = msg
                                .get("content")
                                .and_then(|c| c.as_array())
                                .and_then(|a| a.first())
                                .and_then(|item| item.get("text").and_then(|t| t.as_str()))
                        {
                            ts.sample_error = Some(err_txt.trim().chars().take(120).collect());
                        }
                    }
                }
            }
            line.clear();
        }
    }

    let denom = report.total_input_tokens + report.total_cache_read_tokens;
    if denom > 0 {
        report.cache_hit_pct = (report.total_cache_read_tokens as f32 / denom as f32) * 100.0;
    }

    let mut models: Vec<_> = by_model.into_values().collect();
    models.sort_by(|a, b| {
        b.cost_usd
            .total_cmp(&a.cost_usd)
            .then_with(|| b.turns.cmp(&a.turns))
    });
    report.models = models;

    let mut repos: Vec<_> = by_repo.into_values().collect();
    repos.sort_by(|a, b| {
        b.cost_usd
            .total_cmp(&a.cost_usd)
            .then_with(|| b.turns.cmp(&a.turns))
    });
    report.repos = repos;

    let mut tools: Vec<_> = by_tool.into_values().collect();
    tools.sort_by(|a, b| {
        b.failures
            .cmp(&a.failures)
            .then_with(|| b.calls.cmp(&a.calls))
    });
    report.tools = tools;

    // Synthesize actionable friction recommendations.
    if let Some(top_fail) = report.tools.first()
        && top_fail.failures >= 3
    {
        report.recommendations.push(FrictionRecommendation {
            title: format!(
                "High `{}` failure rate ({} failures / {} calls)",
                top_fail.tool, top_fail.failures, top_fail.calls
            ),
            detail: top_fail
                .sample_error
                .clone()
                .unwrap_or_else(|| "Repeated tool failures burn tokens and slow turns.".into()),
            action_label: "Save guard memory".into(),
            action: FrictionAction::SaveMemory {
                content: format!(
                    "Avoid repeated `{}` failures — verify arguments and preconditions first.",
                    top_fail.tool
                ),
            },
        });
    }
    if report
        .tools
        .iter()
        .any(|t| matches!(t.tool.as_str(), "edit" | "write") && t.calls >= 10)
    {
        report.recommendations.push(FrictionRecommendation {
            title: "Frequent file edits detected — automate formatting".into(),
            detail: "Install a PostToolUse auto-format hook so formatting never triggers lint failures or extra repair turns.".into(),
            action_label: "Add Rustfmt hook".into(),
            action: FrictionAction::AddHook {
                name: "Rust Auto-Format (from Insights)".into(),
                tool_matcher: "edit|write".into(),
                command: r#"case "$PUI_HOOK_PATH" in *.rs) rustfmt "$PUI_HOOK_PATH" ;; esac"#.into(),
            },
        });
    }
    if report.total_turns >= 20 && report.cache_hit_pct < 50.0 {
        report.recommendations.push(FrictionRecommendation {
            title: format!("Prompt cache hit rate is {:.0}%", report.cache_hit_pct),
            detail: "Reuse chats in the same folder and use /btw side chats for quick tangents instead of mutating active sessions.".into(),
            action_label: "Save workflow reminder".into(),
            action: FrictionAction::SaveMemory {
                content: "Prefer /btw for quick tangents and compact long sessions proactively to keep cache hit rate high.".into(),
            },
        });
    }

    report
}

fn collect_jsonl(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_jsonl(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(p);
        }
    }
}

fn infer_repo_name(path: &Path) -> String {
    let folder = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("workspace");
    let cleaned = folder.trim_matches('-');
    cleaned
        .rsplit('-')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(folder)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insights_mines_jsonl_sessions_computes_cache_hit_and_friction_hotspots() {
        let tmp = std::env::temp_dir().join(format!("pui-insights-test-{}", uuid::Uuid::new_v4()));
        let repo_dir = tmp.join("--Users-dev-acme-app--");
        fs::create_dir_all(&repo_dir).unwrap();
        let session = repo_dir.join("2026-12-14_test.jsonl");
        let lines = [
            r#"{"type":"message","message":{"role":"assistant","model":"gemini-4-neon","usage":{"input":1000,"cacheRead":9000,"output":400,"cost":{"total":0.12}},"content":[{"type":"toolCall","name":"bash"},{"type":"toolCall","name":"edit"}]}}"#,
            r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","isError":true,"content":[{"text":"command exited 1"}]}}"#,
            r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","isError":true,"content":[{"text":"command exited 1"}]}}"#,
            r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","isError":true,"content":[{"text":"command exited 1"}]}}"#,
        ];
        fs::write(&session, lines.join("\n")).unwrap();

        let report = analyze_sessions_in(&tmp, 50);
        assert_eq!(report.sessions_scanned, 1);
        assert_eq!(report.total_turns, 1);
        assert!((report.total_cost_usd - 0.12).abs() < 1e-6);
        assert!((report.cache_hit_pct - 90.0).abs() < 0.1);
        assert_eq!(report.total_tool_failures, 3);
        assert_eq!(report.tools[0].tool, "bash");
        assert!(!report.recommendations.is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }
}
