use anyhow::Result;
use git2::Signature;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use super::GitRepo;

/// The shared notes ref where reasons live. Notes ride the team's existing
/// remote — same push, same auth, no new infrastructure — and stay readable
/// with stock git (`git notes --ref=why show <commit>`).
pub const NOTES_REF: &str = "refs/notes/why";
/// Short form for `git notes --ref=...` invocations.
pub const NOTES_REF_SHORT: &str = "why";

/// Local tracking ref that `git fetch` writes the remote's notes into.
/// Fetching into a tracking ref (instead of refs/notes/why directly) means a
/// plain fetch can never clobber unpushed local notes — merging is explicit.
pub fn tracking_ref(remote: &str) -> String {
    format!("refs/notes/{}/why", remote)
}

/// The fetch refspec `why init` adds to the remote config.
pub fn fetch_refspec(remote: &str) -> String {
    format!("+{}:{}", NOTES_REF, tracking_ref(remote))
}

/// One recorded reason, as stored in a note. Serialized as a single JSON
/// line; a note holds one line per reason. The format is line-oriented on
/// purpose: `git notes merge -s cat_sort_uniq` unions lines, so two
/// teammates recording reasons on the same commit merge without conflict —
/// git's own merge strategy does the work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteReason {
    /// Format version, for forward compatibility.
    pub v: u32,
    /// Stable id shared with the local store — dedup key across machines.
    pub id: String,
    pub text: String,
    /// Who recorded the reason (git signature at capture time).
    pub author: String,
    /// Unix timestamp when the reason was recorded.
    pub ts: i64,
    /// "typed" (human-authored) or "draft" (auto-draft accepted).
    pub source: String,
}

impl NoteReason {
    /// Parse a note body: one JSON object per line, unknown/broken lines
    /// skipped (forward compatibility beats strictness here). Sorted by
    /// recording time so display order is stable even after cat_sort_uniq
    /// reorders the lines.
    pub fn parse_lines(content: &str) -> Vec<NoteReason> {
        let mut reasons: Vec<NoteReason> = content
            .lines()
            .filter_map(|l| serde_json::from_str(l.trim()).ok())
            .collect();
        reasons.sort_by_key(|r| r.ts);
        reasons
    }
}

