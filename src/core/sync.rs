use anyhow::Result;
use chrono::NaiveDateTime;

use crate::git::{self, notes, notes::NoteReason, GitRepo};
use crate::store::{CommitRecord, ReasonRecord, Store};

/// Import reasons from git notes into the SQLite index. Reads both the local
/// shared ref and the remote-tracking ref, so teammates' reasons show up
/// after a plain `git fetch` — no explicit `why sync` required to *read*.
/// Returns the number of newly imported reasons.
pub fn import_notes(store: &Store, git_repo: &GitRepo, remote: &str) -> Result<usize> {
    let mut imported = 0usize;
    let refs = [notes::NOTES_REF.to_string(), notes::tracking_ref(remote)];

    for note_ref in &refs {
        for (commit_hash, reasons) in git_repo.all_note_reasons_at(note_ref)? {
            for r in reasons {
                if store.has_reason(&r.id)? {
                    continue;
                }
                if !store.has_commit(&commit_hash)? {
                    match git_repo.commit_info_by_hash(&commit_hash) {
                        Ok(info) => {
                            store.insert_commit(&CommitRecord {
                                hash: info.hash,
                                author: info.author,
                                timestamp: info.timestamp,
                                message: git::redact_secrets(&info.message),
                                files_json: serde_json::to_string(&info.files)?,
                                lines_changed: info.lines_changed,
                                branch: None,
                            })?;
                        }
                        // The commit object never came down with the clone
                        // (e.g. a squash-merged branch that was GC'd server
                        // side). Nothing citable to attach the reason to —
                        // skip; `why doctor` reports orphaned notes.
                        Err(_) => continue,
                    }
                }
                store.insert_reason_record(&ReasonRecord {
                    id: r.id.clone(),
                    commit_hash: commit_hash.clone(),
                    // Redact on import too: the note was written by another
                    // machine whose why version may predate a redaction rule.
                    text: git::redact_secrets(&r.text),
                    created_at: format_ts(r.ts),
                    source: r.source.clone(),
                })?;
                imported += 1;
            }
        }
    }

    Ok(imported)
}

/// Write every store reason that isn't in notes yet out to git notes — the
/// one-time migration for stores created before sync_mode=notes, and a
/// safety net for reasons captured while sync_mode was "local".
/// Returns the number of reasons newly written to notes.
pub fn export_reasons_to_notes(store: &Store, git_repo: &GitRepo) -> Result<usize> {
    let mut exported = 0usize;
    let author = git_repo.signature_string();

    for reason in store.get_all_reasons()? {
        // Notes attach to commit objects; skip reasons whose commit is gone.
        if !git_repo.commit_exists(&reason.commit_hash) {
            continue;
        }
        let existing = git_repo.note_reasons(&reason.commit_hash)?;
        if existing.iter().any(|r| r.id == reason.id) {
            continue;
        }
        let note = NoteReason {
            v: 1,
            id: reason.id.clone(),
            text: reason.text.clone(),
            author: author.clone(),
            ts: parse_ts(&reason.created_at)
                .unwrap_or_else(|| chrono::Utc::now().timestamp()),
            source: reason.source.clone(),
        };
        git_repo.append_note_reason(&reason.commit_hash, &note)?;
        exported += 1;
    }

    Ok(exported)
}

/// Unix timestamp → the store's created_at format (SQLite datetime style).
fn format_ts(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "1970-01-01 00:00:00".into())
}

/// Store created_at ("YYYY-MM-DD HH:MM:SS", UTC) → unix timestamp.
fn parse_ts(created_at: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(created_at, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|dt| dt.and_utc().timestamp())
}
