//! Every setting that search can open. Labels and aliases only: never credentials or values.
//! `design_tests::every_setting_row_is_searchable` fails when a row is missing here.
use super::{egui, page::Page};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) struct SearchEntry {
    pub title: &'static str,
    pub page: &'static str,
    /// Heading above the setting; empty for a whole page.
    pub section: &'static str,
    pub keywords: &'static str,
    /// Row to scroll to; empty for a whole page.
    pub anchor: &'static str,
    /// Shown instead when the row is hidden.
    pub fallback: Option<&'static str>,
}
impl SearchEntry {
    pub fn is_page(&self) -> bool {
        self.anchor.is_empty()
    }
    pub fn context(&self) -> String {
        if self.is_page() {
            "Settings".into()
        } else if self.section.is_empty() {
            self.page.into()
        } else {
            format!("{} › {}", self.page, self.section)
        }
    }
    pub fn haystack(&self) -> String {
        format!(
            "{} {} {} {}",
            self.title, self.page, self.section, self.keywords
        )
    }
}

/// (title, page, section, keywords)
#[rustfmt::skip]
const ROWS: &[(&str, &str, &str, &str)] = &[
    ("Messages while working", "General", "Messages", "steer queue delivery enter"),
    ("Send shortcuts", "General", "Messages", "enter shift new line steer queue"),
    ("Inline text auto-complete", "General", "Messages", "autocomplete ghost text suggestions tab"),
    ("Auto compact at", "General", "Context", "autocompact summarizing tokens threshold percentage compaction"),
    ("Token limits", "General", "Context", "autocompact auto compact clear limits model chat"),
    ("Keep recent context", "General", "Context", "tokens summarize retention compaction"),
    ("Auto-archive inactive chats", "General", "Sessions", "auto archive stale days 30"),
    ("Dynamic workflows", "General", "Ultracode & Workflows", "multi-agent phases parallel background"),
    ("Worker concurrency ceiling", "General", "Ultracode & Workflows", "agents subagents parallel limit"),
    ("Isolated Git worktrees", "General", "Ultracode & Workflows", "stale cleanup prune disk usage manage"),
    ("Environments & Git accounts", "General", "Ultracode & Workflows", "ssh key author folders gh glab login"),
    ("Status line command", "General", "Composer status rail", "statusline custom shell command git status"),
    ("Pi folder", "General", "Pi data", "agent directory shared move copy import location"),
    ("Use provider keys from environment", "General", "Pi data", "api key env variables"),
    ("Automatically check for updates", "General", "Updates", "github release version"),
    ("Automatically download updates", "General", "Updates", "github release background verified"),
    ("Automatically install updates", "General", "Updates", "relaunch restart sleeping agents inactive idle"),
    ("Software updates", "General", "Updates", "check now version upgrade release"),
    ("Pi version", "General", "Updates", "runtime harness bundled"),

    ("Mode", "Appearance", "Theme", "dark light theme colors"),
    ("Theme style", "Appearance", "", "colors dark light styles midnight ivory forest sage plum rose classic"),
    ("Session sidebar", "Appearance", "Workspace", "layout show hide panel"),
    ("Inspector", "Appearance", "Workspace", "session details show hide panel cards"),
    ("Inspector layout", "Appearance", "Workspace", "detail cards reset order"),
    ("Interface scale", "Appearance", "Scale", "zoom font text size"),

    ("macOS notification access", "Notifications", "System", "permission allow desktop"),
    ("Completion sound", "Notifications", "Agent completion", "audio alerts finished deleted chat"),
    ("OS notification", "Notifications", "Agent completion", "desktop banner macos alerts"),
    ("Test alerts", "Notifications", "Agent completion", "preview sound notification"),

    ("Open settings", "Keyboard shortcuts", "App", "preferences"),
    ("Search chats, messages and settings", "Keyboard shortcuts", "App", "find spotlight command k"),
    ("Quick Entry launcher", "Keyboard shortcuts", "App", "floating prompt option space command shift k"),
    ("Quick Open workspace file (:line)", "Keyboard shortcuts", "App", "command p"),
    ("Toggle sidebar", "Keyboard shortcuts", "App", "command b"),
    ("Toggle inspector", "Keyboard shortcuts", "App", "command i session details"),
    ("New conversation", "Keyboard shortcuts", "App", "new chat command n"),
    ("Close browser tab / window", "Keyboard shortcuts", "App", "command w"),
    ("Send while working", "Keyboard shortcuts", "Composer", "enter steer queue message"),
    ("Send the other way while working", "Keyboard shortcuts", "Composer", "command enter steer queue message"),
    ("Recall sent messages in this chat", "Keyboard shortcuts", "Composer", "history arrow up down"),
    ("New line", "Keyboard shortcuts", "Composer", "shift enter"),
    ("Stop agent (chat focus)", "Keyboard shortcuts", "Composer", "escape abort cancel"),
    ("Allow once", "Keyboard shortcuts", "Approval requests", "approve command enter"),
    ("Deny", "Keyboard shortcuts", "Approval requests", "reject command backspace"),
    ("Previous view", "Keyboard shortcuts", "Navigation", "back history bracket"),
    ("Next view", "Keyboard shortcuts", "Navigation", "forward history bracket"),
    ("Close settings", "Keyboard shortcuts", "Navigation", "escape"),
    ("Message rail", "Keyboard shortcuts", "Navigation", "jump sent messages option arrow"),

    ("Classifier model", "Permissions", "Auto classifier", "auto mode safety automatic cheapest"),
    ("Resolved model", "Permissions", "Auto classifier", "auto mode classifier current"),
    ("Local sandbox", "Permissions", "Sandbox", "seatbelt workspace writes credentials macos shell isolation"),
    ("Strict sandbox mode", "Permissions", "Sandbox", "seatbelt network outbound block external isolation"),
    ("Auto mode rules", "Permissions", "", "allow deny patterns commands tools glob"),
    ("Allow rules", "Permissions", "Auto mode rules", "skip classifier commands patterns"),
    ("Deny rules", "Permissions", "Auto mode rules", "block commands patterns"),
    ("Interactive approval fallback", "Permissions", "Auto mode rules", "ask uncertain unavailable oversized prompt"),
    ("Bypass confirmation", "Permissions", "Confirmations", "dont ask again reset remember warning"),
    ("Trusted extensions", "Permissions", "Safety", "security sandbox"),

    ("New hook", "Hooks", "", "lifecycle pretooluse posttooluse stop automation"),
    ("Import .claude/settings.json", "Hooks", "", "claude code hooks"),
    ("1-Click Presets", "Hooks", "", "hook templates rustfmt prettier guard"),

    ("Auto-capture memories", "Memory", "", "remember always use learned automatic"),
    ("Inject learned memories", "Memory", "", "factory new contexts automatic"),
    ("Export to AGENTS.md", "Memory", "", "save conventions file"),
    ("Add Memory Entry", "Memory", "", "new remember note"),

    ("New persona", "Personas", "", "subagent profile create claude agents"),
    ("Refresh insights", "Insights", "", "spend cost analytics cache hit rate tool failures"),

    ("Default model", "Models", "Defaults for new chats", "new chat pi settings"),
    ("Default thinking effort", "Models", "Defaults for new chats", "reasoning level high low"),
    ("Available models", "Models", "", "context window max tokens override vision reasoning pricing edit hide show"),

    ("Sign in with subscription", "Providers", "Add or connect provider", "login oauth claude chatgpt antigravity radius google ai ultra anthropic"),
    ("API key or Vertex AI", "Providers", "Add or connect provider", "gemini anthropic openai openrouter deepseek xai google cloud credentials"),
    ("Local or custom endpoint", "Providers", "Add or connect provider", "openai-compatible ollama lm studio vllm llamacpp models.json discover base url"),
    ("Accounts", "Providers", "", "connected subscriptions api keys logout remove rename reconnect"),
    ("Continue on another account at usage limits", "Providers", "Accounts", "fallback quota switch"),
    ("Refresh & reload active chat models", "Providers", "Catalog & CLI sign-in", "auth.json models.json"),
    ("Terminal sign-in (All Pi providers)", "Providers", "Catalog & CLI sign-in", "login command cli copilot"),

    ("Skills", "Resources", "", "install add engineering"),
    ("MCP servers", "Resources", "", "tools http stdio connections connectors configuration"),
    ("Extensions", "Resources", "", "plugins install"),
    ("Prompts", "Resources", "", "templates"),
    ("CLI themes", "Resources", "", "pi terminal colors"),
    ("Packages", "Resources", "", "install sources npm git"),

    ("Search the marketplace", "Marketplace", "", "catalog install atlassian linear sentry playwright"),

    ("Enable remote access", "Remote & Mobile", "", "phone android ios server tailscale"),
    ("Pair your phone", "Remote & Mobile", "", "qr code token mobile regenerate"),
    ("Network & host settings", "Remote & Mobile", "Advanced", "configure"),
    ("Network binding", "Remote & Mobile", "Advanced", "bind address tailscale localhost"),
    ("Port", "Remote & Mobile", "Advanced", "tcp websocket 4817"),
    ("Host name", "Remote & Mobile", "Advanced", "computer name"),
    ("Custom public hostname (optional)", "Remote & Mobile", "Advanced", "magicdns domain qr"),
    ("Use TLS (wss://) in QR", "Remote & Mobile", "Advanced", "https secure proxy"),
    ("Cloud host", "Remote & Mobile", "", "pair hub daemon slack sync push 24/7"),
];
/// Names people search for whose setting is labelled differently.
/// (title, page, section, keywords, anchor)
#[rustfmt::skip]
const ALIASES: &[(&str, &str, &str, &str, &str)] = &[
    ("Permission mode", "Permissions", "", "manual auto accept edits plan dont ask bypass approval tools", "Tool access"),
    ("Model context window", "Models", "", "max tokens limit override vision reasoning pricing edit model", "Available models"),
];
const REMOTE_ADVANCED: &[&str] = &[
    "Network binding",
    "Port",
    "Host name",
    "Custom public hostname (optional)",
    "Use TLS (wss://) in QR",
];
pub(in crate::app) fn remote_advanced_wanted(ctx: &egui::Context) -> bool {
    REMOTE_ADVANCED
        .iter()
        .any(|key| crate::app::reveal::wants(ctx, key))
}

pub(in crate::app) fn search_entries() -> impl Iterator<Item = SearchEntry> {
    let rows = ROWS
        .iter()
        .map(|&(title, page, section, keywords)| (title, page, section, keywords, title))
        .chain(ALIASES.iter().copied())
        .map(|(title, page, section, keywords, anchor)| SearchEntry {
            title,
            page,
            section,
            keywords,
            anchor,
            fallback: (page == "Remote & Mobile").then_some("Enable remote access"),
        });
    rows.chain(Page::all().map(|page| SearchEntry {
        title: page.title(),
        page: page.title(),
        section: "",
        keywords: page.keywords(),
        anchor: "",
        fallback: None,
    }))
}
