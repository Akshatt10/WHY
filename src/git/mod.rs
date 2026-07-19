use anyhow::{Context, Result};
use git2::{DiffOptions, Repository};
use std::path::{Path, PathBuf};

pub mod notes;

/// Git operations wrapper.
pub struct GitRepo {
    repo: Repository,
}

/// Info extracted from the most recent commit.
#[derive(Debug, Clone)]
pub struct CommitInfo {
    pub hash: String,
    pub author: String,
    pub timestamp: i64,
    pub message: String,
    pub files: Vec<String>,
    pub lines_changed: i64,
    /// Branch name at capture time (None for historical/backfilled commits).
    pub branch: Option<String>,
}

/// What occupies the post-commit hook slot.
#[derive(Debug, PartialEq, Eq)]
pub enum HookState {
    /// No post-commit hook at all.
    Missing,
    /// Our hook, current version.
    Current,
    /// Our hook, but an older script — safe to overwrite.
    Outdated,
    /// Someone else's hook — never overwrite it.
    Foreign,
}

/// Result of analyzing whether a commit is "meaningful."
#[derive(Debug)]
pub struct MeaningfulAnalysis {
    pub is_meaningful: bool,
    pub reasons: Vec<String>,
    pub lines_changed: i64,
    pub new_source_files: Vec<String>,
    pub dependency_changes: Vec<String>,
}

impl GitRepo {
    /// Open the git repository at (or containing) the given path.
    pub fn open(path: &Path) -> Result<Self> {
        let repo = Repository::discover(path)
            .with_context(|| format!("Not a git repository: {}", path.display()))?;
        Ok(Self { repo })
    }

    /// Get the repository root directory.
    pub fn workdir(&self) -> Result<PathBuf> {
        self.repo
            .workdir()
            .map(|p| p.to_path_buf())
            .ok_or_else(|| anyhow::anyhow!("Bare repository not supported"))
    }

    /// Get the .git directory path.
    pub fn git_dir(&self) -> PathBuf {
        self.repo.path().to_path_buf()
    }

    /// Get info about the HEAD commit.
    pub fn head_commit_info(&self) -> Result<CommitInfo> {
        let head = self.repo.head().context("No HEAD found")?;
        let commit = head.peel_to_commit().context("HEAD is not a commit")?;

        let hash = commit.id().to_string();
        let author = format!(
            "{} <{}>",
            commit.author().name().unwrap_or("unknown"),
            commit.author().email().unwrap_or("unknown")
        );
        let timestamp = commit.time().seconds();
        let message = commit.message().unwrap_or("").to_string();

        // Diff against parent to get files and lines changed
        let (files, lines_changed) = self.diff_commit(&commit)?;

        Ok(CommitInfo {
            hash,
            author,
            timestamp,
            message,
            files,
            lines_changed,
            branch: self.current_branch(),
        })
    }

    /// Name of the currently checked-out branch, if any (None on detached HEAD).
    pub fn current_branch(&self) -> Option<String> {
        let head = self.repo.head().ok()?;
        if !head.is_branch() {
            return None;
        }
        head.shorthand().map(|s| s.to_string())
    }

    /// Find the commit that last touched a specific line of a file (git blame).
    /// `path` is repo-relative; `line` is 1-based. Returns the commit hash.
    pub fn blame_line(&self, path: &Path, line: usize) -> Result<String> {
        let blame = self
            .repo
            .blame_file(path, None)
            .with_context(|| format!("Cannot blame {} — is it tracked?", path.display()))?;
        let hunk = blame
            .get_line(line)
            .ok_or_else(|| anyhow::anyhow!("Line {} not found in {}", line, path.display()))?;
        Ok(hunk.final_commit_id().to_string())
    }

    /// Get diff stats for a commit.
    fn diff_commit(&self, commit: &git2::Commit) -> Result<(Vec<String>, i64)> {
        let tree = commit.tree()?;

        let parent_tree = if commit.parent_count() > 0 {
            Some(commit.parent(0)?.tree()?)
        } else {
            None
        };

        let diff = self.repo.diff_tree_to_tree(
            parent_tree.as_ref(),
            Some(&tree),
            Some(DiffOptions::new().ignore_whitespace(true)),
        )?;

        let stats = diff.stats()?;
        let lines_changed = (stats.insertions() + stats.deletions()) as i64;

        let mut files = Vec::new();
        diff.foreach(
            &mut |delta, _progress| {
                if let Some(path) = delta.new_file().path() {
                    files.push(path.to_string_lossy().to_string());
                } else if let Some(path) = delta.old_file().path() {
                    files.push(path.to_string_lossy().to_string());
                }
                true
            },
            None,
            None,
            None,
        )?;

        Ok((files, lines_changed))
    }

