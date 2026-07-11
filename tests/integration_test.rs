use anyhow::Result;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

/// Helper: create a temporary git repo with an initial commit.
fn setup_test_repo() -> Result<TempDir> {
    let dir = TempDir::new()?;
    let path = dir.path();

    // Init git repo
    Command::new("git")
        .args(["init"])
        .current_dir(path)
        .output()?;

    Command::new("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(path)
        .output()?;

    Command::new("git")
        .args(["config", "user.name", "Test User"])
        .current_dir(path)
        .output()?;

    // Create initial file and commit
    std::fs::write(path.join("README.md"), "# Test Project\n")?;
    Command::new("git")
        .args(["add", "."])
        .current_dir(path)
        .output()?;

    Command::new("git")
        .args(["commit", "-m", "initial commit"])
        .current_dir(path)
        .output()?;

    Ok(dir)
}

/// Helper: add a file, commit, and return the commit hash.
fn make_commit(path: &Path, filename: &str, content: &str, message: &str) -> Result<String> {
    std::fs::create_dir_all(path.join("src"))?;
    std::fs::write(path.join(filename), content)?;

    Command::new("git")
        .args(["add", "."])
        .current_dir(path)
        .output()?;

    Command::new("git")
        .args(["commit", "-m", message])
        .current_dir(path)
        .output()?;

    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(path)
        .output()?;

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod store_tests {
    use super::*;

    #[test]
    fn test_store_init_and_migrate() -> Result<()> {
        let dir = TempDir::new()?;
        let db_path = dir.path().join(".why").join("store.db");
        let store = why::store::Store::open(&db_path)?;

        // Should be able to get config
        let config = store.get_all_config()?;
        assert!(config.is_empty()); // No config set yet

        // Counts should be zero
        assert_eq!(store.commit_count()?, 0);
        assert_eq!(store.reason_count()?, 0);
        assert_eq!(store.embedding_count()?, 0);

        Ok(())
    }

    #[test]
    fn test_commit_and_reason_roundtrip() -> Result<()> {
        let dir = TempDir::new()?;
        let db_path = dir.path().join("store.db");
        let store = why::store::Store::open(&db_path)?;

        let commit = why::store::CommitRecord {
            hash: "abc1234567890".into(),
            author: "Alice <alice@example.com>".into(),
            timestamp: 1700000000,
            message: "refactor: extract auth middleware".into(),
            files_json: r#"["src/middleware.rs","src/auth.rs"]"#.into(),
            lines_changed: 150,
            branch: Some("refactor/auth-middleware".into()),
        };

        store.insert_commit(&commit)?;
        assert!(store.has_commit("abc1234567890")?);
        assert!(!store.has_commit("nonexistent")?);

        let reason_id = store.insert_reason(
            "abc1234567890",
            "Auth logic was scattered across 5 handlers, needed single entry point",
        )?;

        let reasons = store.get_reasons_for_commit("abc1234567890")?;
        assert_eq!(reasons.len(), 1);
        assert_eq!(
            reasons[0].text,
            "Auth logic was scattered across 5 handlers, needed single entry point"
        );

        assert_eq!(store.commit_count()?, 1);
        assert_eq!(store.reason_count()?, 1);

        Ok(())
    }

    #[test]
    fn test_embedding_storage_and_retrieval() -> Result<()> {
        let dir = TempDir::new()?;
        let db_path = dir.path().join("store.db");
        let store = why::store::Store::open(&db_path)?;

        let vector = vec![0.1_f32, -0.2, 0.3, 0.4, -0.5];
        store.insert_embedding("reason", "reason-1", &vector, "test-model")?;

        let all = store.get_all_embeddings()?;
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].source_type, "reason");
        assert_eq!(all[0].source_id, "reason-1");
        assert_eq!(all[0].vector, vector);

        Ok(())
    }
}

#[cfg(test)]
mod git_tests {
    use super::*;

    #[test]
    fn test_git_repo_open_and_head() -> Result<()> {
        let dir = setup_test_repo()?;
        let git_repo = why::git::GitRepo::open(dir.path())?;

        let info = git_repo.head_commit_info()?;
        assert_eq!(info.message.trim(), "initial commit");
        assert!(info.files.contains(&"README.md".to_string()));

        Ok(())
    }

    #[test]
    fn test_meaningful_analysis_large_change() -> Result<()> {
        let dir = setup_test_repo()?;

        // Create a file with many lines
        let big_content: String = (0..100)
            .map(|i| format!("line {}\n", i))
            .collect();
        make_commit(dir.path(), "src/big.rs", &big_content, "add big file")?;

        let git_repo = why::git::GitRepo::open(dir.path())?;
        let analysis = git_repo.analyze_meaningful(
            30,
            &["Cargo.toml".into(), "package.json".into()],
            &["src/".into()],
        )?;

        assert!(analysis.is_meaningful, "100-line change should be meaningful");
        assert!(
            analysis.reasons.iter().any(|r| r.contains("Large change")),
            "Should cite large change as reason"
        );

        Ok(())
    }

