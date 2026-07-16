use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::Path;

/// Manages the SQLite database in .why/store.db
pub struct Store {
    conn: Connection,
}

/// A stored commit record.
#[derive(Debug, Clone)]
pub struct CommitRecord {
    pub hash: String,
    pub author: String,
    pub timestamp: i64,
    pub message: String,
    pub files_json: String,
    pub lines_changed: i64,
    /// Branch the commit was made on (only known for commits captured live).
    pub branch: Option<String>,
}

/// A stored reason record.
#[derive(Debug, Clone)]
pub struct ReasonRecord {
    pub id: String,
    pub commit_hash: String,
    pub text: String,
    pub created_at: String,
    /// How the reason was produced: "typed" (human-authored) or "draft" (auto-draft accepted).
    pub source: String,
}

/// An embedding record.
#[derive(Debug, Clone)]
pub struct EmbeddingRecord {
    pub id: String,
    pub source_type: String,
    pub source_id: String,
    pub vector: Vec<f32>,
    pub model: String,
    pub dim: usize,
}

/// A combined result for search display.
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub commit_hash: String,
    pub reason_text: Option<String>,
    pub commit_message: String,
    pub files: Vec<String>,
    pub author: String,
    pub timestamp: i64,
    pub lines_changed: i64,
    pub score: f32,
    pub source_type: String,
}

impl Store {
    /// Open or create the store at the given path.
    pub fn open(db_path: &Path) -> Result<Self> {
        // Ensure parent directory exists
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory: {}", parent.display()))?;
        }

        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open database: {}", db_path.display()))?;

