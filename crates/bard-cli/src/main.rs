mod commands;

use anyhow::Result;
use bard_core::config::AppConfig;
use bard_ui::{build_presenter, OutputMode};
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "bard-cli",
    version,
    about = "Fast, lightweight terminal CLI for Google Gemini Web",
    long_about = "Use Google Gemini Web directly from your terminal.\n\n\
                  Run with a prompt for one-shot mode, pipe stdin as context, or run with no arguments for an interactive REPL."
)]
pub struct Cli {
    /// Prompt text for one-shot mode (omit to start interactive REPL or read from piped stdin)
    #[arg(trailing_var_arg = true)]
    pub prompt: Vec<String>,

    /// Model name or hex ID (e.g. auto, hydrogen, neon, carbon)
    #[arg(short = 'm', long, global = true)]
    pub model: Option<String>,

    /// Thinking depth for reasoning models (low, medium, high)
    #[arg(short = 't', long, global = true)]
    pub thinking: Option<String>,

    /// Attach a local file or image (repeatable)
    #[arg(short = 'f', long = "file")]
    pub files: Vec<PathBuf>,

    /// Continue the most recent conversation
    #[arg(short = 'c', long = "continue")]
    pub continue_last: bool,

    /// Continue a specific conversation ID (e.g. c_0123456789abcdef)
    #[arg(long = "id")]
    pub conversation_id: Option<String>,

    /// Use a saved or system Gem by name or ID
    #[arg(long)]
    pub gem: Option<String>,

    /// Ephemeral/temporary chat (automatically deleted from web history after finishing)
    #[arg(long)]
    pub temp: bool,

    /// Display model thinking/reasoning trace
    #[arg(long, global = true, conflicts_with = "no_thoughts")]
    pub show_thoughts: bool,

    /// Hide model thinking/reasoning trace
    #[arg(long, global = true)]
    pub no_thoughts: bool,

    /// Output raw unformatted text (auto-enabled when piped)
    #[arg(long, global = true, conflicts_with = "json")]
    pub raw: bool,

    /// Output structured JSON
    #[arg(long, global = true)]
    pub json: bool,

    /// Force full-screen TUI for interactive sessions
    #[arg(long, global = true, conflicts_with = "repl")]
    pub tui: bool,

    /// Force lightweight scrolling REPL for interactive sessions
    #[arg(long, global = true)]
    pub repl: bool,

    /// Copy the final response to the system clipboard
    #[arg(long)]
    pub copy: bool,

    /// Directory to save any generated images returned by Gemini
    #[arg(long)]
    pub save_images: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Manage Gemini Web browser authentication
    Auth {
        #[command(subcommand)]
        action: AuthCommand,
    },
    /// Start an interactive chat (uses `ui.frontend`: auto, tui, or repl)
    Chat {
        /// Optional conversation ID to resume
        cid: Option<String>,
        /// Resume the most recent conversation
        #[arg(short = 'c', long = "continue")]
        continue_last: bool,
        /// Activate a Gem by name or ID
        #[arg(long)]
        gem: Option<String>,
        /// Temporary chat (auto-deleted on /new or exit)
        #[arg(long)]
        temp: bool,
        /// Directory to save generated images
        #[arg(long)]
        save_images: Option<PathBuf>,
    },
    /// Start the full-screen interactive TUI
    Tui {
        /// Optional conversation ID to resume
        cid: Option<String>,
        /// Resume the most recent conversation
        #[arg(short = 'c', long = "continue")]
        continue_last: bool,
        /// Activate a Gem by name or ID
        #[arg(long)]
        gem: Option<String>,
        /// Temporary chat (auto-deleted on /new or exit)
        #[arg(long)]
        temp: bool,
        /// Directory to save generated images
        #[arg(long)]
        save_images: Option<PathBuf>,
    },
    /// List recent Gemini Web conversations
    List {
        /// Number of conversations to fetch
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
    /// Search across your Gemini Web conversations (server-side full-text search)
    Search {
        /// Search query
        query: String,
        /// Maximum results to display
        #[arg(short = 'n', long, default_value_t = 15)]
        limit: usize,
    },
    /// Show the full message history of a conversation
    Show {
        /// Conversation ID
        cid: String,
        /// Maximum turns to fetch
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: usize,
    },
    /// Export a conversation to Markdown
    Export {
        /// Conversation ID
        cid: String,
        /// Write to file instead of stdout
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Maximum turns to export
        #[arg(short = 'n', long, default_value_t = 100)]
        limit: usize,
    },
    /// Rename a conversation on Gemini Web
    Rename {
        /// Conversation ID
        cid: String,
        /// New title
        title: String,
    },
    /// Pin a conversation on Gemini Web
    Pin {
        /// Conversation ID
        cid: String,
    },
    /// Unpin a conversation on Gemini Web
    Unpin {
        /// Conversation ID
        cid: String,
    },
    /// Delete a conversation from Gemini Web
    Delete {
        /// Conversation ID
        cid: String,
        /// Skip confirmation prompt
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Dynamically list models and thinking levels available on your account
    Models,
    /// List your custom and predefined Gems
    Gems,
    /// Manage Gemini Saved Info / Memories
    Memories {
        #[command(subcommand)]
        action: MemoriesCommand,
    },
    /// View or update persistent CLI configuration
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Import session cookies from a logged-in browser (or pass cookies manually)
    Login(AuthLoginArgs),
    /// Rotate and refresh stored session cookies via Google RotateCookies (with browser fallback)
    Refresh,
    /// Verify active session, account email, and Google storage quota
    Status,
    /// Remove locally stored credentials
    Logout,
}

#[derive(Debug, Args)]
pub struct AuthLoginArgs {
    /// Browser source: auto, orca, firefox, chrome, brave, chromium
    #[arg(short = 'b', long)]
    pub browser: Option<String>,
    /// Provide a raw Cookie header string manually
    #[arg(long)]
    pub cookie: Option<String>,
    /// Provide __Secure-1PSID cookie value manually
    #[arg(long)]
    pub psid: Option<String>,
    /// Optional __Secure-1PSIDTS cookie value (paired with --psid)
    #[arg(long)]
    pub psidts: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum MemoriesCommand {
    /// List saved memories
    List,
    /// Save a new memory/instruction for Gemini
    Add {
        /// Memory content
        content: String,
    },
    /// Delete a saved memory by ID
    Delete {
        /// Memory ID
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print current configuration
    Show,
    /// Set a configuration key (model, thinking, show_thoughts, browser, locale, timeout_secs, frontend, theme, icons, mouse, sidebar, ui.thoughts, max_width)
    Set { key: String, value: String },
    /// Print path to config file
    Path,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let cfg = AppConfig::load().unwrap_or_default();

    let output_mode = if cli.json {
        OutputMode::Json
    } else if cli.raw {
        OutputMode::Plain
    } else {
        OutputMode::Auto
    };

    let show_thoughts = if cli.show_thoughts {
        true
    } else if cli.no_thoughts {
        false
    } else {
        cfg.show_thoughts
    };

    let mut presenter = build_presenter(output_mode, show_thoughts);

    if let Err(err) = run(cli, cfg, &mut presenter).await {
        presenter.on_error(&format!("{err:#}"));
        std::process::exit(1);
    }
}

async fn run(
    cli: Cli,
    cfg: AppConfig,
    presenter: &mut Box<dyn bard_ui::Presenter>,
) -> Result<()> {
    commands::dispatch(cli, cfg, presenter).await
}
