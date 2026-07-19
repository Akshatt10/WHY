use anyhow::Result;
use colored::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::config::WhyConfig;
use crate::git::GitRepo;
use crate::store::{CommitRecord, Store};

/// How many commits to show in the file story.
const SHOW_COMMITS: usize = 12;
/// How many commits to scan for stats and co-change analysis.
const SCAN_COMMITS: usize = 500;

/// Execute `why here <file>` — the story of a file: what changed, when, why,
/// how often, and what it changes together with. Zero setup required beyond
/// `why init` (backfill provides the history).
pub fn run(path: &Path, file: &str, json: bool) -> Result<()> {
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
    let config = WhyConfig::load(&store.get_all_config()?);

    let rel_path = normalize_path(file, &workdir);
    let commits = store.commits_touching_file(&rel_path, SCAN_COMMITS)?;

    if json {
        let history: Vec<serde_json::Value> = commits
            .iter()
            .map(|c| {
                let reasons: Vec<String> = store
                    .get_reasons_for_commit(&c.hash)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| r.text)
                    .collect();
                serde_json::json!({
                    "commit": c.hash,
                    "timestamp": c.timestamp,
                    "message": c.message.lines().next().unwrap_or("").trim(),
                    "lines_changed": c.lines_changed,
                    "reasons": reasons,
                })
            })
            .collect();
        let companions: Vec<serde_json::Value> = co_changed_files(&commits, &rel_path)
            .into_iter()
            .take(5)
            .map(|(f, n)| serde_json::json!({ "file": f, "count": n }))
            .collect();
        let out = serde_json::json!({
            "file": rel_path,
            "changes": commits.len(),
            "hotspot": commits.len() >= config.hotspot_threshold,
            "history": history,
            "often_changes_with": companions,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    if commits.is_empty() {
        println!();
        println!(
            "  {} No recorded history for {}",
            "⚠".yellow().bold(),
            rel_path
        );
        println!(
            "  {} {}",
            "→".dimmed(),
            "Check the path is repo-relative, or re-run `why init` to backfill more history.".dimmed()
        );
        return Ok(());
    }

    // ── Header & stats ────────────────────────────────────────────────
    let total = commits.len();
    let first = commits.last().map(|c| c.timestamp).unwrap_or(0);
    let last = commits.first().map(|c| c.timestamp).unwrap_or(0);
    let total_lines: i64 = commits.iter().map(|c| c.lines_changed).sum();
    let is_hotspot = total >= config.hotspot_threshold;

    println!();
    println!("  {}", rel_path.bold().underline());
    println!();
    print!(
        "  {} changes · first {} · last {} · ±{} lines total",
        total.to_string().cyan(),
        format_date(first).dimmed(),
        format_date(last).dimmed(),
        total_lines,
    );
    if is_hotspot {
        print!("  {}", "⚠ hotspot".yellow().bold());
    }
    println!();
    println!();

    // ── The story: commits with reasons first-class ──────────────────
    println!("  {}", "History".bold());
    for c in commits.iter().take(SHOW_COMMITS) {
        let short = &c.hash[..7.min(c.hash.len())];
        let first_line = c.message.lines().next().unwrap_or("").trim();
        println!(
            "  {} {} {}",
            format_date(c.timestamp).dimmed(),
            short.yellow(),
            first_line,
        );
        for reason in store.get_reasons_for_commit(&c.hash)? {
            println!("            {} {}", "why:".green().bold(), reason.text.green());
        }
    }
    if total > SHOW_COMMITS {
        println!("  {}", format!("… and {} more", total - SHOW_COMMITS).dimmed());
    }

    // ── Co-change analysis ────────────────────────────────────────────
    let companions = co_changed_files(&commits, &rel_path);
    if !companions.is_empty() {
        println!();
        println!("  {}", "Often changes with".bold());
        for (file, count) in companions.iter().take(5) {
            println!(
                "  {} {} {}",
                "→".dimmed(),
                file,
                format!("({}×)", count).dimmed()
            );
        }
    }
    println!();

    Ok(())
}

/// Convert a user-supplied path (possibly cwd-relative) to repo-relative.
fn normalize_path(file: &str, workdir: &Path) -> String {
    let p = PathBuf::from(file);
    let abs = if p.is_absolute() {
        p
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&p))
            .unwrap_or(p)
    };
    // Resolve ../ components without requiring the file to exist
    match abs.canonicalize() {
        Ok(canon) => canon
            .strip_prefix(workdir.canonicalize().unwrap_or_else(|_| workdir.to_path_buf()))
            .map(|r| r.to_string_lossy().to_string())
            .unwrap_or_else(|_| file.to_string()),
        Err(_) => file.trim_start_matches("./").to_string(),
    }
}

/// Count which other files appear in the same commits as `target`.
fn co_changed_files(commits: &[CommitRecord], target: &str) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for c in commits {
        let files: Vec<String> = serde_json::from_str(&c.files_json).unwrap_or_default();
        for f in files {
            if f != target {
                *counts.entry(f).or_insert(0) += 1;
            }
        }
    }
    let mut sorted: Vec<(String, usize)> = counts.into_iter().filter(|(_, n)| *n > 1).collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    sorted
}

fn format_date(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| ts.to_string())
}
