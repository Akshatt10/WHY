use anyhow::{Context, Result};
use colored::*;
use std::path::Path;

use crate::git::GitRepo;
use crate::store::Store;

/// Execute `why blame <file>:<line>` — git blame, but returning the *intent*
/// behind the line: the commit, its message, and any recorded reason.
pub fn run(path: &Path, target: &str, line_arg: Option<usize>, json: bool) -> Result<()> {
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

    // Accept "file:line" or "file" + separate line argument.
    let (file, line) = parse_target(target, line_arg)?;
    let rel = file.trim_start_matches("./");

    let hash = git_repo
        .blame_line(Path::new(rel), line)
        .with_context(|| format!("Could not blame {}:{}", rel, line))?;

    let store = Store::open(&db_path)?;

    // Reasons come from the local index, unioned with the commit's git note —
    // a teammate's reason is visible right after `git fetch`, before any
    // import has run.
    let mut reason_texts: Vec<String> = store
        .get_reasons_for_commit(&hash)?
        .into_iter()
        .map(|r| r.text)
        .collect();
    for note_reason in git_repo.note_reasons(&hash)? {
        if !reason_texts.contains(&note_reason.text) {
            reason_texts.push(note_reason.text);
        }
    }

    let (indexed, timestamp, message, author) = match store.get_commit(&hash)? {
        Some(c) => (true, c.timestamp, c.message, c.author),
        None => {
            let info = git_repo.commit_info_by_hash(&hash)?;
            (false, info.timestamp, info.message, info.author)
        }
    };

    if json {
        let out = serde_json::json!({
            "file": rel,
            "line": line,
            "commit": hash,
            "timestamp": timestamp,
            "message": message.trim(),
            "author": author,
            "reasons": reason_texts,
            "indexed": indexed,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    let short = &hash[..7.min(hash.len())];
    println!();
    println!(
        "  {}:{} {} {}",
        rel.bold(),
        line.to_string().bold(),
        "←".dimmed(),
        short.yellow().bold()
    );
    println!();
    println!(
        "  {} {} by {}",
        format_date(timestamp).dimmed(),
        message.lines().next().unwrap_or("").trim(),
        author.dimmed()
    );
    for text in &reason_texts {
        println!("  {} {}", "why:".green().bold(), text.green());
    }
    if reason_texts.is_empty() {
        println!(
            "  {} {}",
            "→".dimmed(),
            "No recorded reason for this commit.".dimmed()
        );
    }
    if !indexed {
        println!(
            "  {} {}",
            "→".dimmed(),
            "Commit is outside the indexed history — re-run `why init` with a larger backfill_limit.".dimmed()
        );
    }
    println!();

    Ok(())
}

fn parse_target(target: &str, line_arg: Option<usize>) -> Result<(String, usize)> {
    if let Some(line) = line_arg {
        return Ok((target.to_string(), line));
    }
    if let Some((file, line_str)) = target.rsplit_once(':') {
        if let Ok(line) = line_str.parse::<usize>() {
            return Ok((file.to_string(), line));
        }
    }
    anyhow::bail!(
        "Expected <file>:<line> (e.g. `why blame src/main.rs:42`)"
    )
}

fn format_date(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| ts.to_string())
}
