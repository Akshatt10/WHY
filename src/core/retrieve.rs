use anyhow::Result;

use crate::config::WhyConfig;
use crate::embed::{cosine_similarity, EmbeddingProvider};
use crate::llm::{self, LlmProvider};
use crate::store::{SearchResult, Store};

/// Ranked search result with score.
#[derive(Debug, Clone)]
pub struct RankedResult {
    pub result: SearchResult,
    pub rank: usize,
}

/// The full answer from `why ask`.
#[derive(Debug)]
pub struct AskAnswer {
    /// Synthesized answer (if LLM is configured), or None for raw matches.
    pub synthesis: Option<String>,
    /// The ranked raw matches.
    pub matches: Vec<RankedResult>,
    /// Confidence: average of top-k scores.
    pub confidence: f32,
    /// Whether an LLM was used.
    pub used_llm: bool,
}

/// Perform semantic search over stored reasons and commit messages.
pub fn search(
    store: &Store,
    embedder: &dyn EmbeddingProvider,
    query: &str,
    top_k: usize,
) -> Result<Vec<SearchResult>> {
    // 1. Embed the query
    let query_vec = embedder.embed(query)?;

    // 2. Get all stored embeddings
    let all_embeddings = store.get_all_embeddings()?;

    if all_embeddings.is_empty() {
        return Ok(Vec::new());
    }

    // 3. Brute-force cosine similarity ranking
    let mut scored: Vec<(f32, String, String)> = all_embeddings
        .iter()
        .map(|emb| {
            let score = cosine_similarity(&query_vec, &emb.vector);
            (score, emb.source_type.clone(), emb.source_id.clone())
        })
        .collect();

    // Sort descending by score
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    // 4. Build search results from top-k. Walk the full ranking — commits can
    // own several embeddings (message + reasons), so a fixed-size window would
    // silently return fewer than top_k unique commits.
    let mut results = Vec::new();
    let mut seen_commits = std::collections::HashSet::new();

    for (score, source_type, source_id) in scored.into_iter() {
        // Look up the source text and commit hash
        let (text, commit_hash) = match store.lookup_source(&source_type, &source_id)? {
            Some(v) => v,
            None => continue,
        };

        // Deduplicate by commit hash
        if seen_commits.contains(&commit_hash) {
            continue;
        }
        seen_commits.insert(commit_hash.clone());

        // Get the commit details
        let commit = match store.get_commit(&commit_hash)? {
            Some(c) => c,
            None => continue,
        };

        let files: Vec<String> = serde_json::from_str(&commit.files_json).unwrap_or_default();

        // Get the reason if this is a commit-type match
        let reason_text = if source_type == "reason" {
            Some(text)
        } else {
            // Check if there's a reason for this commit
            let reasons = store.get_reasons_for_commit(&commit_hash)?;
            reasons.into_iter().next().map(|r| r.text)
        };

        results.push(SearchResult {
            commit_hash,
            reason_text,
            commit_message: commit.message,
            files,
            author: commit.author,
            timestamp: commit.timestamp,
            lines_changed: commit.lines_changed,
            score,
            source_type,
        });

        if results.len() >= top_k {
            break;
        }
    }

    Ok(results)
}

/// Full `why ask` pipeline: search → optional LLM synthesis → answer.
pub fn ask(
    store: &Store,
    embedder: &dyn EmbeddingProvider,
    llm: Option<&dyn LlmProvider>,
    config: &WhyConfig,
    query: &str,
) -> Result<AskAnswer> {
    let matches = search(store, embedder, query, config.top_k)?;

    if matches.is_empty() {
        return Ok(AskAnswer {
            synthesis: None,
            matches: Vec::new(),
            confidence: 0.0,
            used_llm: false,
        });
    }

    // Calculate confidence as average of top scores
    let confidence = if matches.is_empty() {
        0.0
    } else {
        let top_n = matches.len().min(3);
        matches[..top_n].iter().map(|m| m.score).sum::<f32>() / top_n as f32
    };

    let ranked: Vec<RankedResult> = matches
        .into_iter()
        .enumerate()
        .map(|(i, result)| RankedResult {
            result,
            rank: i + 1,
        })
        .collect();

    // Build context for LLM (or raw display)
    let context = build_context(&ranked);

    // Try LLM synthesis if available and confidence is above threshold
    let synthesis = if let Some(llm) = llm {
        if confidence >= config.confidence_threshold {
            let user_msg = llm::build_synthesis_prompt(query, &context);
            match llm.generate(llm::SYNTHESIS_SYSTEM_PROMPT, &user_msg) {
                Ok(answer) => Some(answer),
                Err(_) => None, // Fall back to raw matches on LLM error
            }
        } else {
            None
        }
    } else {
        None
    };

    let used_llm = synthesis.is_some();

    Ok(AskAnswer {
        synthesis,
        matches: ranked,
        confidence,
        used_llm,
    })
}

/// Build a text context bundle from ranked results for LLM synthesis.
fn build_context(results: &[RankedResult]) -> String {
    let mut ctx = String::new();
    for r in results {
        ctx.push_str(&format!(
            "---\nCommit: {} ({})\n",
            &r.result.commit_hash[..7.min(r.result.commit_hash.len())],
            format_timestamp(r.result.timestamp),
        ));
        ctx.push_str(&format!("Author: {}\n", r.result.author));
        ctx.push_str(&format!("Message: {}\n", r.result.commit_message.trim()));
        if let Some(reason) = &r.result.reason_text {
            ctx.push_str(&format!("Developer Reason: \"{}\"\n", reason));
        }
        ctx.push_str(&format!(
            "Files: {}\n",
            r.result.files.join(", ")
        ));
        ctx.push_str(&format!(
            "Lines changed: {}\n",
            r.result.lines_changed
        ));
        ctx.push_str(&format!("Relevance score: {:.3}\n", r.result.score));
    }
    ctx
}

/// Format a unix timestamp for display.
fn format_timestamp(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}
