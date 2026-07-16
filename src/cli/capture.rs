use anyhow::Result;
use colored::*;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::config::WhyConfig;
use crate::core;
use crate::git::GitRepo;
use crate::llm::{self, LlmProvider};
use crate::store::Store;

/// Execute `why capture` — called from the post-commit hook.
///
/// This is the commit hot path: it must never load the embedding model and
/// must never block CI. Embedding happens lazily at `why ask` time.
pub fn run(path: &Path, from_hook: bool) -> Result<()> {
    let git_repo = GitRepo::open(path)?;
    let workdir = git_repo.workdir()?;
    let why_dir = workdir.join(".why");
    let db_path = why_dir.join("store.db");

    // If .why doesn't exist, silently exit (not initialized)
    if !why_dir.exists() {
        return Ok(());
    }

    let store = Store::open(&db_path)?;
    let config = WhyConfig::load(&store.get_all_config()?);

    let info = git_repo.head_commit_info()?;
    if store.has_commit(&info.hash)? {
        return Ok(());
    }

    let mut analysis = git_repo.analyze_meaningful(
        config.min_lines_changed,
        &config.dependency_manifests,
        &config.source_dirs,
    )?;

    // Hotspot check: files that keep changing are where intent matters most.
    // Lockfiles churn constantly and would make every commit a "hotspot".
    for file in &info.files {
        if crate::git::is_noise_file(file) {
            continue;
        }
        if let Ok(count) = store.file_change_count(file) {
            if count as usize >= config.hotspot_threshold {
                analysis.is_meaningful = true;
                analysis.reasons.push(format!(
                    "Touches hotspot: {} ({} prior changes)",
                    file, count
                ));
                break;
            }
        }
    }

    let interactive = atty::is(atty::Stream::Stdin);

    let write_note = config.notes_enabled();

    // Not worth interrupting the developer — store the metadata and get out.
    if !analysis.is_meaningful || !interactive {
        core::capture_commit(&store, &git_repo, None, "typed", write_note)?;
        return Ok(());
    }

    // Auto-draft a reason so Enter is all it takes. Cloud LLMs only draft if
    // the user explicitly opted in; local ollama is always fine.
    let draft = if config.draft_enabled {
        let draft_llm: Option<Box<dyn LlmProvider>> =
            if config.llm_provider == "ollama" || config.draft_use_cloud_llm {
                llm::create_provider(&config)
            } else {
                None
            };
        core::generate_draft(&info, &analysis, draft_llm.as_deref())
    } else {
        None
    };

    let outcome = prompt_reason(
        &info.hash,
        &analysis,
        draft.as_deref(),
        config.prompt_timeout_secs,
    )?;

    let (reason, source) = match outcome {
        PromptOutcome::AcceptedDraft => (draft, "draft"),
        PromptOutcome::Typed(text) => (Some(text), "typed"),
        PromptOutcome::Skipped | PromptOutcome::TimedOut => (None, "typed"),
    };

    let result = core::capture_commit(&store, &git_repo, reason.as_deref(), source, write_note)?;

    if result.reason_stored {
        eprintln!(
            "  {} Reason stored for {}",
            "✓".green().bold(),
            &result.hash[..7]
        );
    }
    if let Some(err) = &result.note_error {
        eprintln!(
            "  {} Could not write git note ({}) — reason kept locally, `why sync` will share it",
            "⚠".yellow().bold(),
            err
        );
    }

    let _ = from_hook; // hook/manual currently share the same flow
    Ok(())
}

enum PromptOutcome {
    AcceptedDraft,
    Typed(String),
    Skipped,
    TimedOut,
}

/// Show the one-line prompt (on stderr — stdout may be consumed by git) and
/// read the developer's response, auto-skipping after the configured timeout
/// so a forgotten terminal never wedges a commit.
fn prompt_reason(
    hash: &str,
    analysis: &crate::git::MeaningfulAnalysis,
    draft: Option<&str>,
    timeout_secs: u64,
) -> Result<PromptOutcome> {
    let stderr = io::stderr();
    let mut err = stderr.lock();

    writeln!(err)?;
    writeln!(
        err,
        "{}",
        format!("  why: commit {} looks significant", &hash[..7]).cyan()
    )?;
    for reason in &analysis.reasons {
        writeln!(err, "  {} {}", "→".dimmed(), reason.dimmed())?;
    }

    let timeout_note = if timeout_secs > 0 {
        format!(" · auto-skip {}s", timeout_secs)
    } else {
        String::new()
    };

    if let Some(d) = draft {
        writeln!(err, "  {} {}", "draft:".bold(), format!("\"{}\"", d).cyan())?;
        write!(
            err,
            "  {} ",
            format!("[Enter] save draft · type your own · [n] skip{}:", timeout_note).bold()
        )?;
    } else {
        write!(
            err,
            "  {} ",
            format!("Why this change? (enter to skip{}):", timeout_note).bold()
        )?;
    }
    err.flush()?;

    match read_line_with_timeout(timeout_secs) {
        None => {
            writeln!(err, "{}", "(timed out — skipped)".dimmed())?;
            Ok(PromptOutcome::TimedOut)
        }
        Some(line) => {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if draft.is_some() {
                    Ok(PromptOutcome::AcceptedDraft)
                } else {
                    Ok(PromptOutcome::Skipped)
                }
            } else if trimmed == "n" || trimmed == "N" || trimmed == "-" {
                Ok(PromptOutcome::Skipped)
            } else {
                Ok(PromptOutcome::Typed(trimmed.to_string()))
            }
        }
    }
}

/// Read one line from stdin, giving up after `secs` seconds (0 = wait forever).
fn read_line_with_timeout(secs: u64) -> Option<String> {
    if secs == 0 {
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line).ok()?;
        return Some(line);
    }

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line).is_ok() {
            let _ = tx.send(line);
        }
    });
    // On timeout the reader thread stays blocked on stdin, but the process
    // exits right after capture completes, which tears it down.
    rx.recv_timeout(Duration::from_secs(secs)).ok()
}
