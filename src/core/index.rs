use anyhow::Result;

use crate::embed::EmbeddingProvider;
use crate::store::Store;

/// Batch size for embedding runs — keeps fastembed efficient without
/// holding the whole backlog in memory.
const BATCH: usize = 32;

/// Canonical embeddable text for a commit. Kept in one place so capture,
/// backfill, and query-time indexing always produce identical vectors.
pub fn commit_embed_text(message: &str, branch: Option<&str>, files: &[String]) -> String {
    let mut text = message.trim().to_string();
    if let Some(b) = branch {
        text.push_str("\nBranch: ");
        text.push_str(b);
    }
    text.push_str("\nFiles: ");
    text.push_str(&files.join(", "));
    text
}

/// Canonical embeddable text for a recorded reason.
pub fn reason_embed_text(reason: &str, commit_message: &str, files: &[String]) -> String {
    format!(
        "{}\nCommit: {}\nFiles: {}",
        reason,
        commit_message.trim(),
        files.join(", ")
    )
}

/// Embed everything in the store that doesn't have a vector yet.
///
/// This runs lazily — at `ask` time and after backfill — so the commit hot
/// path never loads the embedding model. Returns how many items were indexed.
pub fn ensure_indexed(
    store: &Store,
    embedder: &dyn EmbeddingProvider,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<usize> {
    let pending_commits = store.unembedded_commits()?;
    let pending_reasons = store.unembedded_reasons()?;
    let total = pending_commits.len() + pending_reasons.len();
    if total == 0 {
        return Ok(0);
    }

    let mut done = 0usize;

    for chunk in pending_commits.chunks(BATCH) {
        let texts: Vec<String> = chunk
            .iter()
            .map(|c| {
                let files: Vec<String> =
                    serde_json::from_str(&c.files_json).unwrap_or_default();
                commit_embed_text(&c.message, c.branch.as_deref(), &files)
            })
            .collect();
        let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
        let vectors = embedder.embed_batch(&refs)?;
        for (c, vec) in chunk.iter().zip(vectors) {
            store.insert_embedding("commit", &c.hash, &vec, embedder.model_name())?;
            done += 1;
            on_progress(done, total);
        }
    }

    for chunk in pending_reasons.chunks(BATCH) {
        let mut texts = Vec::with_capacity(chunk.len());
        for r in chunk {
            let (message, files) = match store.get_commit(&r.commit_hash)? {
                Some(c) => {
                    let files: Vec<String> =
                        serde_json::from_str(&c.files_json).unwrap_or_default();
                    (c.message, files)
                }
                None => (String::new(), Vec::new()),
            };
            texts.push(reason_embed_text(&r.text, &message, &files));
        }
        let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
        let vectors = embedder.embed_batch(&refs)?;
        for (r, vec) in chunk.iter().zip(vectors) {
            store.insert_embedding("reason", &r.id, &vec, embedder.model_name())?;
            done += 1;
            on_progress(done, total);
        }
    }

    Ok(done)
}

/// Number of items waiting to be embedded.
pub fn pending_count(store: &Store) -> Result<usize> {
    Ok(store.unembedded_commits()?.len() + store.unembedded_reasons()?.len())
}
