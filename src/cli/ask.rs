use anyhow::Result;
use colored::*;
use std::path::Path;

use crate::config::WhyConfig;
use crate::core;
use crate::embed;
use crate::git::GitRepo;
use crate::llm::{self, LlmProvider};
use crate::store::Store;

/// Execute `why ask "query"`.
pub fn run(path: &Path, query: &str, top: usize, raw: bool, json: bool) -> Result<()> {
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
    let mut config = WhyConfig::load(&config_entries);
    config.top_k = top;

    // Pick up reasons a plain `git fetch` brought down — teammates' notes
    // should answer questions without anyone remembering to run `why sync`.
    if config.notes_enabled() {
        let imported = core::import_notes(&store, &git_repo, "origin")?;
        if imported > 0 {
            eprintln!(
                "  {} picked up {} shared reason{} from git notes",
                "→".dimmed(),
                imported,
                if imported == 1 { "" } else { "s" }
            );
        }
    }

    let embedder = embed::create_provider(&config)?;

    // Index anything captured since the last ask (commits are stored without
    // vectors to keep the commit hot path fast).
    let pending = core::pending_count(&store)?;
    if pending > 0 {
        eprintln!(
            "  {} indexing {} new item{}…",
            "→".dimmed(),
            pending,
            if pending == 1 { "" } else { "s" }
        );
        core::ensure_indexed(&store, embedder.as_ref(), |_, _| {})?;
    }

    // Create LLM provider if configured and not in raw mode
    let llm: Option<Box<dyn LlmProvider>> = if !raw && config.has_llm() {
        llm::create_provider(&config)
    } else {
        None
    };

    let answer = core::ask(
        &store,
        embedder.as_ref(),
        llm.as_deref(),
        &config,
        query,
    )?;

    if json {
        let matches: Vec<serde_json::Value> = answer
            .matches
            .iter()
            .map(|r| {
                serde_json::json!({
                    "rank": r.rank,
                    "commit": r.result.commit_hash,
                    "timestamp": r.result.timestamp,
                    "score": r.result.score,
                    "message": r.result.commit_message.trim(),
                    "reason": r.result.reason_text,
                    "files": r.result.files,
                    "author": r.result.author,
                    "lines_changed": r.result.lines_changed,
                    "source_type": r.result.source_type,
                })
            })
            .collect();
        let out = serde_json::json!({
            "query": query,
            "confidence": answer.confidence,
            "used_llm": answer.used_llm,
            "synthesis": answer.synthesis,
            "matches": matches,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    // Display results
    if answer.matches.is_empty() {
        println!();
        println!(
            "  {} No recorded context found for: \"{}\"",
            "⚠".yellow().bold(),
            query
        );
        println!(
            "  {} {}",
            "→".dimmed(),
            "Make some commits with reasons first, then ask again.".dimmed()
        );
        return Ok(());
    }

    println!();

    // Show synthesized answer if available
    if let Some(synthesis) = &answer.synthesis {
        println!("{}", "  Answer".bold().underline());
        println!();
        for line in synthesis.lines() {
            println!("  {}", line);
        }
        println!();
        println!(
            "  {} confidence: {:.0}% · {} sources · via {}",
            "ℹ".blue().bold(),
            answer.confidence * 100.0,
            answer.matches.len(),
            llm.as_ref().map(|l| l.name()).unwrap_or("unknown"),
        );
        println!();
    }

    // Always show raw matches (as sources, or as the primary output)
    let header = if answer.synthesis.is_some() {
        "  Sources"
    } else {
        "  Matches"
    };
    println!("{}", header.bold().underline());
    println!();

    for r in &answer.matches {
        let short_hash = &r.result.commit_hash[..7.min(r.result.commit_hash.len())];
        let date = format_timestamp(r.result.timestamp);
        let score_pct = format!("{:.0}%", r.result.score * 100.0);

        // Header line
        println!(
            "  {} {} {} {} {}",
            format!("#{}", r.rank).dimmed(),
            short_hash.yellow().bold(),
            date.dimmed(),
            format!("({})", score_pct).dimmed(),
            format!("±{}", r.result.lines_changed).dimmed(),
        );

        // Commit message
        let msg = r.result.commit_message.trim();
        if !msg.is_empty() {
            println!("    {} {}", "commit:".dimmed(), msg);
        }

        // Reason (the key value)
        if let Some(reason) = &r.result.reason_text {
            println!(
                "    {} {}",
                "reason:".green().bold(),
                reason.green()
            );
        }

        // Files
        let files_display: Vec<&str> = r.result.files.iter().map(|f| f.as_str()).take(5).collect();
        if !files_display.is_empty() {
            let extra = if r.result.files.len() > 5 {
                format!(" +{} more", r.result.files.len() - 5)
            } else {
                String::new()
            };
            println!(
                "    {} {}{}",
                "files:".dimmed(),
                files_display.join(", ").dimmed(),
                extra.dimmed()
            );
        }

        println!();
    }

    // Confidence footer
    let confidence_label = if answer.confidence > 0.7 {
        "high".green()
    } else if answer.confidence > 0.4 {
        "medium".yellow()
    } else {
        "low".red()
    };

    println!(
        "  {} confidence: {} ({:.0}%)",
        "ℹ".blue().bold(),
        confidence_label,
        answer.confidence * 100.0,
    );

    if !answer.used_llm && config.has_llm() {
        println!(
            "  {} {}",
            "→".dimmed(),
            "LLM synthesis available but confidence too low — showing raw matches".dimmed()
        );
    } else if !answer.used_llm {
        println!(
            "  {} {}",
            "→".dimmed(),
            "Set WHY_LLM_PROVIDER=openai|anthropic|ollama for synthesized answers".dimmed()
        );
    }

    Ok(())
}

fn format_timestamp(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| ts.to_string())
}
