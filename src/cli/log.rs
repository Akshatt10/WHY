use anyhow::Result;
use colored::*;
use std::path::Path;

use crate::git::GitRepo;
use crate::store::Store;

/// Execute `why log` — show recent recorded reasons.
pub fn run(path: &Path, count: usize, json: bool) -> Result<()> {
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
    let entries = store.get_recent_reasons(count)?;

    if json {
        let out: Vec<serde_json::Value> = entries
            .iter()
            .map(|(reason, commit)| {
                let files: Vec<String> =
                    serde_json::from_str(&commit.files_json).unwrap_or_default();
                serde_json::json!({
                    "commit": commit.hash,
                    "timestamp": commit.timestamp,
                    "message": commit.message.trim(),
                    "reason": reason.text,
                    "source": reason.source,
                    "files": files,
                    "lines_changed": commit.lines_changed,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    if entries.is_empty() {
        println!();
        println!(
            "  {} No reasons recorded yet.",
            "⚠".yellow().bold()
        );
        println!(
            "  {} {}",
            "→".dimmed(),
            "Make a significant commit and provide a reason when prompted.".dimmed()
        );
        return Ok(());
    }

    println!();
    println!("{}", "  Recent reasons".bold().underline());
    println!();

    for (reason, commit) in &entries {
        let short_hash = &commit.hash[..7.min(commit.hash.len())];
        let date = format_timestamp(commit.timestamp);

        println!(
            "  {} {} {}",
            short_hash.yellow().bold(),
            date.dimmed(),
            format!("±{}", commit.lines_changed).dimmed(),
        );
        println!("    {} {}", "commit:".dimmed(), commit.message.trim());
        println!(
            "    {} {}",
            "reason:".green().bold(),
            reason.text.green()
        );

        let files: Vec<String> =
            serde_json::from_str(&commit.files_json).unwrap_or_default();
        if !files.is_empty() {
            let display: Vec<&str> = files.iter().map(|f| f.as_str()).take(3).collect();
            let extra = if files.len() > 3 {
                format!(" +{} more", files.len() - 3)
            } else {
                String::new()
            };
            println!(
                "    {} {}{}",
                "files:".dimmed(),
                display.join(", ").dimmed(),
                extra.dimmed()
            );
        }
        println!();
    }

    println!(
        "  {} {} reasons recorded",
        "ℹ".blue().bold(),
        entries.len()
    );

    Ok(())
}

fn format_timestamp(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}