    #[test]
    fn test_meaningful_analysis_new_source_file() -> Result<()> {
        let dir = setup_test_repo()?;
        make_commit(dir.path(), "src/new_module.rs", "fn hello() {}", "add new module")?;

        let git_repo = why::git::GitRepo::open(dir.path())?;
        let analysis = git_repo.analyze_meaningful(
            1000, // High threshold so only new file triggers
            &[],
            &["src/".into()],
        )?;

        assert!(analysis.is_meaningful, "New source file should be meaningful");
        assert!(!analysis.new_source_files.is_empty());

        Ok(())
    }

    #[test]
    fn test_meaningful_analysis_dependency_change() -> Result<()> {
        let dir = setup_test_repo()?;
        make_commit(
            dir.path(),
            "Cargo.toml",
            "[package]\nname = \"test\"\n",
            "add cargo.toml",
        )?;

        let git_repo = why::git::GitRepo::open(dir.path())?;
        let analysis = git_repo.analyze_meaningful(
            1000,
            &["Cargo.toml".into()],
            &[],
        )?;

        assert!(analysis.is_meaningful, "Dependency change should be meaningful");
        assert!(!analysis.dependency_changes.is_empty());

        Ok(())
    }

    #[test]
    fn test_hook_install() -> Result<()> {
        let dir = setup_test_repo()?;
        let git_repo = why::git::GitRepo::open(dir.path())?;

        assert!(!git_repo.has_hook());
        git_repo.install_hook()?;
        assert!(git_repo.has_hook());

        // Verify the hook file exists and is executable
        let hook_path = git_repo.git_dir().join("hooks").join("post-commit");
        assert!(hook_path.exists());

        let content = std::fs::read_to_string(&hook_path)?;
        assert!(content.contains("why"));
        assert!(content.contains("capture"));

        Ok(())
    }
}

#[cfg(test)]
mod redaction_tests {
    use super::*;

    #[test]
    fn test_redact_api_key() {
        let text = "Set API_KEY=sk-1234567890abcdef in the config";
        let redacted = why::git::redact_secrets(text);
        assert!(redacted.contains("[REDACTED]"), "Should redact API key pattern");
        assert!(!redacted.contains("sk-1234567890abcdef"));
    }

    #[test]
    fn test_redact_aws_key() {
        let text = "Using AKIAIOSFODNN7EXAMPLE for auth";
        let redacted = why::git::redact_secrets(text);
        assert!(redacted.contains("[REDACTED-AWS-KEY]"));
    }

    #[test]
    fn test_no_redact_normal_text() {
        let text = "Fixed the parser to handle edge cases better";
        let redacted = why::git::redact_secrets(text);
        assert_eq!(text, redacted);
    }
}

/// Deterministic embedder for tests: feature-hashed bag of words. Texts that
/// share tokens get high cosine similarity; disjoint texts get ~0. No model
/// download, no network.
struct MockEmbedder;

impl why::embed::EmbeddingProvider for MockEmbedder {
    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let mut v = vec![0.0_f32; 64];
        for token in text.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
            if token.len() < 3 {
                continue;
            }
            // FNV-1a
            let mut h: u64 = 0xcbf29ce484222325;
            for b in token.bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            let idx = (h % 64) as usize;
            let sign = if (h >> 32) & 1 == 1 { 1.0 } else { -1.0 };
            v[idx] += sign;
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in v.iter_mut() {
                *x /= norm;
            }
        }
        Ok(v)
    }

    fn model_name(&self) -> &str {
        "mock-hash-64"
    }

    fn dimension(&self) -> usize {
        64
    }
}

#[cfg(test)]
mod backfill_tests {
    use super::*;

    #[test]
    fn test_backfill_ingests_existing_history() -> Result<()> {
        let dir = setup_test_repo()?;
        make_commit(dir.path(), "src/auth.rs", "fn login() {}", "add login handler")?;
        make_commit(
            dir.path(),
            "src/limit.rs",
            "fn limit() {}",
            "add rate limiting to login endpoint",
        )?;

        let db = TempDir::new()?;
        let store = why::store::Store::open(&db.path().join("store.db"))?;
        let git_repo = why::git::GitRepo::open(dir.path())?;

        let added = why::core::backfill_commits(&store, &git_repo, 100, |_, _| {})?;
        assert_eq!(added, 3, "initial + 2 commits should be ingested");
        assert_eq!(store.commit_count()?, 3);

        // Backfill stores rows only — embedding is deferred
        assert_eq!(store.embedding_count()?, 0);
        assert_eq!(why::core::pending_count(&store)?, 3);

        // Re-running is idempotent
        let added_again = why::core::backfill_commits(&store, &git_repo, 100, |_, _| {})?;
        assert_eq!(added_again, 0);
        assert_eq!(store.commit_count()?, 3);

        Ok(())
    }

