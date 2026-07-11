use anyhow::Result;
use colored::*;
use std::path::Path;

use crate::config::WhyConfig;
use crate::git::GitRepo;
use crate::store::Store;

/// Execute `why status` — show store statistics.
pub fn run(path: &Path) -> Result<()> {
    let git_repo = GitRepo::open(path)?;
    let workdir = git_repo.workdir()?;
    let why_dir = workdir.join(".why");
    let db_path = why_dir.join("store.db");

    if !why_dir.exists() {
        eprintln!(
            "{} Not initialized. Run `why init` first.",
            "✗".red().bold()
        );
        std::process::exit(1);
    }

    let store = Store::open(&db_path)?;
    let config_entries = store.get_all_config()?;
    let config = WhyConfig::load(&config_entries);

    let commits = store.commit_count()?;
    let reasons = store.reason_count()?;
    let embeddings = store.embedding_count()?;

    println!();
    println!("{}", "  why status".bold().underline());
    println!();
    println!("  {} {}", "Store:".dimmed(), db_path.display());
    println!(
        "  {} {} commits tracked",
        "📝".dimmed(),
        commits.to_string().cyan()
    );
    println!(
        "  {} {} reasons recorded",
        "💡".dimmed(),
        reasons.to_string().cyan()
    );
    println!(
        "  {} {} embeddings indexed",
        "🔍".dimmed(),
        embeddings.to_string().cyan()
    );
    let pending = crate::core::pending_count(&store)?;
    if pending > 0 {
        println!(
            "  {} {} items awaiting indexing (runs on next `why ask`)",
            "⏳".dimmed(),
            pending.to_string().yellow()
        );
    }
    println!();
    println!("  {}", "Configuration".bold());
    println!(
        "    {} min lines to prompt: {}",
        "→".dimmed(),
        config.min_lines_changed.to_string().cyan()
    );
    println!(
        "    {} embedding provider: {}",
        "→".dimmed(),
        config.embedding_provider.cyan()
    );
    println!(
        "    {} LLM provider: {}",
        "→".dimmed(),
        if config.has_llm() {
            config.llm_provider.green()
        } else {
            "none (raw matches only)".dimmed()
        }
    );
    println!(
        "    {} hook installed: {}",
        "→".dimmed(),
        if git_repo.has_hook() {
            "yes".green()
        } else {
            "no".red()
        }
    );
    println!();

    Ok(())
}
