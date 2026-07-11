mod cli;
mod config;
mod core;
mod embed;
mod git;
mod llm;
mod store;

use clap::Parser;
use cli::{Cli, Commands};

fn main() {
    let cli = Cli::parse();
    let cwd = std::env::current_dir().unwrap_or_else(|_| {
        eprintln!("Failed to determine current directory");
        std::process::exit(1);
    });

    let result = match cli.command {
        Commands::Init => cli::init::run(&cwd),
        Commands::Ask { query, top, raw } => cli::ask::run(&cwd, &query, top, raw),
        Commands::Here { file } => cli::here::run(&cwd, &file),
        Commands::Blame { target, line } => cli::blame::run(&cwd, &target, line),
        Commands::Log { count } => cli::log::run(&cwd, count),
        Commands::Status => cli::status::run(&cwd),
        Commands::Config { key, value } => {
            cli::config_cmd::run(&cwd, key.as_deref(), value.as_deref())
        }
        Commands::Capture { hook } => cli::capture::run(&cwd, hook),
    };

    if let Err(e) = result {
        eprintln!("{}: {}", colored::Colorize::red("error"), e);
        // Print cause chain
        let mut source = e.source();
        while let Some(cause) = source {
            eprintln!("  {} {}", colored::Colorize::dimmed("caused by:"), cause);
            source = cause.source();
        }
        std::process::exit(1);
    }
}