    #[test]
    fn test_ensure_indexed_then_search_finds_relevant_commit() -> Result<()> {
        let dir = setup_test_repo()?;
        make_commit(
            dir.path(),
            "src/limit.rs",
            "fn limit() {}",
            "add rate limiting to login endpoint",
        )?;
        make_commit(dir.path(), "docs.md", "# Docs", "update readme documentation")?;

        let db = TempDir::new()?;
        let store = why::store::Store::open(&db.path().join("store.db"))?;
        let git_repo = why::git::GitRepo::open(dir.path())?;
        let embedder = MockEmbedder;

        why::core::backfill_commits(&store, &git_repo, 100, |_, _| {})?;
        let indexed = why::core::ensure_indexed(&store, &embedder, |_, _| {})?;
        assert_eq!(indexed, 3);
        assert_eq!(why::core::pending_count(&store)?, 0);

        let results = why::core::search(&store, &embedder, "rate limiting on login", 3)?;
        assert!(!results.is_empty(), "search should return matches");
        assert!(
            results[0].commit_message.contains("rate limiting"),
            "most relevant commit should rank first, got: {}",
            results[0].commit_message
        );

        Ok(())
    }

    #[test]
    fn test_reason_can_attach_to_backfilled_commit() -> Result<()> {
        let dir = setup_test_repo()?;
        make_commit(dir.path(), "src/a.rs", "fn a() {}", "add module a")?;

        let db = TempDir::new()?;
        let store = why::store::Store::open(&db.path().join("store.db"))?;
        let git_repo = why::git::GitRepo::open(dir.path())?;

        // Commit already known via backfill…
        why::core::backfill_commits(&store, &git_repo, 100, |_, _| {})?;

        // …but a reason captured afterwards must still be stored.
        let result = why::core::capture_commit(
            &store,
            &git_repo,
            Some("module a isolates parser experiments"),
            "typed",
        )?;
        assert!(result.was_duplicate);
        assert!(result.reason_stored);

        let reasons = store.get_reasons_for_commit(&result.hash)?;
        assert_eq!(reasons.len(), 1);
        assert_eq!(reasons[0].source, "typed");

        Ok(())
    }
}

#[cfg(test)]
mod file_story_tests {
    use super::*;

    #[test]
    fn test_commits_touching_file_and_churn() -> Result<()> {
        let db = TempDir::new()?;
        let store = why::store::Store::open(&db.path().join("store.db"))?;

        for (i, files) in [
            r#"["src/pay.rs","src/hook.rs"]"#,
            r#"["src/pay.rs"]"#,
            r#"["src/other.rs"]"#,
        ]
        .iter()
        .enumerate()
        {
            store.insert_commit(&why::store::CommitRecord {
                hash: format!("hash{}", i),
                author: "a <a@a>".into(),
                timestamp: 1700000000 + i as i64,
                message: format!("commit {}", i),
                files_json: files.to_string(),
                lines_changed: 10,
                branch: None,
            })?;
        }

        let touching = store.commits_touching_file("src/pay.rs", 100)?;
        assert_eq!(touching.len(), 2);
        // Newest first
        assert_eq!(touching[0].hash, "hash1");

        assert_eq!(store.file_change_count("src/pay.rs")?, 2);
        assert_eq!(store.file_change_count("src/other.rs")?, 1);
        // Exact-path matching: no partial-path false positives
        assert_eq!(store.file_change_count("src/pay")?, 0);

        Ok(())
    }
}

#[cfg(test)]
mod anti_hallucination_tests {
    #[test]
    fn test_synthesis_prompt_forbids_outside_knowledge() {
        let p = why::llm::SYNTHESIS_SYSTEM_PROMPT;
        assert!(p.contains("ONLY"), "prompt must restrict to provided context");
        assert!(
            p.contains("Not enough recorded context"),
            "prompt must define the refusal phrase"
        );
        assert!(p.contains("cite"), "prompt must require citations");
    }
}

#[cfg(test)]
mod cosine_tests {
    use super::*;

    #[test]
    fn test_cosine_similarity_basic() {
        let a = vec![1.0, 0.0, 0.0];
        let b = vec![1.0, 0.0, 0.0];
        let sim = why::embed::cosine_similarity(&a, &b);
        assert!((sim - 1.0).abs() < 1e-6, "Identical vectors should have similarity 1.0");
    }

    #[test]
    fn test_cosine_similarity_orthogonal() {
        let a = vec![1.0, 0.0];
        let b = vec![0.0, 1.0];
        let sim = why::embed::cosine_similarity(&a, &b);
        assert!(sim.abs() < 1e-6, "Orthogonal vectors should have similarity ~0");
    }

    #[test]
    fn test_cosine_different_lengths() {
        let a = vec![1.0, 2.0];
        let b = vec![1.0];
        let sim = why::embed::cosine_similarity(&a, &b);
        assert_eq!(sim, 0.0, "Different length vectors should return 0");
    }
}
