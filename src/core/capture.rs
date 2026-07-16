use anyhow::Result;

use crate::git::{self, notes::NoteReason, GitRepo};
use crate::store::{CommitRecord, Store};

/// Capture the HEAD commit (and optionally a reason) into the store.
///
/// With `write_note` set (sync_mode=notes, the default), the reason's source
/// of truth is a git note under refs/notes/why — SQLite is just the local
/// index. A failed note write never fails the capture: the reason is kept
/// locally and `why sync` writes it out later.
///
/// Deliberately does NOT embed anything — embedding requires loading the
/// model, which is too slow for the commit hot path. Vectors are produced
/// lazily by `ensure_indexed` the next time `why ask` runs.
pub fn capture_commit(
    store: &Store,
    git_repo: &GitRepo,
    reason: Option<&str>,
    reason_source: &str,
    write_note: bool,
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
    let mut note_error = None;
    if let Some(reason_text) = reason {
        let trimmed = reason_text.trim();
        if !trimmed.is_empty() {
            let redacted = git::redact_secrets(trimmed);
            let id = store.insert_reason_with_source(&info.hash, &redacted, reason_source)?;
            reason_stored = true;

            if write_note {
                let note = NoteReason {
                    v: 1,
                    id,
                    text: redacted,
                    author: git_repo.signature_string(),
                    ts: chrono::Utc::now().timestamp(),
                    source: reason_source.to_string(),
                };
                if let Err(e) = git_repo.append_note_reason(&info.hash, &note) {
                    note_error = Some(e.to_string());
                }
            }
        }
    }

    Ok(CaptureResult {
        hash: info.hash,
        was_duplicate,
        reason_stored,
        note_error,
    })
}

/// Result of a capture operation.
#[derive(Debug)]
pub struct CaptureResult {
    pub hash: String,
    pub was_duplicate: bool,
    pub reason_stored: bool,
    /// Set when the reason was stored locally but the git note write failed —
    /// `why sync` will export it later.
    pub note_error: Option<String>,
}
