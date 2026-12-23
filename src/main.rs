#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod activity;
mod agent_profiles;
mod app;
mod chromium;
mod cli_link;
mod context;
mod factory;
mod file_watch;
mod git_env;
mod hex;
mod history;
mod hooks;
mod icons;
mod inline_visual;
mod insights;
mod inspector;
mod jira;
mod markdown;
mod marketplace;
mod mcp_cli;
mod media;
mod memory;
mod model_names;
mod pi_migration;
mod protocol;
mod pulls;
mod remote;
mod rpc;
mod runtime;
mod sandbox;
mod section;
mod sessions;
mod skills_cli;
mod svg_preview;
mod task_output;
mod tasks;
mod teleport;
mod terminal;
mod theme;
mod tool_view;
mod transcript;
mod update_gate;
mod usage;
mod workspace;

use std::path::PathBuf;

#[derive(Default)]
pub struct Options {
    pub demo: bool,
    pub demo_languages: bool,
    pub demo_markdown: bool,
    pub demo_quote_selection: bool,
    pub demo_context_chips: bool,
    pub demo_expanded: bool,
    pub demo_collapsed: bool,
    pub demo_theater: bool,
    pub demo_model_picker: bool,
    pub demo_effort_picker: bool,
    pub demo_search: bool,
    pub demo_search_attention: bool,
    pub demo_quick_open: bool,
    pub demo_sections: bool,
    pub demo_view_menu: bool,
    pub demo_compacting: bool,
    pub demo_composer_hints: bool,
    pub demo_working: bool,
    pub demo_settings: bool,
    pub settings: bool,
    pub settings_page: Option<String>,
    pub demo_about: bool,
    pub demo_updates: bool,
    pub demo_approval: bool,
    pub demo_questions: bool,
    pub demo_question_designs: bool,
    /// `menu`, `size`, `models` or `chats`.
    pub demo_autocompact: Option<String>,
    pub demo_agents: bool,
    pub demo_sidebar_density: bool,
    pub demo_kanban: bool,
    pub demo_factory: Option<String>,
    pub demo_automation: bool,
    pub demo_task: bool,
    pub demo_task_proposal: bool,
    pub demo_workflow: bool,
    pub demo_agent_detail: bool,
    pub demo_turn_ux: bool,
    pub demo_shell_run: bool,
    pub demo_files: bool,
    pub demo_table_grid: bool,
    pub demo_side_chat: bool,
    pub demo_table_projection: bool,
    pub demo_inline_review: bool,
    pub demo_table_headerless: bool,
    pub demo_preview_budget: bool,
    pub demo_preview_queue: bool,
    pub demo_source_context: bool,
    pub demo_changes: bool,
    pub demo_pr: bool,
    pub demo_branches: bool,
    pub demo_git_history: bool,
    pub demo_history_filter: bool,
    pub demo_commit_detail: bool,
    pub demo_diff_context: bool,
    pub demo_diff_hunks: bool,
    pub demo_diff_wrap: bool,
    pub demo_review_files: bool,
    pub demo_review_comments: bool,
    pub demo_review_note_delete: bool,
    pub demo_review_note_edit: bool,
    pub demo_review_note_files: bool,
    pub demo_git_files: bool,
    pub demo_terminal: bool,
    pub demo_terminal_tabs: bool,
    pub demo_terminal_context: bool,
    pub demo_notifications: bool,
    pub demo_attention: bool,
    pub demo_attention_dock: bool,
    pub open: Option<String>,
    pub browser_device: Option<String>,
    pub browser_console: bool,
    pub demo_confirmation: bool,
    pub demo_send_now: bool,
    pub cwd: Option<PathBuf>,
    pub session: Option<PathBuf>,
    pub screenshot: Option<PathBuf>,
    pub theme: Option<theme::Theme>,
}

fn app_icon() -> eframe::egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("bundled app icon is a valid PNG")
        .into_rgba8();
    eframe::egui::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    }
}

