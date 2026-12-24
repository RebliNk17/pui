//! Pi's JSONL protocol, kept separate from the renderer and process transport.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod answers;
mod context;
pub use context::{ContextBreakdown, ContextDetail, ContextItem};
#[cfg(test)]
mod retry_tests;
mod stream;
mod titles;
mod usage;
pub use answers::QuestionAnswers;
pub use titles::{ChatTitle, placeholder as title_placeholder};
pub use usage::PromptUsage;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub text: String,
    pub thinking: String,
    #[serde(default)]
    pub provider: String,
    pub model: String,
    pub error: Option<String>,
    pub tools: Vec<Tool>,
    pub images: Vec<crate::media::Attachment>,
    pub blocks: Vec<Block>,
    pub timestamp: i64,
    pub cost: f64,
    #[serde(default)]
    pub prompt_usage: PromptUsage,
    pub effort: String,
    pub revision: u64,
}

/// UI-only delivery receipt, never part of Pi's canonical messages or model context.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingMessage {
    pub id: String,
    pub text: String,
    pub images: Vec<crate::media::Attachment>,
    pub status: DeliveryStatus,
    pub observed: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryStatus {
    Interrupting,
    Cancelled,
    Handled,
    Sending,
    AwaitingAgent,
    Uncertain,
}
impl DeliveryStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Interrupting => "Interrupting current run…",
            Self::Cancelled => "Not sent · interruption cancelled",
            Self::Handled => "Handled by Pi extension",
            Self::Sending => "Sending to Pi…",
            Self::AwaitingAgent => "Sent to Pi · waiting for agent",
            Self::Uncertain => "Delivery uncertain · not automatically retried",
        }
    }
}
impl PendingMessage {
    pub fn matches(&self, message: &Message) -> bool {
        message.role == "user"
            && self.matches_content(
                crate::transcript::user_display_text(message),
                &message.images,
            )
    }