    /// Analyze whether the HEAD commit is "meaningful" enough to prompt.
    pub fn analyze_meaningful(
        &self,
        min_lines: usize,
        dep_manifests: &[String],
        source_dirs: &[String],
    ) -> Result<MeaningfulAnalysis> {
        let info = self.head_commit_info()?;
        let mut analysis = MeaningfulAnalysis {
            is_meaningful: false,
            reasons: Vec::new(),
            lines_changed: info.lines_changed,
            new_source_files: Vec::new(),
            dependency_changes: Vec::new(),
        };

        // Walk the diff once: collect new source files and count changed lines
        // in files that carry intent (lockfiles/generated artifacts excluded).
        let head = self.repo.head()?.peel_to_commit()?;
        let tree = head.tree()?;
        let parent_tree = if head.parent_count() > 0 {
            Some(head.parent(0)?.tree()?)
        } else {
            None
        };
        let diff = self.repo.diff_tree_to_tree(
            parent_tree.as_ref(),
            Some(&tree),
            Some(DiffOptions::new().ignore_whitespace(true)),
        )?;
        let mut meaningful_lines: i64 = 0;
        diff.foreach(
            &mut |delta, _| {
                if delta.status() == git2::Delta::Added {
                    if let Some(path) = delta.new_file().path() {
                        let path_str = path.to_string_lossy();
                        for dir in source_dirs {
                            if path_str.starts_with(dir) {
                                analysis.new_source_files.push(path_str.to_string());
                                break;
                            }
                        }
                    }
                }
                true
            },
            None,
            None,
            Some(&mut |delta, _hunk, line| {
                if matches!(line.origin(), '+' | '-') {
                    let path = delta
                        .new_file()
                        .path()
                        .or_else(|| delta.old_file().path());
                    if let Some(p) = path {
                        if !is_noise_file(&p.to_string_lossy()) {
                            meaningful_lines += 1;
                        }
                    }
                }
                true
            }),
        )?;

        // Check 1: Lines changed exceeds threshold — noise files don't count,
        // so a lockfile refresh alone never triggers the prompt.
        if meaningful_lines as usize > min_lines {
            analysis.is_meaningful = true;
            let noise_note = if meaningful_lines < info.lines_changed {
                " excluding lockfiles/generated"
            } else {
                ""
            };
            analysis.reasons.push(format!(
                "Large change: {} lines modified{} (threshold: {})",
                meaningful_lines, noise_note, min_lines
            ));
        }
        if !analysis.new_source_files.is_empty() {
            analysis.is_meaningful = true;
            analysis.reasons.push(format!(
                "New source files: {}",
                analysis.new_source_files.join(", ")
            ));
        }

        // Check 3: Dependency manifest changes
        for file in &info.files {
            let basename = Path::new(file)
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            if dep_manifests.contains(&basename) {
                analysis.dependency_changes.push(file.clone());
            }
        }
        if !analysis.dependency_changes.is_empty() {
            analysis.is_meaningful = true;
            analysis.reasons.push(format!(
                "Dependency changes: {}",
                analysis.dependency_changes.join(", ")
            ));
        }

        Ok(analysis)
    }

    /// Marker identifying the current hook script version — bumped whenever
    /// the script changes so `why init` can upgrade stale installs.
    pub const HOOK_MARKER: &'static str = "why-hook-v2";