impl GitRepo {
    /// Committer identity for note writes; falls back to a synthetic
    /// signature so an unconfigured user.name never blocks a capture.
    fn note_signature(&self) -> Signature<'static> {
        self.repo
            .signature()
            .unwrap_or_else(|_| Signature::now("why", "why@localhost").expect("valid signature"))
    }

    /// "Name <email>" of the configured git user, for the reason author field.
    pub fn signature_string(&self) -> String {
        match self.repo.signature() {
            Ok(sig) => format!(
                "{} <{}>",
                sig.name().unwrap_or("unknown"),
                sig.email().unwrap_or("unknown")
            ),
            Err(_) => "unknown".into(),
        }
    }

    /// Reasons in the note attached to a commit under the given ref.
    /// Missing note (or ref) is an empty list, not an error.
    pub fn note_reasons_at(&self, note_ref: &str, commit_hash: &str) -> Result<Vec<NoteReason>> {
        let oid = git2::Oid::from_str(commit_hash)?;
        match self.repo.find_note(Some(note_ref), oid) {
            Ok(note) => Ok(NoteReason::parse_lines(note.message().unwrap_or(""))),
            Err(_) => Ok(Vec::new()),
        }
    }

    /// Reasons in the commit's note under the shared ref.
    pub fn note_reasons(&self, commit_hash: &str) -> Result<Vec<NoteReason>> {
        self.note_reasons_at(NOTES_REF, commit_hash)
    }

    /// Append a reason to the commit's note, deduplicated by reason id.
    pub fn append_note_reason(&self, commit_hash: &str, reason: &NoteReason) -> Result<()> {
        let oid = git2::Oid::from_str(commit_hash)?;

        let existing = match self.repo.find_note(Some(NOTES_REF), oid) {
            Ok(note) => note.message().unwrap_or("").to_string(),
            Err(_) => String::new(),
        };
        if NoteReason::parse_lines(&existing)
            .iter()
            .any(|r| r.id == reason.id)
        {
            return Ok(());
        }

        let mut lines: Vec<&str> = existing
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect();
        let new_line = serde_json::to_string(reason)?;
        lines.push(&new_line);
        // Trailing newline keeps cat_sort_uniq merges clean.
        let content = lines.join("\n") + "\n";

        let sig = self.note_signature();
        self.repo
            .note(&sig, &sig, Some(NOTES_REF), oid, &content, true)?;
        Ok(())
    }

    /// All (commit hash, reasons) pairs under a notes ref. Missing ref is an
    /// empty list — a repo where nobody recorded anything yet is healthy.
    pub fn all_note_reasons_at(&self, note_ref: &str) -> Result<Vec<(String, Vec<NoteReason>)>> {
        let mut out = Vec::new();
        let iter = match self.repo.notes(Some(note_ref)) {
            Ok(i) => i,
            Err(_) => return Ok(out),
        };
        for item in iter {
            let annotated_oid = match item {
                Ok((_note_oid, annotated_oid)) => annotated_oid,
                Err(_) => continue,
            };
            if let Ok(note) = self.repo.find_note(Some(note_ref), annotated_oid) {
                let reasons = NoteReason::parse_lines(note.message().unwrap_or(""));
                if !reasons.is_empty() {
                    out.push((annotated_oid.to_string(), reasons));
                }
            }
        }
        Ok(out)
    }

    /// Whether a ref exists in this repo.
    pub fn ref_exists(&self, name: &str) -> bool {
        self.repo.find_reference(name).is_ok()
    }

    /// Whether two refs point at the same object (both must exist).
    pub fn refs_equal(&self, a: &str, b: &str) -> bool {
        match (self.repo.find_reference(a), self.repo.find_reference(b)) {
            (Ok(ra), Ok(rb)) => ra.target() == rb.target(),
            _ => false,
        }
    }

    /// Point `name` at whatever `target_ref` points at (adopting the remote's
    /// notes wholesale when there are no local notes to merge).
    pub fn set_ref_to(&self, name: &str, target_ref: &str) -> Result<()> {
        let target = self
            .repo
            .find_reference(target_ref)?
            .target()
            .ok_or_else(|| anyhow::anyhow!("ref {} has no direct target", target_ref))?;
        self.repo
            .reference(name, target, true, "why: adopt remote notes")?;
        Ok(())
    }

    /// Whether the commit object exists locally (notes can outlive their
    /// commits after squash merges + GC).
    pub fn commit_exists(&self, hash: &str) -> bool {
        git2::Oid::from_str(hash)
            .ok()
            .and_then(|oid| self.repo.find_commit(oid).ok())
            .is_some()
    }

    /// Whether the repo has the given remote configured.
    pub fn has_remote(&self, name: &str) -> bool {
        self.repo.find_remote(name).is_ok()
    }

    /// Hashes of every commit reachable from a local branch — used to spot
    /// notes orphaned by squash merges.
    pub fn reachable_commits(&self) -> Result<HashSet<String>> {
        let mut revwalk = self.repo.revwalk()?;
        let _ = revwalk.push_glob("refs/heads/*");
        if self.repo.head().is_ok() {
            let _ = revwalk.push_head();
        }
        let mut set = HashSet::new();
        for oid in revwalk.flatten() {
            set.insert(oid.to_string());
        }
        Ok(set)
    }

    /// Add the notes fetch refspec to the remote so every `git fetch` brings
    /// teammates' reasons down. Returns true if newly added. Without this,
    /// notes silently never sync — it's the classic git-notes UX cliff, so
    /// `why init` owns it instead of the docs.
    pub fn ensure_notes_fetch_refspec(&self, remote: &str) -> Result<bool> {
        let spec = fetch_refspec(remote);
        let r = self.repo.find_remote(remote)?;
        let already = r.fetch_refspecs()?.iter().flatten().any(|s| s == spec);
        drop(r);
        if already {
            return Ok(false);
        }
        self.repo.remote_add_fetch(remote, &spec)?;
        Ok(true)
    }

    /// Configure notes.rewriteRef so rebase/amend carry notes to the
    /// rewritten commits. Returns true if newly added.
    pub fn ensure_notes_rewrite_config(&self) -> Result<bool> {
        let mut cfg = self.repo.config()?;

        let mut found = false;
        if let Ok(entries) = cfg.entries(Some("notes.rewriteref")) {
            let _ = entries.for_each(|e| {
                if e.value() == Some(NOTES_REF) {
                    found = true;
                }
            });
        }
        if found {
            return Ok(false);
        }

        let has_any = cfg.get_entry("notes.rewriteRef").is_ok();
        if has_any {
            // Append a second value rather than clobbering the user's own.
            cfg.set_multivar("notes.rewriteRef", "^$", NOTES_REF)?;
        } else {
            cfg.set_str("notes.rewriteRef", NOTES_REF)?;
        }
        Ok(true)
    }
}
