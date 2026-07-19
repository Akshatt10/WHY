pub mod ask;
pub mod blame;
pub mod capture;
pub mod config_cmd;
pub mod doctor;
pub mod here;
pub mod init;
pub mod log;
pub mod status;
pub mod sync;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "why",
    about = "Developer memory — capture and retrieve engineering intent",
    version,
    after_help = "Examples:\n  why init              Set up in current git repo\n  why ask \"why did we switch to SQLite?\"  Search stored intent\n  why log               Show recent recorded reasons\n  why status            Show store statistics"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Initialize why in the current git repository
    Init,

    /// Ask why something was done — semantic search over recorded intent
    Ask {
        /// Your question about the codebase
        query: String,

        /// Number of results to show
        #[arg(short = 'n', long, default_value = "5")]
        top: usize,

        /// Show raw matches even if LLM is configured
        #[arg(long)]
        raw: bool,

        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
    },

    /// The story of a file — what changed, when, why, and with what
    Here {
        /// File path (repo-relative or from the current directory)
        file: String,

        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
    },

    /// Who changed this line — and why (git blame with intent)
    Blame {
        /// Target as <file>:<line>, e.g. src/main.rs:42
        target: String,

        /// Line number (alternative to <file>:<line> form)
        line: Option<usize>,

        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
    },

    /// Show recent recorded reasons
    Log {
        /// Number of entries to show
        #[arg(short = 'n', long, default_value = "20")]
        count: usize,

        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
    },

    /// Show store statistics and configuration
    Status {
        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
    },

    /// Share reasons with your team through git notes (fetch, merge, push)
    Sync {
        /// Remote to sync with
        #[arg(long, default_value = "origin")]
        remote: String,
    },

    /// Check capture, sync, and index health
    Doctor,

    /// Get or set configuration values
    Config {
        /// Configuration key
        key: Option<String>,

        /// Value to set (omit to read current value)
        value: Option<String>,
    },

    /// Capture the current commit (called by git hook — not for direct use)
    #[command(hide = true)]
    Capture {
        /// Running from the git hook
        #[arg(long)]
        hook: bool,
    },
}