    /// Install (or upgrade) the post-commit hook.
    pub fn install_hook(&self) -> Result<PathBuf> {
        let hooks_dir = self.git_dir().join("hooks");
        std::fs::create_dir_all(&hooks_dir)?;

        let hook_path = hooks_dir.join("post-commit");
        // git runs hooks with stdin redirected to /dev/null, so an
        // interactive prompt must reattach the controlling terminal itself —
        // reading stdin directly never sees the developer's answer.
        let hook_script = r#"#!/bin/sh
# why: developer memory hook — captures engineering intent (why-hook-v2)
# This hook is installed by `why init`. Remove it with `rm .git/hooks/post-commit`

# Never run in CI
if [ -n "$CI" ] || [ -n "$CONTINUOUS_INTEGRATION" ]; then
    exit 0
fi

# Find the why binary
WHY_BIN=$(command -v why 2>/dev/null)
if [ -z "$WHY_BIN" ]; then
    # Try common cargo install paths
    for p in "$HOME/.cargo/bin/why" "/usr/local/bin/why"; do
        if [ -x "$p" ]; then
            WHY_BIN="$p"
            break
        fi
    done
fi
[ -z "$WHY_BIN" ] && exit 0

# git gives hooks /dev/null as stdin; reattach the terminal so the reason
# prompt can read the answer. Without a terminal (scripted commits, GUI
# clients) capture still runs — it stores metadata and never prompts.
if [ -t 2 ] && ( true < /dev/tty ) 2>/dev/null; then
    exec < /dev/tty
fi

"$WHY_BIN" capture --hook || true
"#;
        std::fs::write(&hook_path, hook_script)?;

        // Make executable
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&hook_path)?.permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&hook_path, perms)?;
        }

        Ok(hook_path)
    }

    /// State of the post-commit hook slot.
    pub fn hook_state(&self) -> HookState {
        let hook_path = self.git_dir().join("hooks").join("post-commit");
        if !hook_path.exists() {
            return HookState::Missing;
        }
        match std::fs::read_to_string(&hook_path) {
            Ok(content) if content.contains(Self::HOOK_MARKER) => HookState::Current,
            Ok(content) if content.contains("why") => HookState::Outdated,
            Ok(_) => HookState::Foreign,
            Err(_) => HookState::Foreign,
        }
    }

    /// Check if the post-commit hook is installed (any why version).
    pub fn has_hook(&self) -> bool {
        matches!(self.hook_state(), HookState::Current | HookState::Outdated)
    }

    /// Get recent commit hashes (for backfill / hotspot analysis).
    pub fn recent_commits(&self, count: usize) -> Result<Vec<String>> {
        let mut revwalk = self.repo.revwalk()?;
        revwalk.push_head()?;
        revwalk.set_sorting(git2::Sort::TIME)?;

        let hashes: Vec<String> = revwalk
            .take(count)
            .filter_map(|oid| oid.ok())
            .map(|oid| oid.to_string())
            .collect();

        Ok(hashes)
    }

    /// Get commit info by hash.
    pub fn commit_info_by_hash(&self, hash: &str) -> Result<CommitInfo> {
        let oid = git2::Oid::from_str(hash)?;
        let commit = self.repo.find_commit(oid)?;

        let author = format!(
            "{} <{}>",
            commit.author().name().unwrap_or("unknown"),
            commit.author().email().unwrap_or("unknown")
        );
        let timestamp = commit.time().seconds();
        let message = commit.message().unwrap_or("").to_string();
        let (files, lines_changed) = self.diff_commit(&commit)?;

        Ok(CommitInfo {
            hash: hash.to_string(),
            author,
            timestamp,
            message,
            files,
            lines_changed,
            branch: None,
        })
    }
}

/// Lockfiles and generated artifacts: high churn, zero intent. Excluded from
/// the "is this commit significant?" line count so a `cargo update` or
/// formatter sweep doesn't spend the prompt budget.
pub fn is_noise_file(path: &str) -> bool {
    const NOISE_FILES: &[&str] = &[
        "Cargo.lock",
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lockb",
        "poetry.lock",
        "Pipfile.lock",
        "uv.lock",
        "go.sum",
        "composer.lock",
        "Gemfile.lock",
        "packages.lock.json",
        "gradle.lockfile",
        "flake.lock",
    ];
    const NOISE_DIRS: &[&str] = &["node_modules", "vendor", "dist", "build", "target"];

    let basename = Path::new(path)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();

    NOISE_FILES.contains(&basename.as_str())
        || basename.ends_with(".min.js")
        || basename.ends_with(".min.css")
        || Path::new(path)
            .components()
            .any(|c| NOISE_DIRS.contains(&c.as_os_str().to_string_lossy().as_ref()))
}

/// Redact potential secrets from text.
pub fn redact_secrets(text: &str) -> String {
    let patterns = [
        // API keys, tokens, passwords
        (r"(?i)(api[_-]?key|token|secret|password|passwd|credential|auth)\s*[=:]\s*\S+", "[REDACTED]"),
        // AWS-style keys
        (r"AKIA[0-9A-Z]{16}", "[REDACTED-AWS-KEY]"),
        // Generic long hex/base64 strings that look like keys (40+ chars)
        (r#"['"][A-Za-z0-9+/=_\-]{40,}['"]"#, "[REDACTED-POSSIBLE-KEY]"),
    ];

    let mut result = text.to_string();
    for (pattern, replacement) in &patterns {
        if let Ok(re) = regex::Regex::new(pattern) {
            result = re.replace_all(&result, *replacement).to_string();
        }
    }
    result
}
