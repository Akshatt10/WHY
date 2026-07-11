use anyhow::Result;

use crate::git::{self, GitRepo};
use crate::store::{CommitRecord, Store};

/// Ingest historical commits into the store so `why ask` has something to
/// answer from on day one — commit messages, merge/PR messages, issue refs.
///
/// Only inserts rows; embedding happens later via `ensure_indexed` so this
/// stays fast and works before the embedding model is even downloaded.
/// Returns the number of commits newly added.
pub fn backfill_commits(
    store: &Store,
    git_repo: &GitRepo,
    limit: usize,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<usize> {
    let hashes = git_repo.recent_commits(limit)?;
    let total = hashes.len();
    let mut added = 0usize;

    for (i, hash) in hashes.iter().enumerate() {
        if !store.has_commit(hash)? {
            // Skip commits whose diff can't be computed rather than aborting
            // the whole backfill (e.g. odd merges in old history).
            if let Ok(info) = git_repo.commit_info_by_hash(hash) {
                let commit = CommitRecord {
                    hash: info.hash,
                    author: info.author,
                    timestamp: info.timestamp,
                    message: git::redact_secrets(&info.message),
                    files_json: serde_json::to_string(&info.files)?,
                    lines_changed: info.lines_changed,
                    branch: None,
                };
                store.insert_commit(&commit)?;
                added += 1;
            }
        }
        on_progress(i + 1, total);
    }

    Ok(added)
}
