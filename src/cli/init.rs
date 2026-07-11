use anyhow::Result;
use colored::*;
use indicatif::{ProgressBar, ProgressStyle};
use std::path::Path;

use crate::config::WhyConfig;
use crate::core;
use crate::embed;
use crate::git::GitRepo;
use crate::store::Store;

/// Execute `why init` — set up the .why directory and git hook.
pub fn run(path: &Path) -> Result<()> {
    println!("{}", "⚡ Initializing why...".bold());

    // 1. Check we're in a git repo
    let git_repo = match GitRepo::open(path) {
        Ok(r) => r,
        Err(_) => {
            eprintln!(
                "{} Not a git repository. Run `why init` from inside a git repo.",
                "✗".red().bold()
            );
            std::process::exit(1);
        }
    };

    let workdir = git_repo.workdir()?;
    let why_dir = workdir.join(".why");

    // 2. Create .why directory
    std::fs::create_dir_all(&why_dir)?;
    println!(
        "  {} Created {}",
        "✓".green().bold(),
        why_dir.display().to_string().dimmed()
    );

    // 3. Initialize the store
    let db_path = why_dir.join("store.db");
    let store = Store::open(&db_path)?;
    println!(
        "  {} Initialized store at {}",
        "✓".green().bold(),
        db_path.display().to_string().dimmed()
    );

    // 4. Set up defaults in config
    store.set_config("min_lines_changed", "30")?;
    store.set_config("embedding_provider", "local")?;
    store.set_config("llm_provider", "none")?;

    // 5. Install the git hook
    if git_repo.has_hook() {
        println!(
            "  {} Git hook already installed",
            "→".yellow().bold()
        );
    } else {
        let hook_path = git_repo.install_hook()?;
        println!(
            "  {} Installed post-commit hook at {}",
            "✓".green().bold(),
            hook_path.display().to_string().dimmed()
        );
    }

    // 6. Add .why to .gitignore if not already there
    let gitignore_path = workdir.join(".gitignore");
    let should_add = if gitignore_path.exists() {
        let content = std::fs::read_to_string(&gitignore_path)?;
        !content.lines().any(|l| l.trim() == ".why" || l.trim() == ".why/")
    } else {
        true
    };

    if should_add {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&gitignore_path)?;
        writeln!(f, "\n# why developer memory store\n.why/")?;
        println!(
            "  {} Added .why/ to .gitignore",
            "✓".green().bold()
        );
    }

    // 7. Backfill history: ingest existing commits so `why ask` answers on
    // day one instead of starting from an empty store.
    let config = WhyConfig::load(&store.get_all_config()?);
    if config.backfill_limit > 0 {
        let bar = progress_bar("Reading git history");
        let added = core::backfill_commits(
            &store,
            &git_repo,
            config.backfill_limit,
            |done, total| {
                bar.set_length(total as u64);
                bar.set_position(done as u64);
            },
        )?;
        bar.finish_and_clear();
        println!(
            "  {} Ingested {} commits from history",
            "✓".green().bold(),
            added.to_string().cyan()
        );

        // 8. Build the semantic index now (downloads the ~30MB embedding
        // model on the very first run). If that fails — e.g. offline — the
        // index is built lazily on the first `why ask` instead.
        match embed::create_provider(&config) {
            Ok(embedder) => {
                let bar = progress_bar("Indexing for semantic search");
                let indexed =
                    core::ensure_indexed(&store, embedder.as_ref(), |done, total| {
                        bar.set_length(total as u64);
                        bar.set_position(done as u64);
                    })?;
                bar.finish_and_clear();
                println!(
                    "  {} Indexed {} items for semantic search",
                    "✓".green().bold(),
                    indexed.to_string().cyan()
                );
            }
            Err(e) => {
                println!(
                    "  {} Embedding model unavailable ({}). Will index on first `why ask`.",
                    "→".yellow().bold(),
                    e
                );
            }
        }
    }

    println!();
    println!(
        "{}",
        "Ready! Ask about your history right away, or commit and get prompted for reasons.".green()
    );
    println!(
        "  {} {}",
        "→".dimmed(),
        "Run `why status` to check the store".dimmed()
    );
    println!(
        "  {} {}",
        "→".dimmed(),
        "Run `why ask \"your question\"` to search intent".dimmed()
    );

    Ok(())
}

fn progress_bar(label: &str) -> ProgressBar {
    let bar = ProgressBar::new(0);
    bar.set_style(
        ProgressStyle::with_template("  {msg} {bar:30.cyan/dim} {pos}/{len}")
            .unwrap_or_else(|_| ProgressStyle::default_bar()),
    );
    bar.set_message(label.to_string());
    bar
}
