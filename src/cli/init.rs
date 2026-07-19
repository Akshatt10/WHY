use anyhow::Result;
use colored::*;
use indicatif::{ProgressBar, ProgressStyle};
use std::path::Path;
use std::process::Command;

use crate::config::WhyConfig;
use crate::core;
use crate::embed;
use crate::git::{notes, GitRepo};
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
    match git_repo.hook_state() {
        crate::git::HookState::Current => {
            println!(
                "  {} Git hook already installed",
                "→".yellow().bold()
            );
        }
        crate::git::HookState::Missing => {
            let hook_path = git_repo.install_hook()?;
            println!(
                "  {} Installed post-commit hook at {}",
                "✓".green().bold(),
                hook_path.display().to_string().dimmed()
            );
        }
        crate::git::HookState::Outdated => {
            git_repo.install_hook()?;
            println!(
                "  {} Upgraded post-commit hook to the current version",
                "✓".green().bold()
            );
        }
        crate::git::HookState::Foreign => {
            println!(
                "  {} A post-commit hook already exists — not touching it.",
                "⚠".yellow().bold()
            );
            println!(
                "      {}",
                "Add `why capture --hook || true` to it to enable reason capture.".dimmed()
            );
        }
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
        writeln!(f, "\n# why developer memory store (local index — reasons live in git notes)\n.why/")?;
        println!(
            "  {} Added .why/ to .gitignore",
            "✓".green().bold()
        );
    }

    let config = WhyConfig::load(&store.get_all_config()?);

    // 7. Wire up shared memory: reasons live in git notes (refs/notes/why)
    // and travel through the team's existing remote. The fetch refspec is
    // the step everybody forgets with raw git notes — owning it here is what
    // makes "clone → why init → team memory is already there" work.
    if config.notes_enabled() {
        setup_notes_sync(&git_repo, &store, &workdir)?;
    }

    // 8. Backfill history: ingest existing commits so `why ask` answers on
    // day one instead of starting from an empty store.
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

        // 9. Build the semantic index now (downloads the ~30MB embedding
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

/// Configure notes sync for the default remote, pull down any shared
/// reasons that already exist, and migrate a pre-notes local store out to
/// notes. Every step is best-effort: no remote and no network are both
/// healthy states for a fresh local repo.
fn setup_notes_sync(git_repo: &GitRepo, store: &Store, workdir: &Path) -> Result<()> {
    let remote = "origin";

    if git_repo.has_remote(remote) {
        match git_repo.ensure_notes_fetch_refspec(remote) {
            Ok(true) => println!(
                "  {} Configured git to fetch shared reasons ({})",
                "✓".green().bold(),
                notes::fetch_refspec(remote).dimmed()
            ),
            Ok(false) => {}
            Err(e) => println!(
                "  {} Could not configure notes refspec: {}",
                "⚠".yellow().bold(),
                e
            ),
        }

        // Best-effort network fetch: brings teammates' reasons down before
        // backfill so the first `why ask` already knows them.
        let fetch = Command::new("git")
            .arg("-C")
            .arg(workdir)
            .args(["fetch", remote, &notes::fetch_refspec(remote)])
            .output();
        if let Ok(out) = fetch {
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                if !err.contains("couldn't find remote ref")
                    && !err.contains("Couldn't find remote ref")
                {
                    println!(
                        "  {} Could not fetch shared reasons (offline?) — `why sync` will catch up",
                        "→".yellow().bold()
                    );
                }
            }
        }

        // Adopt or merge whatever the fetch brought in.
        let tracking = notes::tracking_ref(remote);
        if git_repo.ref_exists(&tracking) {
            if !git_repo.ref_exists(notes::NOTES_REF) {
                git_repo.set_ref_to(notes::NOTES_REF, &tracking)?;
            } else if !git_repo.refs_equal(notes::NOTES_REF, &tracking) {
                let _ = Command::new("git")
                    .arg("-C")
                    .arg(workdir)
                    .args([
                        "notes",
                        &format!("--ref={}", notes::NOTES_REF_SHORT),
                        "merge",
                        "-s",
                        "cat_sort_uniq",
                        &tracking,
                    ])
                    .output();
            }
        }
    } else {
        println!(
            "  {} No \"origin\" remote yet — notes sync activates once you add one",
            "→".dimmed()
        );
    }

    if let Err(e) = git_repo.ensure_notes_rewrite_config() {
        println!(
            "  {} Could not set notes.rewriteRef: {}",
            "⚠".yellow().bold(),
            e
        );
    }

    // Import shared reasons into the local index.
    let imported = core::import_notes(store, git_repo, remote)?;
    if imported > 0 {
        println!(
            "  {} Imported {} shared reason{} from git notes",
            "✓".green().bold(),
            imported.to_string().cyan(),
            if imported == 1 { "" } else { "s" }
        );
    }

    // One-time migration: reasons recorded before notes support move out to
    // notes so they can be shared. `why sync` pushes them.
    let exported = core::export_reasons_to_notes(store, git_repo)?;
    if exported > 0 {
        println!(
            "  {} Migrated {} local reason{} to git notes — run `why sync` to share them",
            "✓".green().bold(),
            exported.to_string().cyan(),
            if exported == 1 { "" } else { "s" }
        );
    }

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