        // Performance pragmas
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;",
        )?;

        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    /// Run migrations to set up / upgrade the schema.
    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS commits (
                hash TEXT PRIMARY KEY,
                author TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                message TEXT NOT NULL,
                files_json TEXT NOT NULL DEFAULT '[]',
                lines_changed INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS reasons (
                id TEXT PRIMARY KEY,
                commit_hash TEXT NOT NULL,
                text TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                FOREIGN KEY (commit_hash) REFERENCES commits(hash)
            );

            CREATE TABLE IF NOT EXISTS embeddings (
                id TEXT PRIMARY KEY,
                source_type TEXT NOT NULL,
                source_id TEXT NOT NULL,
                vector_blob BLOB NOT NULL,
                model TEXT NOT NULL,
                dim INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS config (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_reasons_commit ON reasons(commit_hash);
            CREATE INDEX IF NOT EXISTS idx_embeddings_source ON embeddings(source_type, source_id);",
        )?;

        // v2: columns added after the initial release. ALTER TABLE is safe to
        // apply to fresh databases too — guarded by a column-existence check.
        if !self.column_exists("commits", "branch")? {
            self.conn
                .execute("ALTER TABLE commits ADD COLUMN branch TEXT", [])?;
        }
        if !self.column_exists("reasons", "source")? {
            self.conn.execute(
                "ALTER TABLE reasons ADD COLUMN source TEXT NOT NULL DEFAULT 'typed'",
                [],
            )?;
        }
        Ok(())
    }

    /// Check whether a column exists on a table (for additive migrations).
    fn column_exists(&self, table: &str, column: &str) -> Result<bool> {
        let mut stmt = self
            .conn
            .prepare(&format!("PRAGMA table_info({})", table))?;
        let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for name in names {
            if name? == column {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // ── Commits ──────────────────────────────────────────────────────

    /// Insert a commit record. Ignores duplicates.
    pub fn insert_commit(&self, commit: &CommitRecord) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO commits (hash, author, timestamp, message, files_json, lines_changed, branch)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                commit.hash,
                commit.author,
                commit.timestamp,
                commit.message,
                commit.files_json,
                commit.lines_changed,
                commit.branch,
            ],
        )?;
        Ok(())
    }

    fn commit_from_row(row: &rusqlite::Row) -> rusqlite::Result<CommitRecord> {
        Ok(CommitRecord {
            hash: row.get(0)?,
            author: row.get(1)?,
            timestamp: row.get(2)?,
            message: row.get(3)?,
            files_json: row.get(4)?,
            lines_changed: row.get(5)?,
            branch: row.get(6)?,
        })
    }

    const COMMIT_COLS: &'static str =
        "hash, author, timestamp, message, files_json, lines_changed, branch";

    /// Get a commit by hash.
    pub fn get_commit(&self, hash: &str) -> Result<Option<CommitRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM commits WHERE hash = ?1",
            Self::COMMIT_COLS
        ))?;
        let mut rows = stmt.query_map(params![hash], Self::commit_from_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Commits that have no embedding yet (pending indexing).
    pub fn unembedded_commits(&self) -> Result<Vec<CommitRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM commits c
             WHERE NOT EXISTS (
                 SELECT 1 FROM embeddings e
                 WHERE e.source_type = 'commit' AND e.source_id = c.hash
             )
             ORDER BY c.timestamp DESC",
            Self::COMMIT_COLS
        ))?;
        let rows = stmt.query_map([], Self::commit_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!(e))
    }

    /// Reasons that have no embedding yet (pending indexing).
    pub fn unembedded_reasons(&self) -> Result<Vec<ReasonRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, commit_hash, text, created_at, source FROM reasons r
             WHERE NOT EXISTS (
                 SELECT 1 FROM embeddings e
                 WHERE e.source_type = 'reason' AND e.source_id = r.id
             )",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ReasonRecord {
                id: row.get(0)?,
                commit_hash: row.get(1)?,
                text: row.get(2)?,
                created_at: row.get(3)?,
                source: row.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!(e))
    }

    /// All commits that touched a given repo-relative file path, newest first.
    /// Matches the exact quoted path inside files_json to avoid partial-path hits.
    pub fn commits_touching_file(&self, path: &str, limit: usize) -> Result<Vec<CommitRecord>> {
        let pattern = format!("%\"{}\"%", path);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {} FROM commits WHERE files_json LIKE ?1 ORDER BY timestamp DESC LIMIT ?2",
            Self::COMMIT_COLS
        ))?;
        let rows = stmt.query_map(params![pattern, limit as i64], Self::commit_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!(e))
    }

    /// How many stored commits touched a given file (churn / hotspot signal).
    pub fn file_change_count(&self, path: &str) -> Result<i64> {
        let pattern = format!("%\"{}\"%", path);
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM commits WHERE files_json LIKE ?1",
            params![pattern],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Check if a commit exists in the store.
    pub fn has_commit(&self, hash: &str) -> Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM commits WHERE hash = ?1",
            params![hash],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    // ── Reasons ──────────────────────────────────────────────────────

    /// Insert a reason for a commit. `source` is "typed" or "draft".
    pub fn insert_reason(&self, commit_hash: &str, text: &str) -> Result<String> {
        self.insert_reason_with_source(commit_hash, text, "typed")
    }

    /// Insert a reason with an explicit source label.
    pub fn insert_reason_with_source(
        &self,
        commit_hash: &str,
        text: &str,
        source: &str,
    ) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.conn.execute(
            "INSERT INTO reasons (id, commit_hash, text, source) VALUES (?1, ?2, ?3, ?4)",
            params![id, commit_hash, text, source],
        )?;
        Ok(id)
    }

    /// Whether a reason with this id exists (dedup key for notes import).
    pub fn has_reason(&self, id: &str) -> Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM reasons WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    /// Insert a full reason record with a caller-supplied id — used when
    /// importing from git notes, where the id must stay stable across
    /// machines. Ignores duplicates.
    pub fn insert_reason_record(&self, reason: &ReasonRecord) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO reasons (id, commit_hash, text, created_at, source)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                reason.id,
                reason.commit_hash,
                reason.text,
                reason.created_at,
                reason.source,
            ],
        )?;
        Ok(())
    }

    /// All stored reasons (for the one-time export of a pre-notes store).
    pub fn get_all_reasons(&self) -> Result<Vec<ReasonRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, commit_hash, text, created_at, source FROM reasons",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ReasonRecord {
                id: row.get(0)?,
                commit_hash: row.get(1)?,
                text: row.get(2)?,
                created_at: row.get(3)?,
                source: row.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!(e))
    }

    /// Get reasons for a commit.
    pub fn get_reasons_for_commit(&self, commit_hash: &str) -> Result<Vec<ReasonRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, commit_hash, text, created_at, source FROM reasons WHERE commit_hash = ?1",
        )?;
        let rows = stmt.query_map(params![commit_hash], |row| {
            Ok(ReasonRecord {
                id: row.get(0)?,
                commit_hash: row.get(1)?,
                text: row.get(2)?,
                created_at: row.get(3)?,
                source: row.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!(e))
    }

    /// Get recent reasons (for `why log`).
    pub fn get_recent_reasons(&self, limit: usize) -> Result<Vec<(ReasonRecord, CommitRecord)>> {
        let mut stmt = self.conn.prepare(
            "SELECT r.id, r.commit_hash, r.text, r.created_at, r.source,
                    c.hash, c.author, c.timestamp, c.message, c.files_json, c.lines_changed, c.branch
             FROM reasons r
             JOIN commits c ON r.commit_hash = c.hash
             ORDER BY c.timestamp DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok((
                ReasonRecord {
                    id: row.get(0)?,
                    commit_hash: row.get(1)?,
                    text: row.get(2)?,
                    created_at: row.get(3)?,
                    source: row.get(4)?,
                },
                CommitRecord {
                    hash: row.get(5)?,
                    author: row.get(6)?,
                    timestamp: row.get(7)?,
                    message: row.get(8)?,
                    files_json: row.get(9)?,
                    lines_changed: row.get(10)?,
                    branch: row.get(11)?,
                },
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!(e))
    }

    /// Get the total number of stored reasons.
    pub fn reason_count(&self) -> Result<i64> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM reasons", [], |row| row.get(0))?;
        Ok(count)
    }

    /// Get the total number of stored commits.
    pub fn commit_count(&self) -> Result<i64> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM commits", [], |row| row.get(0))?;
        Ok(count)
    }

    // ── Embeddings ───────────────────────────────────────────────────

    /// Store an embedding vector.
    pub fn insert_embedding(
        &self,
        source_type: &str,
        source_id: &str,
        vector: &[f32],
        model: &str,
    ) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let blob = vector_to_blob(vector);
        self.conn.execute(
            "INSERT OR REPLACE INTO embeddings (id, source_type, source_id, vector_blob, model, dim)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, source_type, source_id, blob, model, vector.len() as i64],
        )?;
        Ok(id)
    }

    /// Check if an embedding exists for a given source.
    pub fn has_embedding(&self, source_type: &str, source_id: &str) -> Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM embeddings WHERE source_type = ?1 AND source_id = ?2",
            params![source_type, source_id],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    /// Get all embeddings (for brute-force cosine search).
    pub fn get_all_embeddings(&self) -> Result<Vec<EmbeddingRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, source_type, source_id, vector_blob, model, dim FROM embeddings",
        )?;
        let rows = stmt.query_map([], |row| {
            let blob: Vec<u8> = row.get(3)?;
            let dim: usize = row.get::<_, i64>(5)? as usize;
            Ok(EmbeddingRecord {
                id: row.get(0)?,
                source_type: row.get(1)?,
                source_id: row.get(2)?,
                vector: blob_to_vector(&blob, dim),
                model: row.get(4)?,
                dim,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!(e))
    }

    /// Get embedding count.
    pub fn embedding_count(&self) -> Result<i64> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM embeddings", [], |row| row.get(0))?;
        Ok(count)
    }

    // ── Config ───────────────────────────────────────────────────────

    /// Get a config value.
    pub fn get_config(&self, key: &str) -> Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT value FROM config WHERE key = ?1")?;
        let mut rows = stmt.query_map(params![key], |row| row.get::<_, String>(0))?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// Set a config value.
    pub fn set_config(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO config (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    /// Get all config entries.
    pub fn get_all_config(&self) -> Result<HashMap<String, String>> {
        let mut stmt = self.conn.prepare("SELECT key, value FROM config")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut map = HashMap::new();
        for r in rows {
            let (k, v) = r?;
            map.insert(k, v);
        }
        Ok(map)
    }

    // ── Lookups for search ──────────────────────────────────────────

    /// Look up the source text for a given embedding source_type + source_id.
    /// Returns (text, commit_hash).
    pub fn lookup_source(&self, source_type: &str, source_id: &str) -> Result<Option<(String, String)>> {
        match source_type {
            "reason" => {
                let mut stmt = self.conn.prepare(
                    "SELECT text, commit_hash FROM reasons WHERE id = ?1",
                )?;
                let mut rows = stmt.query_map(params![source_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                match rows.next() {
                    Some(r) => Ok(Some(r?)),
                    None => Ok(None),
                }
            }
            "commit" => {
                let mut stmt = self.conn.prepare(
                    "SELECT message, hash FROM commits WHERE hash = ?1",
                )?;
                let mut rows = stmt.query_map(params![source_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                match rows.next() {
                    Some(r) => Ok(Some(r?)),
                    None => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }
}

// ── Helpers ──────────────────────────────────────────────────────────

/// Convert f32 vector to byte blob for SQLite storage.
fn vector_to_blob(vector: &[f32]) -> Vec<u8> {
    let mut blob = Vec::with_capacity(vector.len() * 4);
    for &v in vector {
        blob.extend_from_slice(&v.to_le_bytes());
    }
    blob
}

/// Convert byte blob back to f32 vector.
fn blob_to_vector(blob: &[u8], dim: usize) -> Vec<f32> {
    let mut vector = Vec::with_capacity(dim);
    for chunk in blob.chunks_exact(4) {
        vector.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    vector
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vector_roundtrip() {
        let v = vec![1.0_f32, -0.5, 0.0, 3.14159];
        let blob = vector_to_blob(&v);
        let v2 = blob_to_vector(&blob, v.len());
        assert_eq!(v, v2);
    }

    #[test]
    fn test_store_basic_ops() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("test.db");
        let store = Store::open(&db_path)?;

        // Insert a commit
        let commit = CommitRecord {
            hash: "abc123".into(),
            author: "test <test@example.com>".into(),
            timestamp: 1700000000,
            message: "fix: handle edge case in parser".into(),
            files_json: r#"["src/parser.rs"]"#.into(),
            lines_changed: 42,
            branch: Some("main".into()),
        };
        store.insert_commit(&commit)?;
        assert!(store.has_commit("abc123")?);

        // Insert a reason
        let reason_id = store.insert_reason("abc123", "The parser was crashing on empty input")?;
        let reasons = store.get_reasons_for_commit("abc123")?;
        assert_eq!(reasons.len(), 1);
        assert_eq!(reasons[0].text, "The parser was crashing on empty input");

        // Insert an embedding
        let vec = vec![0.1, 0.2, 0.3];
        store.insert_embedding("reason", &reason_id, &vec, "test-model")?;
        let embeddings = store.get_all_embeddings()?;
        assert_eq!(embeddings.len(), 1);
        assert_eq!(embeddings[0].vector, vec);

        // Config
        store.set_config("test_key", "test_value")?;
        assert_eq!(store.get_config("test_key")?.unwrap(), "test_value");

        Ok(())
    }
}
