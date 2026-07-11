use anyhow::Result;

use crate::git::{self, GitRepo};
use crate::store::{CommitRecord, Store};

/// Capture the HEAD commit (and optionally a reason) into the store.
///
/// Deliberately does NOT embed anything — embedding requires loading the
/// model, which is too slow for the commit hot path. Vectors are produced
/// lazily by `ensure_indexed` the next time `why ask` runs.
pub fn capture_commit(
    store: &Store,
    git_repo: &GitRepo,
    reason: Option<&str>,
    reason_source: &str,
) -> Result<CaptureResult> {
    let info = git_repo.head_commit_info()?;
    let was_duplicate = store.has_commit(&info.hash)?;

    if !was_duplicate {
        let commit = CommitRecord {
            hash: info.hash.clone(),
            author: info.author.clone(),
            timestamp: info.timestamp,
            message: git::redact_secrets(&info.message),
            files_json: serde_json::to_string(&info.files)?,
            lines_changed: info.lines_changed,
            branch: info.branch.clone(),
        };
        store.insert_commit(&commit)?;
    }

    // A reason can still be attached to an already-stored commit
    // (e.g. the commit came in via backfill).
    let mut reason_stored = false;
    if let Some(reason_text) = reason {
        let trimmed = reason_text.trim();
        if !trimmed.is_empty() {
            let redacted = git::redact_secrets(trimmed);
            store.insert_reason_with_source(&info.hash, &redacted, reason_source)?;
            reason_stored = true;
        }
    }

    Ok(CaptureResult {
        hash: info.hash,
        was_duplicate,
        reason_stored,
    })
}

/// Result of a capture operation.
#[derive(Debug)]
pub struct CaptureResult {
    pub hash: String,
    pub was_duplicate: bool,
    pub reason_stored: bool,
}
