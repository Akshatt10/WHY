use anyhow::Result;
use colored::*;
use std::path::Path;

use crate::config::WhyConfig;
use crate::core;
use crate::git::{notes, GitRepo};
use crate::store::Store;

/// Execute `why doctor` — explain the health of capture, sync, and the
/// index in plain language, with the exact command that fixes each problem.
/// Exits non-zero when something needs fixing (CI-friendly).
pub fn run(path: &Path) -> Result<()> {
    let git_repo = GitRepo::open(path)?;
    let workdir = git_repo.workdir()?;
    let why_dir = workdir.join(".why");

    println!();
    println!("{}", "  why doctor".bold().underline());
    println!();

    let mut problems: Vec<String> = Vec::new();

    // ── Store ─────────────────────────────────────────────────────────
    if !why_dir.exists() {
        fail("store", "not initialized", &mut problems);
        hint("run `why init`");
        println!();
        std::process::exit(1);
    }
    let store = Store::open(&why_dir.join("store.db"))?;
    let config = WhyConfig::load(&store.get_all_config()?);
    ok(&format!(
        "store: {} commits · {} reasons · {} embeddings",
        store.commit_count()?,
        store.reason_count()?,
        store.embedding_count()?
    ));

    let pending = core::pending_count(&store)?;
    if pending > 0 {
        info(&format!(
            "{} items not yet indexed — next `why ask` will index them",
            pending
        ));
    }

    // ── Capture ───────────────────────────────────────────────────────
    if git_repo.has_hook() {
        ok("post-commit hook installed");
    } else {
        fail("post-commit hook missing", "commits aren't being captured", &mut problems);
        hint("run `why init` to reinstall it");
    }

    // ── Sync ──────────────────────────────────────────────────────────
    if !config.notes_enabled() {
        info("sync_mode = local — reasons stay on this machine");
        hint("run `why config sync_mode notes` to share reasons with your team");
    } else {
        let remote = "origin";
        if !git_repo.has_remote(remote) {
            info("no \"origin\" remote — sync activates once you add one");
        } else {
            match git_repo.ensure_notes_fetch_refspec(remote) {
                Ok(false) => ok("fetch refspec for shared reasons configured"),
                Ok(true) => ok("fetch refspec was missing — fixed"),
                Err(e) => fail(
                    "fetch refspec",
                    &format!("could not check or set it: {}", e),
                    &mut problems,
                ),
            }

            let tracking = notes::tracking_ref(remote);
            match (
                git_repo.ref_exists(notes::NOTES_REF),
                git_repo.ref_exists(&tracking),
            ) {
                (false, false) => info("no reasons in git notes yet (fresh repo is fine)"),
                (true, false) => {
                    info("local reasons exist but none fetched from the remote yet");
                    hint("run `why sync` to push yours");
                }
                (false, true) => {
                    fail(
                        "shared reasons fetched but not merged locally",
                        "your index may be missing teammates' reasons",
                        &mut problems,
                    );
                    hint("run `why sync`");
                }
                (true, true) => {
                    if git_repo.refs_equal(notes::NOTES_REF, &tracking) {
                        ok("notes in sync with the remote (as of last fetch)");
                    } else {
                        info("local notes and remote notes have diverged since the last sync");
                        hint("run `why sync` to merge and push");
                    }
                }
            }
        }

        match git_repo.ensure_notes_rewrite_config() {
            Ok(false) => ok("notes survive rebase/amend (notes.rewriteRef set)"),
            Ok(true) => ok("notes.rewriteRef was missing — fixed"),
            Err(e) => fail(
                "notes.rewriteRef",
                &format!("could not check or set it: {}", e),
                &mut problems,
            ),
        }

        // Orphaned notes: reasons whose commits left visible history
        // (squash merges) or never came down with the clone. Still indexed
        // and answerable — just cited as historical.
        let reachable = git_repo.reachable_commits()?;
        let mut orphaned = 0usize;
        let mut missing_objects = 0usize;
        for (hash, _) in git_repo.all_note_reasons_at(notes::NOTES_REF)? {
            if !git_repo.commit_exists(&hash) {
                missing_objects += 1;
            } else if !reachable.contains(&hash) {
                orphaned += 1;
            }
        }
        if orphaned > 0 {
            info(&format!(
                "{} reason{} attached to commits outside branch history (squash-merged?) — still searchable, cited as historical",
                orphaned,
                if orphaned == 1 { "" } else { "s" }
            ));
        }
        if missing_objects > 0 {
            info(&format!(
                "{} reason{} reference commits this clone doesn't have — skipped from the index",
                missing_objects,
                if missing_objects == 1 { "" } else { "s" }
            ));
        }
    }

    println!();
    if problems.is_empty() {
        println!("  {}", "Everything looks healthy.".green());
        println!();
        Ok(())
    } else {
        println!(
            "  {}",
            format!("{} problem(s) found — hints above.", problems.len()).red()
        );
        println!();
        std::process::exit(1);
    }
}

fn ok(msg: &str) {
    println!("  {} {}", "✓".green().bold(), msg);
}

fn info(msg: &str) {
    println!("  {} {}", "→".dimmed(), msg);
}

fn hint(msg: &str) {
    println!("      {}", msg.dimmed());
}

fn fail(what: &str, detail: &str, problems: &mut Vec<String>) {
    println!("  {} {}: {}", "✗".red().bold(), what, detail);
    problems.push(what.to_string());
}