    pub(crate) fn matches_content(&self, text: &str, images: &[crate::media::Attachment]) -> bool {
        self.text.trim_end() == text.trim_end()
            && self.images.len() == images.len()
            && self.images.iter().zip(images).all(|(a, b)| {
                // Pi normalizes inline images before emitting the canonical user
                // message, so their encoded-byte keys need not survive delivery.
                // Reconciliation uses the occurrence count captured before send;
                // this is receipt matching, never general history deduplication.
                match (&a.file, &b.file) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.path == b.path,
                    _ => false,
                }
            })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Block {
    Text(String),
    Thinking(String),
    Tool(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineVisual {
    pub title: String,
    pub html: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DenialKind {
    AutoMode,
    ClassifierUnavailable,
    Sandbox,
    PolicyRule,
    Guard,
}

impl DenialKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::AutoMode => "Blocked by Auto",
            Self::ClassifierUnavailable => "Classifier unavailable",
            Self::Sandbox => "Blocked by sandbox",
            Self::PolicyRule => "Blocked by mode",
            Self::Guard => "Blocked by guard",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub args: String,
    pub output: String,
    pub failed: bool,
    pub finished: bool,
    pub path: String,
    pub command: String,
    pub diff: String,
    pub added: usize,
    pub removed: usize,
    pub duration_ms: Option<u64>,
    pub code: String,
    pub children: Vec<Tool>,
    #[serde(default)]
    pub answers: Option<QuestionAnswers>,
    #[serde(default)]
    pub images: Vec<crate::media::Attachment>,
    #[serde(default)]
    pub visual: Option<InlineVisual>,
    #[serde(default)]
    pub open_target: Option<String>,
    #[serde(default)]
    pub open_queued: bool,
    #[serde(default)]
    pub workflow_id: Option<String>,
    #[serde(default)]
    pub workflow_title: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub agent_title: Option<String>,
    #[serde(default)]
    pub denial_kind: Option<DenialKind>,
    #[serde(default)]
    pub denial_reason: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub context_window: u64,
    pub input_cost: f64,
    pub output_cost: f64,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub rank: Option<i64>,
}

impl Model {
    fn from_json(value: &Value) -> Self {
        Self {
            id: string(value, "id").into(),
            name: string(value, "name").into(),
            provider: string(value, "provider").into(),
            context_window: value["contextWindow"].as_u64().unwrap_or_default(),
            input_cost: value["cost"]["input"].as_f64().unwrap_or_default(),
            output_cost: value["cost"]["output"].as_f64().unwrap_or_default(),
            label: value["label"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            rank: value["rank"].as_i64(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HistoryPoint {
    #[serde(default)]
    pub role: String,
    #[serde(rename = "entryId")]
    pub entry_id: String,
    pub text: String,
    pub timestamp: i64,
    #[serde(rename = "imageCount")]
    pub image_count: usize,
    #[serde(rename = "codeReason")]
    pub code_reason: Option<String>,
    /// None means unknown (including older adapters), never "no changes".
    #[serde(default, rename = "fileChanges")]
    pub file_changes: Option<usize>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SlashCommand {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub messages: Vec<Message>,
    pub pending_messages: Vec<PendingMessage>,
    pub history_points: Vec<HistoryPoint>,
    pub models: Vec<Model>,
    /// Cached metadata is display-only until Pi refreshes it.
    pub models_cached: bool,
    pub model_hint: String,
    #[serde(skip)]
    pub model_cache_key: Option<u64>,
    pub commands: Vec<SlashCommand>,
    pub model: String,
    pub model_name: String,
    pub provider: String,
    pub thinking: String,
    pub levels: Vec<String>,
    pub session_file: Option<String>,
    pub session_name: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub title: Option<ChatTitle>,
    #[serde(skip)]
    pub title_request: Option<String>,
    pub busy: bool,
    pub(crate) run_observed: bool,
    /// Live provider retry state only; raw error text stays out of status labels.
    #[serde(default)]
    pub retrying: bool,
    #[serde(skip)]
    pub(crate) stream: Option<stream::Stream>,
    pub compacting: bool,
    pub permission_classifier: Option<String>,
    pub permission_classifier_models: Vec<Model>,
    pub permission_mode: Option<String>,
    pub permission_cost: f64,
    pub compaction_settings_error: Option<String>,
    pub compact_percent: Option<u32>,
    /// Token limit from /autocompact when one applies to this chat and model.
    pub compact_tokens: Option<u64>,
    pub pending: bool,
    pub cost: f64,
    pub context_tokens: Option<f64>,
    pub context_breakdown: Option<ContextBreakdown>,
    pub context_window: f64,
    pub tokens: Value,
    pub transcript_revision: u64,
    pub prose_revision: u64,
    pub outputs_revision: u64,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub restart_notice: String,
    pub diagnostics: Vec<String>,
    pub dialogs: std::collections::VecDeque<Value>,
}

pub fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

pub fn content_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    content
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| match string(b, "type") {
                    "text" => b["text"].as_str().map(str::to_owned),
                    "image" => None,
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default()
}

impl Message {
    pub fn from_json(value: &Value) -> Self {
        // A compaction is a display boundary, never assistant prose or an
        // expandable summary. Also sanitize legacy compacted-context responses.
        if matches!(string(value, "role"), "compaction" | "compactionSummary") {
            return Self {
                role: "compaction".into(),
                timestamp: value["timestamp"].as_i64().unwrap_or_default(),
                ..Default::default()
            };
        }
        let mut message = Self {
            role: string(value, "role").to_owned(),
            text: content_text(&value["content"]),
            images: crate::media::attachments(&value["content"]),
            provider: string(value, "provider").to_owned(),
            model: string(value, "model").to_owned(),
            error: value["errorMessage"].as_str().map(str::to_owned),
            timestamp: value["timestamp"].as_i64().unwrap_or_default(),
            cost: value["usage"]["cost"]["total"].as_f64().unwrap_or_default(),
            prompt_usage: PromptUsage::from_json(&value["usage"]),
            effort: string(value, "thinkingLevel").to_owned(),
            ..Default::default()
        };
        if message.role == "user" {
            if let Some((_, files)) =
                crate::media::file_manifest(crate::transcript::user_display_text(&message))
            {
                message
                    .images
                    .extend(files.into_iter().map(crate::media::Attachment::from_file));
            }
        }
        if let Some(blocks) = value["content"].as_array() {
            for block in blocks {
                match string(block, "type") {
                    "text" => message
                        .blocks
                        .push(Block::Text(string(block, "text").into())),
                    "thinking" => {
                        message.thinking.push_str(string(block, "thinking"));
                        message
                            .blocks
                            .push(Block::Thinking(string(block, "thinking").into()));
                    }
                    "toolCall" => {
                        let mut tool = Tool {
                            id: string(block, "id").into(),
                            name: string(block, "name").into(),
                            ..Default::default()
                        };
                        tool.set_args(&block["arguments"]);
                        message.blocks.push(Block::Tool(tool.id.clone()));
                        message.tools.push(tool);
                    }
                    _ => {}
                }
            }
        }
        if message.role == "branchSummary" {
            message.text = string(value, "summary").to_owned();
        }
        if message.role == "bashExecution" {
            message.text = format!(
                "```sh\n{}\n```\n```text\n{}\n```",
                string(value, "command"),
                string(value, "output")
            );
        }
        message
    }
}

impl State {
    pub fn add_diagnostic(&mut self, text: String) {
        if !text.is_empty() && !self.diagnostics.contains(&text) {
            if self.diagnostics.len() >= 20 {
                self.diagnostics.remove(0);
            }
            self.diagnostics.push(text);
        }
    }
    pub fn reconcile_pending_messages(&mut self) {
        self.pending_messages.retain(|pending| {
            matches!(
                pending.status,
                DeliveryStatus::Interrupting | DeliveryStatus::Cancelled | DeliveryStatus::Handled
            ) || self.messages.iter().filter(|m| pending.matches(m)).count() <= pending.observed
        });
    }
    pub fn ready(&self) -> bool {
        !self.busy && !self.pending && !self.compacting
    }

    pub fn chat_title(&self) -> Option<String> {
        if let Some(title) = self.assigned_title() {
            return Some(title.into());
        }
        if self.title_request.is_some() {
            return None;
        }
        if !self.session_name.trim().is_empty()
            && !matches!(
                self.session_name.as_str(),
                "Untitled session" | "New conversation" | "Opening chat…"
            )
        {
            return Some(self.session_name.clone());
        }
        // A projected history after compaction is not the initial request.
        if self.session_file.is_some() || self.messages.iter().any(|m| m.role == "compaction") {
            return None;
        }
        self.messages
            .iter()
            .find(|message| message.role == "user")
            .and_then(|message| {
                crate::sessions::initial_title(crate::transcript::user_display_text(message))
                    .or_else(|| (!message.images.is_empty()).then(|| "Image attachment".into()))
            })
    }

    pub fn tool_mut(&mut self, id: &str) -> Option<&mut Tool> {
        for message in self.messages.iter_mut().rev() {
            for tool in &mut message.tools {
                if tool.id == id {
                    return Some(tool);
                }
                if let Some(child) = tool.children.iter_mut().find(|t| t.id == id) {
                    return Some(child);
                }
            }
        }
        None
    }

    pub fn apply(&mut self, event: Value) {
        let history = matches!(string(&event, "command"), "get_messages" | "get_entries");
        if event["type"] == "message_end" || history {
            self.prose_revision = self.prose_revision.wrapping_add(1);
        }
        if event["type"] == "tool_execution_end" || history {
            self.outputs_revision = self.outputs_revision.wrapping_add(1);
        }
        if matches!(
            string(&event, "type"),
            "message_start"
                | "message_update"
                | "message_end"
                | "tool_execution_start"
                | "tool_execution_update"
                | "tool_execution_end"
        ) || history
        {
            self.transcript_revision = self.transcript_revision.wrapping_add(1);
        }
        if event["type"] == "extension_ui_request" && event["method"] == "setStatus" {
            if let Ok(value) = serde_json::from_str::<Value>(string(&event, "statusText")) {
                match string(&event, "statusKey") {
                    "pui-questions" => {
                        if let Some(closed) = value["closed"].as_str() {
                            self.dialogs.retain(|d| {
                                if d["method"] != "input" || d["title"] != "Pui questions" {
                                    return true;
                                }
                                serde_json::from_str::<Value>(string(d, "placeholder"))
                                    .map(|p| p["request_id"] != closed)
                                    .unwrap_or(true)
                            });
                        }
                        return;
                    }
                    "pui-history" => {
                        if self.session_file.is_none()
                            || value["sessionFile"].as_str() == self.session_file.as_deref()
                        {
                            self.history_points =
                                serde_json::from_value(value["points"].clone()).unwrap_or_default();
                        }
                        return;
                    }
                    "pui-permissions" => {
                        let mode = value["mode"].as_str().map(str::to_owned);
                        if self.permission_mode.is_some() && self.permission_mode != mode {
                            self.dialogs.retain(|d| {
                                !((d["method"] == "confirm"
                                    && string(d, "title").starts_with("Allow ")
                                    && string(d, "message")
                                        .ends_with("\n\nApprove this call only."))
                                    || (d["method"] == "select"
                                        && string(d, "title").starts_with("Allow ")
                                        && string(d, "title")
                                            .ends_with("\n\nApprove this exact action.")
                                        && d["options"]
                                            == json!([
                                                "Allow once",
                                                "Always allow this exact action (this chat)",
                                                "Deny"
                                            ])))
                            });
                        }
                        self.permission_mode = mode;
                        self.permission_classifier =
                            value["classifier"].as_str().map(str::to_owned);
                        if let Some(models) = value["classifierModels"].as_array() {
                            self.permission_classifier_models =
                                models.iter().map(Model::from_json).collect();
                        }
                        self.permission_cost = value["classifierCost"].as_f64().unwrap_or(0.0);
                        return;
                    }
                    "pui-context" => {
                        self.apply_context(&value);
                        return;
                    }
                    "pui-initial-title" => {
                        self.title_status(&value);
                        return;
                    }
                    "pui-compaction" => {
                        self.compacting = value["working"] == true;
                        self.compact_percent = value["percent"]
                            .as_u64()
                            .filter(|p| (50..=95).contains(p))
                            .map(|p| p as u32);
                        self.compact_tokens = value["limitTokens"].as_u64().filter(|t| *t > 0);
                        self.compaction_settings_error = value["error"].as_str().map(str::to_owned);
                        return;
                    }
                    _ => {}
                }
            }
        }
        match string(&event, "type") {
            "response" => {
                if event["success"] == false {
                    self.error = Some(string(&event, "error").to_owned());
                    if string(&event, "command") == "prompt" {
                        self.pending = false;
                    }
                    return;
                }
                let data = &event["data"];
                match string(&event, "command") {
                    "get_state" => {
                        self.model_hint.clear();
                        self.model = string(&data["model"], "id").to_owned();
                        self.model_name = string(&data["model"], "name").into();
                        self.provider = string(&data["model"], "provider").into();
                        self.thinking = string(data, "thinkingLevel").to_owned();
                        if !self.pending {
                            self.busy = self.run_observed || data["isStreaming"] == true;
                        }
                        self.compacting = data["isCompacting"] == true;
                        self.session_name = string(data, "sessionName").to_owned();
                        let session_file = data["sessionFile"].as_str().map(str::to_owned);
                        if self.session_file.is_some() && self.session_file != session_file {
                            self.context_breakdown = None;
                            self.retrying = false;
                            self.title_request = None;
                        }
                        if !self.busy {
                            self.retrying = false;
                        }
                        self.session_file = session_file;
                        self.session_id = data["sessionId"].as_str().map(str::to_owned);
                    }
                    "get_entries" => {
                        self.stream = None;
                        self.messages = crate::history::from_entries(
                            data["entries"]
                                .as_array()
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
                            data["leafId"].as_str(),
                        );
                    }
                    "get_messages" => {
                        self.stream = None;
                        self.messages = parse_history(
                            data["messages"]
                                .as_array()
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
                        );
                        self.reconcile_pending_messages();
                    }
                    "get_commands" => {
                        self.commands = data["commands"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| serde_json::from_value(v.clone()).ok())
                            .collect();
                    }
                    "set_model" => {
                        // Pi acknowledgments are authoritative. Keep the old model
                        // and effort options if a selection is rejected.
                        self.model = string(data, "id").to_owned();
                        self.model_name = string(data, "name").to_owned();
                        self.provider = string(data, "provider").to_owned();
                        self.levels.clear();
                    }
                    "get_available_models" => {
                        self.models_cached = false;
                        self.models = data["models"]
                            .as_array()
                            .map(|models| models.iter().map(Model::from_json).collect())
                            .unwrap_or_default();
                    }
                    "get_available_thinking_levels" => {
                        self.levels = data["levels"]
                            .as_array()
                            .map(|l| {
                                l.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                    }
                    "get_session_stats" => {
                        self.cost = data["cost"].as_f64().unwrap_or(0.0);
                        self.tokens = data["tokens"].clone();
                        self.context_tokens = data["contextUsage"]["tokens"].as_f64();
                        self.context_window = data["contextUsage"]["contextWindow"]
                            .as_f64()
                            .unwrap_or(0.0);
                    }
                    "prompt" => {
                        // A fast run may already have settled before command acceptance arrives.
                        if self.pending && string(data, "disposition") == "started" {
                            self.busy = true;
                        }
                        self.pending = false;
                    }
                    "new_session" | "switch_session" if data["cancelled"] == true => {
                        self.notice = Some("Session change cancelled by an extension.".into())
                    }
                    _ => {}
                }
            }
            "agent_start" => {
                self.run_observed = true;
                self.busy = true;
                self.pending = false;
            }
            // agent_end is NOT idle: retries and compaction can still follow.
            "agent_settled" => {
                self.stream = None;
                self.dialogs
                    .retain(|d| d["method"] != "input" || d["title"] != "Pui questions");
                self.run_observed = false;
                self.retrying = false;
                self.busy = false;
                self.pending = false;
            }
            "compaction_start" => {
                self.retrying = false;
                self.compacting = true;
                self.context_breakdown = None;
            }
            "compaction_end" => {
                self.compacting = false;
                if let Some(error) = event["errorMessage"].as_str() {
                    self.error = Some(error.into());
                }
            }
            "message_start" => {
                let raw = &event["message"];
                let role = string(raw, "role");
                if role == "assistant" {
                    // A real response has started; a retry attempt may still be
                    // in flight, but we are no longer waiting on its backoff.
                    self.retrying = false;
                    self.stream = Some(stream::Stream::new(raw.clone()));
                }
                if matches!(role, "user" | "assistant")
                    || (role == "custom" && raw["display"] != false)
                {
                    self.messages.push(Message::from_json(raw));
                }
            }
            "message_update" => {
                let update = &event["assistantMessageEvent"];
                if let Some(message) = self.messages.last_mut().filter(|m| m.role == "assistant") {
                    message.revision = message.revision.wrapping_add(1);
                    // Pi snapshots already include this event's delta. A shallow
                    // message_start snapshot can even contain the first token.
                    // Replace from the authoritative snapshot, never append it twice.
                    if event["message"]["role"] == "assistant"
                        && event["message"]["content"].is_array()
                    {
                        if let Some(stream) = self.stream.as_mut() {
                            stream.snapshot(&event["message"]);
                        }
                        stream::replace(message, Message::from_json(&event["message"]));
                    } else if update["contentIndex"].as_u64().is_some() {
                        if let Some(snapshot) = self
                            .stream
                            .as_mut()
                            .and_then(|s| s.apply(update, &event["usage"]))
                        {
                            stream::replace(message, snapshot);
                        }
                    } else {
                        match string(update, "type") {
                            "text_delta" => {
                                message.text.push_str(string(update, "delta"));
                                match message.blocks.last_mut() {
                                    Some(Block::Text(text)) => {
                                        text.push_str(string(update, "delta"))
                                    }
                                    _ => message
                                        .blocks
                                        .push(Block::Text(string(update, "delta").into())),
                                }
                            }
                            "thinking_delta" => {
                                message.thinking.push_str(string(update, "delta"));
                                match message.blocks.last_mut() {
                                    Some(Block::Thinking(text)) => {
                                        text.push_str(string(update, "delta"))
                                    }
                                    _ => message
                                        .blocks
                                        .push(Block::Thinking(string(update, "delta").into())),
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "message_end" => {
                let raw = &event["message"];
                let role = string(raw, "role");
                if role == "assistant" {
                    self.stream = None;
                }
                if matches!(role, "user" | "assistant")
                    || (role == "custom" && raw["display"] != false)
                {
                    let final_message = Message::from_json(raw);
                    if let Some(last) = self.messages.last_mut().filter(|m| m.role == role) {
                        let mut final_message = final_message;
                        if role == "assistant" {
                            for tool in &mut final_message.tools {
                                if let Some(live) = last.tools.iter().find(|t| {
                                    t.id == tool.id && (t.finished || !t.children.is_empty())
                                }) {
                                    *tool = live.clone();
                                }
                            }
                        }
                        let revision = last.revision.wrapping_add(1);
                        *last = final_message;
                        last.revision = revision;
                    }
                }
            }
            "tool_execution_start" => {
                let id = string(&event, "toolCallId");
                if self.tool_mut(id).is_none() {
                    if let Some(message) = self.messages.last_mut() {
                        let tool = Tool {
                            id: id.into(),
                            name: string(&event, "toolName").into(),
                            ..Default::default()
                        };
                        let parent = string(&event, "parentToolCallId");
                        if let Some(wrapper) = message.tools.iter_mut().find(|t| t.id == parent) {
                            wrapper.children.push(tool);
                        } else {
                            message.blocks.push(Block::Tool(id.into()));
                            message.tools.push(tool);
                        }
                    }
                }
                if let Some(tool) = self.tool_mut(id) {
                    tool.added = 0;
                    tool.removed = 0;
                    tool.set_args(&event["args"]);
                }
            }
            "tool_execution_update" | "tool_execution_end" => {
                if event["type"] == "tool_execution_end" {
                    let id = string(&event, "toolCallId");
                    if let Some((owner, tool)) =
                        self.messages.iter().enumerate().rev().find_map(|(i, m)| {
                            m.tools
                                .iter()
                                .position(|t| t.id == id || t.children.iter().any(|c| c.id == id))
                                .map(|t| (i, t))
                        })
                    {
                        let wrapper = &self.messages[owner].tools[tool];
                        let call = wrapper
                            .children
                            .iter()
                            .find(|t| t.id == id)
                            .unwrap_or(wrapper);
                        let path = (call.name == "read" && event["isError"] != true)
                            .then(|| call.path.clone());
                        place_tool_images(
                            &mut self.messages,
                            owner,
                            tool,
                            id,
                            path.as_deref(),
                            crate::media::attachments(&event["result"]["content"]),
                        );
                    }
                }
                if let Some(tool) = self.tool_mut(string(&event, "toolCallId")) {
                    let finished = string(&event, "type") == "tool_execution_end";
                    let result = &event[if finished { "result" } else { "partialResult" }];
                    tool.output = content_text(&result["content"]);
                    if tool.name == "codemode" {
                        tool.set_nested(result);
                    }
                    if finished {
                        tool.set_answers(result);
                        tool.set_open_result(result);
                        tool.set_workflow_result(result);
                        tool.set_agent_result(result);
                    }
                    tool.finished = finished;
                    tool.failed = event["isError"] == true;
                    tool.duration_ms = event["durationMs"].as_u64();
                    if finished {
                        tool.refresh_denial();
                    } else {
                        tool.denial_kind = None;
                        tool.denial_reason = None;
                    }
                }
            }
            "session_info_changed" => self.session_name = string(&event, "name").into(),
            "thinking_level_changed" => self.thinking = string(&event, "level").into(),
            "extension_error" => self.add_diagnostic(string(&event, "error").into()),
            // Pi owns retry timing and execution. Surface only a live status,
            // not repeated errors, retry scheduling or automatic tool replays.
            "auto_retry_start" => self.retrying = true,
            "auto_retry_end" => {
                self.retrying = false;
                if event["success"] == false {
                    let error = string(&event, "finalError");
                    if !error.is_empty()
                        && error != "Retry cancelled"
                        && self.messages.last().and_then(|m| m.error.as_deref()) != Some(error)
                    {
                        self.error = Some(error.into());
                    }
                }
            }
            "extension_ui_request" => match string(&event, "method") {
                "confirm" | "select" | "input" | "editor" => self.dialogs.push_back(event),
                "notify" => {
                    let message = string(&event, "message");
                    dismiss_completed_mcp_signin_dialogs(&mut self.dialogs, message);
                    self.add_diagnostic(message.into());
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// Pi's RPC mode aborts `ctx.ui.input` silently when loopback OAuth finishes,
/// so dismiss the orphaned `"Waiting for sign-in to \"<name>\"."` dialog once
/// Pi emits the terminal sign-in notification.
pub(crate) fn dismiss_completed_mcp_signin_dialogs(
    dialogs: &mut std::collections::VecDeque<Value>,
    notify_message: &str,
) {
    if let Some(rest) = notify_message.strip_prefix("Signed in to MCP server \"")
        && let Some((name, _)) = rest.split_once('"')
    {
        dismiss_mcp_signin_dialog_for(dialogs, name);
        return;
    }
    if notify_message == "Sign-in cancelled."
        || notify_message.starts_with("Sign-in failed:")
        || notify_message.starts_with("Signed in, but ")
    {
        dialogs.retain(|d| {
            !(d["method"] == "input" && string(d, "title").starts_with("Waiting for sign-in to \""))
        });
    }
}

pub(crate) fn dismiss_mcp_signin_dialog_for(
    dialogs: &mut std::collections::VecDeque<Value>,
    server_name: &str,
) {
    let prefix = format!("Waiting for sign-in to \"{server_name}\".");
    dialogs.retain(|d| !(d["method"] == "input" && string(d, "title").starts_with(&prefix)));
}

/// Reconstruct a finalized history on a worker, with O(1) tool-result lookup.
pub fn parse_history(raw: &[Value]) -> Vec<Message> {
    parse_history_iter(raw.iter())
}

pub fn parse_history_iter<'a>(raw: impl IntoIterator<Item = &'a Value>) -> Vec<Message> {
    let mut messages: Vec<Message> = Vec::new();
    let mut calls: std::collections::HashMap<String, (usize, usize)> =
        std::collections::HashMap::new();
    for raw in raw {
        if string(raw, "role") == "toolResult" {
            if let Some(&(message_index, tool_index)) = calls.get(string(raw, "toolCallId")) {
                let message: &mut Message = &mut messages[message_index];
                let tool = &mut message.tools[tool_index];
                tool.output = content_text(&raw["content"]);
                tool.finished = true;
                tool.failed = raw["isError"] == true;
                tool.duration_ms = raw["durationMs"].as_u64();
                tool.refresh_denial();
                tool.set_answers(raw);
                tool.set_open_result(raw);
                tool.set_workflow_result(raw);
                tool.set_agent_result(raw);
                if tool.name == "codemode" {
                    tool.set_nested(raw);
                }
                let images = crate::media::attachments(&raw["content"]);
                let tool_id = tool.id.clone();
                let path = (tool.name == "read" && !tool.failed).then(|| tool.path.clone());
                // Wrapper images lack per-image provenance. Recover a screenshot
                // only when exactly one successful, referenced read is unambiguous.
                let reads: Vec<_> = tool
                    .children
                    .iter()
                    .filter(|c| c.name == "read" && c.finished && !c.failed)
                    .map(|c| c.path.clone())
                    .collect();
                let path = path.or_else(|| {
                    if images.len() != 1 {
                        return None;
                    }
                    let user = messages[..message_index]
                        .iter()
                        .rev()
                        .find(|m| m.role == "user")?;
                    let matches: Vec<_> = reads
                        .into_iter()
                        .filter(|p| referenced_image_path(&user.text, p).is_some())
                        .collect();
                    (matches.len() == 1).then(|| matches[0].clone())
                });
                place_tool_images(
                    &mut messages,
                    message_index,
                    tool_index,
                    &tool_id,
                    path.as_deref(),
                    images,
                );
            }
        } else if string(raw, "role") != "system"
            && !(string(raw, "role") == "custom" && raw["display"] == false)
        {
            let message = Message::from_json(raw);
            let index = messages.len();
            for (tool_index, tool) in message.tools.iter().enumerate() {
                calls.insert(tool.id.clone(), (index, tool_index));
            }
            messages.push(message);
        }
    }
    messages
}

/// Display-only recovery matching Harbor: a successful read of an exact path
/// mentioned by the preceding user belongs inside that user's bubble. Reuse
/// only bytes Pi already returned; never open a historical path on disk.
/// Tool-produced images that were not referenced by the user attach directly to
/// the producing tool so activity rows can render right-aligned thumbnails.
fn place_tool_images(
    messages: &mut [Message],
    owner: usize,
    tool_index: usize,
    tool_id: &str,
    path: Option<&str>,
    images: Vec<crate::media::Attachment>,
) {
    if images.is_empty() {
        return;
    }
    let user = messages[..owner].iter().rposition(|m| m.role == "user");
    let matched = user.and_then(|i| {
        path.and_then(|p| referenced_image_path(&messages[i].text, p))
            .map(|p| (i, p))
    });
    for image in images {
        if let Some((user, _)) = &matched {
            for message in &mut messages[user + 1..] {
                message.images.retain(|im| im.key != image.key);
                for tool in &mut message.tools {
                    tool.images.retain(|im| im.key != image.key);
                    for child in &mut tool.children {
                        child.images.retain(|im| im.key != image.key);
                    }
                }
            }
            if !messages[*user].images.iter().any(|im| im.key == image.key) {
                messages[*user].images.push(image);
            }
            messages[*user].revision = messages[*user].revision.wrapping_add(1);
        } else {
            let duplicate = messages[user.unwrap_or(owner)..].iter().any(|m| {
                m.images.iter().any(|im| im.key == image.key)
                    || m.tools.iter().any(|t| {
                        t.images.iter().any(|im| im.key == image.key)
                            || t.children
                                .iter()
                                .any(|c| c.images.iter().any(|im| im.key == image.key))
                    })
            });
            if !duplicate {
                if let Some(wrapper) = messages[owner].tools.get_mut(tool_index) {
                    if let Some(child) = wrapper.children.iter_mut().find(|c| c.id == tool_id) {
                        child.images.push(image);
                    } else {
                        wrapper.images.push(image);
                    }
                } else {
                    messages[owner].images.push(image);
                }
                messages[owner].revision = messages[owner].revision.wrapping_add(1);
            }
        }
    }
    if let Some((user, path)) = matched {
        messages[user].text = remove_image_path(&messages[user].text, &path);
    }
}
fn referenced_image_path(text: &str, path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let alias = if let Some(p) = path.strip_prefix("/private/var/") {
        format!("/var/{p}")
    } else if path.starts_with("/var/") {
        format!("/private{path}")
    } else {
        String::new()
    };
    [path, alias.as_str()]
        .into_iter()
        .find(|p| !p.is_empty() && remove_image_path(text, p) != text)
        .map(str::to_owned)
}
fn remove_image_path(text: &str, path: &str) -> String {
    let mut result = String::new();
    let mut start = 0;
    for (index, _) in text.match_indices(path) {
        let before = text[..index].chars().next_back();
        let end = index + path.len();
        let after = text[end..].chars().next();
        if before.is_none_or(|c| c.is_whitespace() || "\"'`([{".contains(c))
            && after.is_none_or(|c| c.is_whitespace() || "\"'`])},;:!?".contains(c))
        {
            result.push_str(&text[start..index]);
            start = end;
        }
    }
    if start == 0 {
        text.to_owned()
    } else {
        result.push_str(&text[start..]);
        result.trim().to_owned()
    }
}

pub fn command(kind: &str) -> Value {
    json!({"type": kind})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_summaries_are_sanitized_to_display_boundaries() {
        let messages = parse_history(&[json!({
            "role":"compactionSummary", "summary":"private summary", "timestamp":123,
            "content":[{"type":"text","text":"hidden content"},{"type":"thinking","thinking":"hidden thinking"},{"type":"image","data":"AA==","mimeType":"image/png"}],
            "usage":{"cost":{"total":1.0}}
        })]);
        assert_eq!(messages.len(), 1);
        let marker = &messages[0];
        assert_eq!(marker.role, "compaction");
        assert_eq!(marker.timestamp, 123);
        assert!(marker.text.is_empty() && marker.thinking.is_empty());
        assert!(marker.tools.is_empty() && marker.blocks.is_empty() && marker.images.is_empty());
        assert_eq!(marker.cost, 0.0);
    }

    #[test]
    fn chat_title_preview_uses_first_request_and_raw_metadata_until_assignment() {
        let mut state = State::default();
        assert_eq!(state.chat_title(), None);
        state.apply(json!({"type":"message_start","message":{"role":"user","content":"  Fix the\n sidebar name  "}}));
        assert_eq!(state.chat_title().as_deref(), Some("Fix the sidebar name"));
        state.session_name = "Untitled session".into();
        assert_eq!(state.chat_title().as_deref(), Some("Fix the sidebar name"));
        state.apply(
            json!({"type":"message_start","message":{"role":"user","content":"A follow-up"}}),
        );
        assert_eq!(state.chat_title().as_deref(), Some("Fix the sidebar name"));
        state.apply(json!({"type":"session_info_changed","name":"Sidebar naming fix"}));
        assert_eq!(state.chat_title().as_deref(), Some("Sidebar naming fix"));
    }

    #[test]
    fn chat_title_is_bounded_and_attachment_only_prompts_have_no_title() {
        let mut state = State::default();
        state.messages.push(Message {
            role: "user".into(),
            ..Default::default()
        });
        assert_eq!(state.chat_title(), None);
        state.messages[0].text = "🦀".repeat(120);
        assert_eq!(state.chat_title().unwrap().chars().count(), 48);
    }
    #[test]
    fn mcp_notifications_are_deduplicated_diagnostics_not_composer_notices() {
        let mut state = State::default();
        for _ in 0..3 {
            state.apply(json!({"type":"extension_ui_request","method":"notify","message":"MCP servers need attention: HTTP 503"}));
        }
        assert_eq!(state.diagnostics.len(), 1);
        assert!(state.notice.is_none());
        assert!(state.error.is_none());
    }
    #[test]
    fn codemode_nested_metadata_rehydrates_actual_actions() {
        let messages = parse_history(&[
            json!({"role":"assistant","content":[{"type":"toolCall","id":"c","name":"codemode","arguments":{"code":"await tools.read({path: \"src/main.rs\"})"}}]}),
            json!({"role":"toolResult","toolCallId":"c","content":[],"nestedCalls":{"complete":true,"calls":[{"id":"c/1","name":"read","arguments":{"path":"src/main.rs"},"status":"ok","durationMs":3}]}}),
        ]);
        let tool = &messages[0].tools[0];
        assert_eq!(tool.children.len(), 1);
        assert!(tool.label().contains("src/main.rs"));
        assert!(tool.children[0].finished);
        assert_eq!(tool.children[0].duration_ms, Some(3));
    }
    #[test]
    fn path_screenshot_is_recovered_inside_user_bubble_without_reading_disk() {
        let raw = vec![
            json!({"role":"user","content":"/var/folders/screenshot.png look here"}),
            json!({"role":"assistant","content":[{"type":"toolCall","id":"read-1","name":"read","arguments":{"path":"/private/var/folders/screenshot.png"}}]}),
            json!({"role":"toolResult","toolCallId":"read-1","content":[{"type":"image","data":"aGVsbG8=","mimeType":"image/png"}]}),
        ];
        let messages = parse_history(&raw);
        assert_eq!(messages[0].text, "look here");
        assert_eq!(messages[0].images.len(), 1);
        assert!(messages[1].images.is_empty());
        let mut state = State::default();
        state.apply(json!({"type":"message_start","message":raw[0]}));
        state.apply(json!({"type":"message_start","message":raw[1]}));
        state.apply(json!({"type":"tool_execution_end","toolCallId":"read-1","result":{"content":raw[2]["content"]},"isError":false}));
        assert_eq!(state.messages[0].text, "look here");
        assert_eq!(state.messages[0].images.len(), 1);
        assert!(state.messages[1].images.is_empty());
    }
    #[test]
    fn screenshot_path_matching_requires_exact_boundaries_and_successful_bytes() {
        assert!(referenced_image_path("/a/image.png.bak", "/a/image.png").is_none());
        assert!(referenced_image_path("/other/image.png", "/a/image.png").is_none());
        let mut messages = vec![
            Message {
                role: "user".into(),
                text: "/a/image.png".into(),
                ..Default::default()
            },
            Message {
                role: "assistant".into(),
                ..Default::default()
            },
        ];
        place_tool_images(
            &mut messages,
            1,
            0,
            "read-1",
            Some("/a/image.png"),
            Vec::new(),
        );
        assert_eq!(messages[0].text, "/a/image.png");
    }
    #[test]
    fn images_are_preserved_not_replaced_with_placeholder() {
        let message = Message::from_json(
            &json!({"role":"user","content":[{"type":"image","data":"aGVsbG8=","mimeType":"image/png"},{"type":"text","text":"See this"}]}),
        );
        assert_eq!(message.text, "See this");
        assert_eq!(message.images.len(), 1);
        assert_eq!(message.images[0].data.as_ref(), "aGVsbG8=");
    }
    #[test]
    fn command_catalog_survives_an_acknowledged_model_change() {
        let mut state = State::default();
        state.apply(json!({"type":"response","command":"get_commands","success":true,"data":{"commands":[{"name":"review","description":"Review current changes"}]}}));
        state.apply(json!({"type":"response","command":"set_model","success":true,"data":{"id":"gemini-4-argon","name":"Gemini 4 Argon","provider":"local"}}));
        assert_eq!(state.commands.len(), 1);
        assert_eq!(state.commands[0].name, "review");
        assert_eq!(state.model, "gemini-4-argon");
        assert_eq!(state.model_name, "Gemini 4 Argon");
        assert_eq!(state.provider, "local");
    }
    #[test]
    fn auto_classifier_catalog_is_distinct_from_the_conversation_model() {
        let mut state = State {
            model: "opus".into(),
            provider: "anthropic".into(),
            ..Default::default()
        };
        let data = json!({"mode":"auto","classifier":"google/flash","classifierCost":0.002,"classifierModels":[{"id":"flash","name":"Flash","provider":"google","contextWindow":32000,"cost":{"input":0.1,"output":0.4}}]});
        state.apply(json!({"type":"extension_ui_request","method":"setStatus","statusKey":"pui-permissions","statusText":data.to_string()}));
        assert_eq!(state.permission_classifier.as_deref(), Some("google/flash"));
        assert_eq!(state.permission_classifier_models.len(), 1);
        assert_eq!(state.permission_classifier_models[0].provider, "google");
        assert_eq!(state.permission_classifier_models[0].input_cost, 0.1);
        assert_eq!(state.permission_cost, 0.002);
        assert_eq!(state.model, "opus");
        assert_eq!(state.provider, "anthropic");
        let restored: State =
            serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
        assert_eq!(restored.permission_classifier_models.len(), 1);
        state.apply(json!({"type":"extension_ui_request","method":"setStatus","statusKey":"pui-permissions","statusText":json!({"mode":"auto","classifier":"google/flash","classifierCost":0.003}).to_string()}));
        assert_eq!(
            state.permission_classifier_models.len(),
            1,
            "usage-only updates preserve the catalog"
        );
        assert_eq!(state.permission_cost, 0.003);
    }
    #[test]
    fn model_metadata_comes_from_pi() {
        let mut state = State::default();
        state.apply(json!({"type":"response","command":"get_state","success":true,"data":{"model":{"id":"id","name":"Friendly","provider":"local"},"thinkingLevel":"high"}}));
        state.apply(json!({"type":"response","command":"get_available_models","success":true,"data":{"models":[{"id":"id","name":"Friendly","provider":"local","contextWindow":200000,"cost":{"input":2,"output":10}}]}}));
        assert_eq!(state.provider, "local");
        assert_eq!(state.model_name, "Friendly");
        assert_eq!(state.models[0].context_window, 200000);
    }
    #[test]
    fn text_and_activity_preserve_original_order() {
        let message = Message::from_json(&json!({"role":"assistant","content":[
            {"type":"text","text":"Before"},{"type":"toolCall","id":"t","name":"edit","arguments":{"path":"a.rs","oldText":"old","newText":"new"}},
            {"type":"text","text":"After"}
        ]}));
        assert!(
            matches!(&message.blocks[..],[Block::Text(a),Block::Tool(_),Block::Text(b)] if a=="Before" && b=="After")
        );
        assert_eq!(message.tools[0].path, "a.rs");
        assert!(message.tools[0].diff.contains("+new"));
    }
    #[test]
    fn lifecycle_waits_for_settled() {
        let mut state = State::default();
        state.apply(json!({"type":"agent_start"}));
        state.apply(json!({"type":"agent_end"}));
        assert!(state.busy);
        state.apply(json!({"type":"agent_settled"}));
        assert!(state.ready());
    }
    #[test]
    fn streaming_snapshot_does_not_repeat_first_word_before_final_message() {
        let mut state = State::default();
        state.apply(json!({"type":"message_start","message":{"role":"assistant","content":[{"type":"text","text":"You"}]}}));
        for (delta, text) in [
            ("You", "You"),
            ("’re right", "You’re right"),
            ("—fixed", "You’re right—fixed"),
        ] {
            state.apply(json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":delta},"message":{"role":"assistant","content":[{"type":"text","text":text}]}}));
            assert_eq!(state.messages[0].text, text);
            assert!(matches!(&state.messages[0].blocks[..],[Block::Text(t)] if t==text));
        }
        // Applying the same snapshot is idempotent; genuine repetition is retained.
        let raw = json!({"role":"assistant","content":[{"type":"thinking","thinking":"Think think"},{"type":"text","text":"very very good"}]});
        for _ in 0..2 {
            state.apply(json!({"type":"message_update","message":raw,"assistantMessageEvent":{"type":"text_delta","delta":"very"}}));
        }
        assert_eq!(state.messages[0].text, "very very good");
        assert_eq!(state.messages[0].thinking, "Think think");
    }
    #[test]
    fn final_message_replaces_stream_without_duplication() {
        let mut s = State::default();
        s.apply(json!({"type":"message_start","message":{"role":"assistant","content":[]}}));
        s.apply(json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"partial"}}));
        s.apply(json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"final"}]}}));
        assert_eq!(s.messages.len(), 1);
        assert_eq!(s.messages[0].text, "final");
    }
    #[test]
    fn late_state_snapshot_cannot_mark_an_active_run_idle() {
        let mut state = State::default();
        state.apply(json!({"type":"agent_start"}));
        state.apply(json!({"type":"response","command":"get_state","success":true,"data":{"isStreaming":false}}));
        assert!(state.busy);
        state.apply(json!({"type":"agent_settled"}));
        assert!(state.ready());
    }
    #[test]
    fn explicit_agent_messages_are_visible_without_becoming_user_turns() {
        let mut state = State::default();
        let raw = json!({"role":"custom","customType":"pui-agent-message","content":"Worker report","display":true});
        state.apply(json!({"type":"message_start","message":raw}));
        state.apply(json!({"type":"message_end","message":raw}));
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].role, "custom");
        assert_eq!(state.messages[0].text, "Worker report");
    }
    #[test]
    fn rejected_prompt_releases_pending() {
        let mut s = State {
            pending: true,
            ..Default::default()
        };
        s.apply(json!({"type":"response","command":"prompt","success":false,"error":"no model"}));
        assert!(s.ready());
        assert_eq!(s.error.as_deref(), Some("no model"));
    }
    #[test]
    fn late_acceptance_does_not_restart_a_settled_run() {
        let mut s = State {
            pending: true,
            ..Default::default()
        };
        s.apply(json!({"type":"agent_start"}));
        s.apply(json!({"type":"agent_settled"}));
        s.apply(json!({"type":"response","command":"prompt","success":true,"data":{"disposition":"started"}}));
        assert!(s.ready());
    }

    #[test]
    fn handled_prompt_never_waits_for_a_run() {
        let mut s = State {
            pending: true,
            ..Default::default()
        };
        s.apply(json!({"type":"response","command":"prompt","success":true,"data":{"disposition":"handled"}}));
        assert!(s.ready());
    }

    #[test]
    fn tools_rehydrate_from_history() {
        let mut s = State::default();
        s.apply(json!({"type":"response","command":"get_messages","success":true,"data":{"messages":[
            {"role":"assistant","content":[{"type":"toolCall","id":"t1","name":"read","arguments":{"path":"a.rs"}}]},
            {"role":"toolResult","toolCallId":"t1","content":[{"type":"text","text":"hello"}],"isError":false}
        ]}}));
        let tool = &s.messages[0].tools[0];
        assert!(tool.finished);
        assert_eq!(tool.output, "hello");
    }

    #[test]
    fn agent_read_images_attach_to_producing_tool_in_live_and_history() {
        let raw = vec![
            json!({"role":"user","content":"Take screenshots of the menu"}),
            json!({"role":"assistant","content":[{"type":"toolCall","id":"read-1","name":"read","arguments":{"path":"shots/menu.png"}}]}),
            json!({"role":"toolResult","toolCallId":"read-1","content":[{"type":"image","data":"aGVsbG8=","mimeType":"image/png"}],"isError":false}),
        ];
        let history = parse_history(&raw);
        assert!(history[0].images.is_empty());
        assert!(history[1].images.is_empty());
        assert_eq!(history[1].tools[0].images.len(), 1);
        assert_eq!(history[1].tools[0].all_images().len(), 1);

        let mut state = State::default();
        state.apply(json!({"type":"message_start","message":raw[0]}));
        state.apply(json!({"type":"message_start","message":raw[1]}));
        state.apply(json!({"type":"tool_execution_end","toolCallId":"read-1","result":{"content":raw[2]["content"]},"isError":false}));
        assert!(state.messages[0].images.is_empty());
        assert!(state.messages[1].images.is_empty());
        assert_eq!(state.messages[1].tools[0].images.len(), 1);
    }

    #[test]
    fn pui_visual_and_pui_open_metadata_survive_live_and_history() {
        let raw = vec![
            json!({"role":"assistant","content":[
                {"type":"toolCall","id":"v1","name":"pui_visual","arguments":{"title":"Map picker","html":"<div>Design C</div>","height":420}},
                {"type":"toolCall","id":"o1","name":"pui_open","arguments":{"target":"http://127.0.0.1:8765"}},
                {"type":"toolCall","id":"w1","name":"write","arguments":{"path":"campaign-map-designs.html","content":"<html></html>"}},
                {"type":"toolCall","id":"e1","name":"edit","arguments":{"path":"campaign-map-designs.html","oldText":"a","newText":"b"}}
            ]}),
            json!({"role":"toolResult","toolCallId":"v1","content":[{"type":"text","text":"Displayed"}],"isError":false}),
            json!({"role":"toolResult","toolCallId":"o1","content":[{"type":"text","text":"Queued"}],"details":{"target":"http://127.0.0.1:8765/","queued":true},"isError":false}),
            json!({"role":"toolResult","toolCallId":"w1","content":[{"type":"text","text":"ok"}],"isError":false}),
            json!({"role":"toolResult","toolCallId":"e1","content":[{"type":"text","text":"ok"}],"isError":false}),
        ];
        let messages = parse_history(&raw);
        let visual = messages[0].tools[0].visual.as_ref().expect("visual parsed");
        assert_eq!(visual.title, "Map picker");
        assert_eq!(visual.html, "<div>Design C</div>");
        assert_eq!(visual.height, Some(420));

        assert_eq!(
            messages[0].tools[1].open_target.as_deref(),
            Some("http://127.0.0.1:8765/")
        );
        assert!(messages[0].tools[1].open_queued);

        assert_eq!(
            messages[0].tools[2].edited_html_files(),
            vec!["campaign-map-designs.html"]
        );
        assert_eq!(
            messages[0].tools[3].edited_html_files(),
            vec!["campaign-map-designs.html"]
        );
    }

    #[test]
    fn denial_classification_populates_on_live_end_and_history_replay() {
        let raw = vec![
            json!({"role":"assistant","content":[
                {"type":"toolCall","id":"t-auto","name":"bash","arguments":{"command":"rm -rf /etc/hosts"}},
                {"type":"toolCall","id":"t-sandbox","name":"bash","arguments":{"command":"cat ~/.ssh/id_rsa"}},
                {"type":"toolCall","id":"t-unavail","name":"edit","arguments":{"path":"src/main.rs","oldText":"a","newText":"b"}},
                {"type":"toolCall","id":"t-err","name":"bash","arguments":{"command":"cargo test"}}
            ]}),
            json!({"role":"toolResult","toolCallId":"t-auto","content":[{"type":"text","text":"Auto blocked bash: Built-in safety rule: destructive action.\nPui Auto mode: blocked tool calls are non-terminal."}],"isError":true}),
            json!({"role":"toolResult","toolCallId":"t-sandbox","content":[{"type":"text","text":"sandbox-exec: /bin/bash: /Users/dev/.ssh/id_rsa: Operation not permitted"}],"isError":true}),
            json!({"role":"toolResult","toolCallId":"t-unavail","content":[{"type":"text","text":"Auto blocked edit: Classifier check unavailable — google/flash: timeout.\nPui Auto mode: ..."}],"isError":true}),
            json!({"role":"toolResult","toolCallId":"t-err","content":[{"type":"text","text":"test result: FAILED. 2 passed; 1 failed"}],"isError":true}),
        ];

        // 1. History replay
        let history = parse_history(&raw);
        let tools = &history[0].tools;
        assert_eq!(tools[0].denial_kind, Some(DenialKind::AutoMode));
        assert_eq!(
            tools[0].denial_reason.as_deref(),
            Some("Built-in safety rule: destructive action.")
        );
        assert_eq!(tools[1].denial_kind, Some(DenialKind::Sandbox));
        assert!(
            tools[1]
                .denial_reason
                .as_deref()
                .unwrap()
                .contains("Operation not permitted")
        );
        assert_eq!(
            tools[2].denial_kind,
            Some(DenialKind::ClassifierUnavailable)
        );
        assert!(
            tools[2]
                .denial_reason
                .as_deref()
                .unwrap()
                .contains("Classifier check unavailable")
        );
        assert_eq!(tools[3].denial_kind, None);
        assert_eq!(tools[3].denial_reason, None);

        // 2. Live execution events
        let mut state = State::default();
        state.apply(json!({"type":"message_start","message":raw[0]}));
        for result in &raw[1..] {
            state.apply(json!({
                "type": "tool_execution_end",
                "toolCallId": result["toolCallId"],
                "result": {"content": result["content"]},
                "isError": result["isError"],
            }));
        }
        let live_tools = &state.messages[0].tools;
        for i in 0..4 {
            assert_eq!(live_tools[i].denial_kind, tools[i].denial_kind);
            assert_eq!(live_tools[i].denial_reason, tools[i].denial_reason);
        }
    }
}