fn main() -> eframe::Result {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--install-staged")) {
        std::process::exit(app::install_staged_update());
    }
    // Diagnostics only: no GUI, agent prompt, network or provider credentials.
    if std::env::args().nth(1).as_deref() == Some("--runtime-check") {
        if let Err(error) = runtime::check() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        println!("Bundled Node/SDK subprocess check passed.");
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--runtime-info") {
        println!(
            "{}",
            serde_json::json!({
                "bundled": runtime::bundled(), "pi": runtime::pi_binary(),
                "node": runtime::node_binary(), "sdk": runtime::sdk(),
            })
        );
        return Ok(());
    }
    if svg_preview::worker_requested() {
        std::process::exit(svg_preview::worker_main());
    }
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        std::process::exit(mcp_cli::run_from_env());
    }
    if matches!(std::env::args().nth(1).as_deref(), Some("skills" | "skill")) {
        std::process::exit(skills_cli::run_from_env());
    }
    if std::env::args().nth(1).as_deref() == Some("install-cli") {
        std::process::exit(cli_link::run_install_from_env());
    }
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => options.demo = true,
            "--demo-search" => {
                options.demo = true;
                options.demo_search = true;
            }
            "--demo-search-attention" => {
                options.demo = true;
                options.demo_search_attention = true;
            }
            "--demo-quick-open" => {
                options.demo = true;
                options.demo_quick_open = true;
            }
            "--demo-sections" => {
                options.demo = true;
                options.demo_sections = true;
            }
            "--demo-view-menu" => {
                options.demo = true;
                options.demo_view_menu = true;
            }
            "--demo-languages" => {
                options.demo = true;
                options.demo_languages = true;
            }
            "--demo-expanded" => {
                options.demo = true;
                options.demo_expanded = true;
            }
            "--demo-collapsed" => {
                options.demo = true;
                options.demo_collapsed = true;
            }
            "--demo-files" => {
                options.demo = true;
                options.demo_files = true;
            }
            "--demo-preview-queue" => {
                options.demo = true;
                options.demo_files = true;
                options.demo_preview_queue = true;
            }
            "--demo-preview-budget" => {
                options.demo = true;
                options.demo_files = true;
                options.demo_preview_budget = true;
            }
            "--demo-side-chat" => {
                options.demo = true;
                options.demo_side_chat = true;
            }
            "--demo-table-grid" => {
                options.demo = true;
                options.demo_files = true;
                options.demo_table_grid = true;
            }
            "--demo-table-projection" => {
                options.demo = true;
                options.demo_files = true;
                options.demo_table_grid = true;
                options.demo_table_projection = true;
            }
            "--demo-inline-review" => {
                options.demo = true;
                options.demo_changes = true;
                options.demo_inline_review = true;
            }
            "--demo-table-headerless" => {
                options.demo = true;
                options.demo_files = true;
                options.demo_table_grid = true;
                options.demo_table_headerless = true;
            }
            "--demo-source-context" => {
                options.demo = true;
                options.demo_files = true;
                options.demo_source_context = true;
            }
            "--demo-confirmation" => {
                options.demo = true;
                options.demo_confirmation = true;
            }
            "--demo-notifications" => {
                options.demo = true;
                options.demo_notifications = true;
            }
            "--demo-attention" | "--demo-attention-dock" => {
                options.demo = true;
                options.demo_attention = true;
                options.demo_attention_dock |= arg == "--demo-attention-dock";
            }
            "--demo-composer-hints" => {
                options.demo = true;
                options.demo_composer_hints = true;
            }
            "--demo-send-now" => {
                options.demo = true;
                options.demo_send_now = true;
            }
            "--demo-terminal-tabs" => {
                options.demo = true;
                options.demo_terminal = true;
                options.demo_terminal_tabs = true;
            }
            "--demo-terminal" => {
                options.demo = true;
                options.demo_terminal = true;
            }
            "--demo-terminal-context" => {
                options.demo = true;
                options.demo_terminal = true;
                options.demo_terminal_context = true;
            }
            "--demo-changes" => {
                options.demo = true;
                options.demo_changes = true;
            }
            "--demo-pr" => {
                options.demo = true;
                options.demo_pr = true;
            }
            "--demo-branches"
            | "--demo-git-history"
            | "--demo-commit-detail"
            | "--demo-history-filter" => {
                options.demo = true;
                options.demo_changes = true;
                options.demo_branches = true;
                options.demo_git_history |= arg != "--demo-branches";
                options.demo_commit_detail |= arg == "--demo-commit-detail";
                options.demo_history_filter |= arg == "--demo-history-filter";
            }
            "--demo-git-files" => {
                options.demo = true;
                options.demo_changes = true;
                options.demo_git_files = true;
            }
            "--demo-review-files" => {
                options.demo = true;
                options.demo_changes = true;
                options.demo_review_files = true;
            }
            "--demo-review-comments"
            | "--demo-review-note-delete"
            | "--demo-review-note-edit"
            | "--demo-review-note-files" => {
                options.demo = true;
                options.demo_changes = true;
                options.demo_review_files = true;
                options.demo_review_comments = true;
                options.demo_review_note_delete |= arg == "--demo-review-note-delete";
                options.demo_review_note_edit |= arg == "--demo-review-note-edit";
                options.demo_review_note_files |= arg == "--demo-review-note-files";
            }
            "--demo-diff-wrap" => {
                options.demo = true;
                options.demo_diff_hunks = true;
                options.demo_diff_wrap = true;
            }
            "--demo-diff-hunks" => {
                options.demo = true;
                options.demo_diff_hunks = true;
            }
            "--demo-diff-context" => {
                options.demo = true;
                options.demo_diff_context = true;
            }
            "--demo-theater" => {
                options.demo = true;
                options.demo_theater = true;
            }
            "--demo-task" => {
                options.demo = true;
                options.demo_task = true;
            }
            "--demo-workflow" => {
                options.demo = true;
                options.demo_workflow = true;
            }
            "--demo-agent-detail" => {
                options.demo = true;
                options.demo_workflow = true;
                options.demo_agent_detail = true;
            }
            "--demo-turn-ux" => {
                options.demo = true;
                options.demo_turn_ux = true;
            }
            "--demo-shell-run" => {
                options.demo = true;
                options.demo_shell_run = true;
            }
            "--demo-automation" => {
                options.demo = true;
                options.demo_automation = true;
            }
            "--demo-factory"
            | "--demo-factory=interrupted"
            | "--demo-factory=chat"
            | "--demo-factory=narrow"
            | "--demo-factory=narrow-list"
            | "--demo-factory=long-request"
            | "--demo-factory=queue"
            | "--demo-factory=new-task"
            | "--demo-factory=new-task-review"
            | "--demo-factory=narrow-new-task"
            | "--demo-factory=narrow-queue"
            | "--demo-factory=narrow-failed-review"
            | "--demo-factory=failed-review"
            | "--demo-factory=context"
            | "--demo-factory=governance"
            | "--demo-factory=audit" => {
                options.demo = true;
                options.demo_factory =
                    Some(arg.split_once('=').map_or("floor", |(_, tab)| tab).into());
            }
            "--demo-kanban" => {
                options.demo = true;
                options.demo_kanban = true;
            }
            "--demo-task-proposal" => {
                options.demo = true;
                options.demo_task = true;
                options.demo_task_proposal = true;
            }
            "--demo-sidebar-density" => {
                options.demo = true;
                options.demo_agents = true;
                options.demo_sidebar_density = true;
            }
            "--demo-agents" => {
                options.demo = true;
                options.demo_agents = true;
                options.demo_model_picker = true;
            }
            "--demo-effort-picker" => {
                options.demo = true;
                options.demo_effort_picker = true;
            }
            "--demo-model-picker" => {
                options.demo = true;
                options.demo_model_picker = true;
            }
            "--demo-settings" => {
                options.demo = true;
                options.demo_settings = true;
                options.demo_compacting = true;
            }
            "--settings" => options.settings = true,
            "--settings-page" => {
                options.settings = true;
                options.settings_page = args.next();
            }
            "--demo-question-designs" => {
                options.demo = true;
                options.demo_question_designs = true;
            }
            "--demo-autocompact" => {
                options.demo = true;
                options.demo_autocompact = args.next();
            }
            "--demo-questions" => {
                options.demo = true;
                options.demo_questions = true;
            }
            "--demo-about" => {
                options.demo = true;
                options.demo_about = true;
            }
            "--demo-updates" => {
                options.demo = true;
                options.demo_updates = true;
            }
            "--demo-approval" => {
                options.demo = true;
                options.demo_approval = true;
            }
            "--demo-markdown" => {
                options.demo = true;
                options.demo_markdown = true;
            }
            "--demo-context-chips" => {
                options.demo = true;
                options.demo_context_chips = true;
            }
            "--demo-quote-selection" => {
                options.demo = true;
                options.demo_quote_selection = true;
            }
            "--demo-working" => {
                options.demo = true;
                options.demo_working = true;
            }
            "--demo-compacting" => {
                options.demo = true;
                options.demo_compacting = true;
            }
            "--light" => options.theme = Some(theme::Theme::Light),
            "--dark" => options.theme = Some(theme::Theme::Dark),
            "--open" => options.open = args.next(),
            "--browser-device" => options.browser_device = args.next(),
            "--browser-console" => options.browser_console = true,
            "--cwd" => options.cwd = args.next().map(PathBuf::from),
            "--session" => options.session = args.next().map(PathBuf::from),
            "--screenshot" => options.screenshot = args.next().map(PathBuf::from),
            "--help" | "-h" => {
                println!(
                    "Pui — a native desktop UI for Pi\n\n\
                     Usage:\n  \
                       pui [--demo | --demo-expanded | --demo-collapsed] [--light | --dark] [--cwd PATH] [--session PATH] [--open PATH_OR_URL] [--screenshot PATH]\n  \
                       pui mcp <add|add-json|remove|list|get|enable|disable|add-from-claude-desktop|login|logout> [options]\n  \
                       pui skills <add|remove|list|get|enable|disable|add-from-claude> [options]\n  \
                       pui install-cli [--dir PATH] [--target PATH] [--force]\n\n\
                     Packaged macOS apps include Pi and Node.js; configure your model provider to begin. Development builds need Pi and Node on PATH. Set PUI_PI_BIN (and PUI_PI_SDK when needed) to use an external Pi."
                );
                return Ok(());
            }
            _ => {
                eprintln!("Unknown argument: {arg}. Use --help.");
                return Ok(());
            }
        }
    }
    if !options.demo && options.screenshot.is_none() {
        cli_link::sync_on_startup();
    }
    // No GUI/persistence is opened while an installer holds the exclusive lock.
    // Kept until after eframe destruction and Chromium shutdown below.
    let _update_guard = if options.demo {
        None
    } else {
        match update_gate::enter() {
            Ok(guard) => Some(guard),
            Err(error) => {
                eprintln!("{error}");
                return Ok(());
            }
        }
    };
    chromium::prepare_application();
    // Narrow viewports are a sample-only fixture, not a change to production minimums.
    let narrow_factory = matches!(
        options.demo_factory.as_deref(),
        Some(
            "narrow" | "narrow-list" | "narrow-new-task" | "narrow-queue" | "narrow-failed-review"
        )
    );
    let native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(if options.demo_question_designs {
                "Pui · Question design playground"
            } else {
                "Pui"
            })
            .with_icon(app_icon())
            .with_inner_size(if narrow_factory {
                [510.0, 840.0]
            } else {
                [1480.0, 960.0]
            })
            .with_min_inner_size(if narrow_factory {
                [390.0, 620.0]
            } else {
                [860.0, 620.0]
            })
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_fullsize_content_view(true),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Pui",
        native,
        Box::new(move |cc| Ok(Box::new(app::Pui::new(cc, options)))),
    );
    // The app (and all browser views) are dropped; shut Chromium down once.
    chromium::shutdown();
    result
}
