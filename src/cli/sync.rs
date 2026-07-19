use anyhow::Result;
use colored::*;
use std::path::Path;
use std::process::Command;

use crate::config::WhyConfig;
use crate::core;
use crate::git::{notes, GitRepo};
use crate::store::Store;

/// Execute `why sync` — share reasons with the team through git notes.
///
/// fetch remote notes → merge (line-union, so concurrent edits never
/// conflict) → import into the local index → export any local-only reasons →
/// push. Network operations shell out to the git binary so ssh agents and
/// credential helpers work exactly like they do for `git push`.
pub fn run(path: &Path, remote: &str) -> Result<()> {
    let git_repo = GitRepo::open(path)?;
    let workdir = git_repo.workdir()?;
    let why_dir = workdir.join(".why");

    if !why_dir.exists() {
        eprintln!(
            "{} Not initialized. Run `why init` first.",
            "✗".red().bold()
        );
        std::process::exit(1);
    }

    let store = Store::open(&why_dir.join("store.db"))?;
    let config = WhyConfig::load(&store.get_all_config()?);

    if !config.notes_enabled() {
        eprintln!(
            "{} sync_mode is \"local\" — reasons stay on this machine.",
            "✗".red().bold()
        );
        eprintln!(
            "  {} Run `why config sync_mode notes` to share reasons via git notes.",
            "→".dimmed()
        );
        std::process::exit(1);
    }

    if !git_repo.has_remote(remote) {
        eprintln!(
            "{} No remote named \"{}\" — add one (`git remote add {} <url>`) and re-run.",
            "✗".red().bold(),
            remote,
            remote
        );
        std::process::exit(1);
    }

    // Repos initialized before notes support get the refspecs on first sync.
    let _ = git_repo.ensure_notes_fetch_refspec(remote);
    let _ = git_repo.ensure_notes_rewrite_config();

    // 1. Fetch the remote's notes into the tracking ref. A missing remote
    // ref just means nobody has pushed reasons yet.
    let fetched = git(
        &workdir,
        &["fetch", remote, &notes::fetch_refspec(remote)],
    );
    match &fetched {
        Ok(_) => {}
        Err(msg) if is_missing_remote_ref(msg) => {
            println!(
                "  {} No shared reasons on {} yet — yours will be the first.",
                "→".dimmed(),
                remote
            );
        }
        Err(msg) => {
            eprintln!("{} Could not fetch notes from {}: {}", "✗".red().bold(), remote, msg);
            std::process::exit(1);
        }
    }

    // 2. Merge the tracking ref into the local shared ref. Line-based union
    // (cat_sort_uniq) — the JSONL note format exists precisely so git's own
    // strategy resolves concurrent writes as a set union.
    let tracking = notes::tracking_ref(remote);
    if git_repo.ref_exists(&tracking) {
        if !git_repo.ref_exists(notes::NOTES_REF) {
            git_repo.set_ref_to(notes::NOTES_REF, &tracking)?;
        } else if !git_repo.refs_equal(notes::NOTES_REF, &tracking) {
            git(
                &workdir,
                &[
                    "notes",
                    &format!("--ref={}", notes::NOTES_REF_SHORT),
                    "merge",
                    "-s",
                    "cat_sort_uniq",
                    &tracking,
                ],
            )
            .map_err(|msg| anyhow::anyhow!("notes merge failed: {}", msg))?;
        }
    }

    // 3. Pull merged notes into the local index.
    let imported = core::import_notes(&store, &git_repo, remote)?;

    // 4. Export reasons that only exist locally (pre-notes stores, or
    // captures whose note write failed).
    let exported = core::export_reasons_to_notes(&store, &git_repo)?;

    // 5. Push the merged ref back. Fast-forward for the remote because we
    // merged its tip in step 2; a rejection means someone pushed in the
    // window since our fetch — re-running sync resolves it.
    let mut pushed = false;
    if git_repo.ref_exists(notes::NOTES_REF) {
        let refspec = format!("{}:{}", notes::NOTES_REF, notes::NOTES_REF);
        match git(&workdir, &["push", remote, &refspec]) {
            Ok(_) => pushed = true,
            Err(msg) => {
                eprintln!(
                    "  {} Push rejected ({}) — someone synced concurrently; re-run `why sync`.",
                    "⚠".yellow().bold(),
                    msg.lines().last().unwrap_or("unknown").trim()
                );
            }
        }
    }

    println!();
    println!(
        "  {} {} new reason{} pulled in · {} exported to notes",
        "↓".cyan().bold(),
        imported.to_string().cyan(),
        if imported == 1 { "" } else { "s" },
        exported.to_string().cyan(),
    );
    if pushed {
        println!("  {} notes pushed to {}", "↑".green().bold(), remote);
    }

    let pending = core::pending_count(&store)?;
    if pending > 0 {
        println!(
            "  {} {} item{} awaiting indexing — runs on the next `why ask`",
            "→".dimmed(),
            pending,
            if pending == 1 { "" } else { "s" }
        );
    }
    println!();

    Ok(())
}

/// Run a git subcommand in the repo, returning stdout on success and the
/// stderr text on failure.
fn git(workdir: &Path, args: &[&str]) -> std::result::Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(workdir)
        .args(args)
        .output()
        .map_err(|e| format!("could not run git: {}", e))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Fetch failure that just means the remote has no refs/notes/why yet.
fn is_missing_remote_ref(stderr: &str) -> bool {
    stderr.contains("couldn't find remote ref") || stderr.contains("Couldn't find remote ref")
}
