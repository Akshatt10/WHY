use std::collections::HashMap;

/// Parse a comma-separated config list ("Cargo.toml, package.json").
fn parse_list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Application configuration, loaded from SQLite config table + env vars.
#[derive(Debug, Clone)]
pub struct WhyConfig {
    /// Minimum lines changed to trigger a prompt
    pub min_lines_changed: usize,
    /// Dependency manifest filenames that trigger a prompt
    pub dependency_manifests: Vec<String>,
    /// Source directory prefixes (new files here trigger a prompt)
    pub source_dirs: Vec<String>,
    /// Hotspot threshold: files changed more than this count are hotspots
    pub hotspot_threshold: usize,
    /// Timeout in seconds for the commit prompt (0 = no timeout)
    pub prompt_timeout_secs: u64,
    /// Embedding provider: "local" or "openai"
    pub embedding_provider: String,
    /// LLM provider: "none", "openai", "anthropic", "ollama"
    pub llm_provider: String,
    /// OpenAI API key (from env)
    pub openai_api_key: Option<String>,
    /// Anthropic API key (from env)
    pub anthropic_api_key: Option<String>,
    /// Ollama base URL
    pub ollama_url: String,
    /// LLM model name
    pub llm_model: String,
    /// Number of top results for retrieval
    pub top_k: usize,
    /// Confidence threshold below which we show raw matches
    pub confidence_threshold: f32,
    /// How many historical commits `why init` ingests (0 = skip backfill)
    pub backfill_limit: usize,
    /// Whether to auto-draft reasons at the commit prompt
    pub draft_enabled: bool,
    /// Allow cloud LLMs (openai/anthropic) to draft reasons. Off by default —
    /// drafting sends commit metadata on every commit, so it's opt-in.
    /// Local ollama is always allowed.
    pub draft_use_cloud_llm: bool,
    /// Where reasons live: "notes" (git notes under refs/notes/why — shared
    /// with the team through the git remote) or "local" (SQLite only, the
    /// pre-v0.2 behavior).
    pub sync_mode: String,
}

impl Default for WhyConfig {
    fn default() -> Self {
        Self {
            min_lines_changed: 30,
            dependency_manifests: vec![
                "Cargo.toml".into(),
                "package.json".into(),
                "go.mod".into(),
                "requirements.txt".into(),
                "Pipfile".into(),
                "pyproject.toml".into(),
                "Gemfile".into(),
                "pom.xml".into(),
                "build.gradle".into(),
                "composer.json".into(),
            ],
            source_dirs: vec![
                "src/".into(),
                "lib/".into(),
                "app/".into(),
                "pkg/".into(),
                "internal/".into(),
                "cmd/".into(),
            ],
            hotspot_threshold: 20,
            prompt_timeout_secs: 30,
            embedding_provider: "local".into(),
            llm_provider: "none".into(),
            openai_api_key: std::env::var("OPENAI_API_KEY").ok(),
            anthropic_api_key: std::env::var("ANTHROPIC_API_KEY").ok(),
            ollama_url: std::env::var("OLLAMA_URL")
                .unwrap_or_else(|_| "http://localhost:11434".into()),
            llm_model: std::env::var("WHY_LLM_MODEL")
                .unwrap_or_else(|_| "gpt-4o-mini".into()),
            top_k: 10,
            confidence_threshold: 0.3,
            backfill_limit: 1000,
            draft_enabled: true,
            draft_use_cloud_llm: false,
            sync_mode: "notes".into(),
        }
    }
}

impl WhyConfig {
    /// Load config from the SQLite config table, overlaying env vars.
    pub fn load(config_entries: &HashMap<String, String>) -> Self {
        let mut cfg = Self::default();

        if let Some(v) = config_entries.get("min_lines_changed") {
            if let Ok(n) = v.parse() {
                cfg.min_lines_changed = n;
            }
        }
        if let Some(v) = config_entries.get("hotspot_threshold") {
            if let Ok(n) = v.parse() {
                cfg.hotspot_threshold = n;
            }
        }
        if let Some(v) = config_entries.get("prompt_timeout_secs") {
            if let Ok(n) = v.parse() {
                cfg.prompt_timeout_secs = n;
            }
        }
        if let Some(v) = config_entries.get("embedding_provider") {
            cfg.embedding_provider = v.clone();
        }
        if let Some(v) = config_entries.get("llm_provider") {
            cfg.llm_provider = v.clone();
        }
        if let Some(v) = config_entries.get("llm_model") {
            cfg.llm_model = v.clone();
        }
        if let Some(v) = config_entries.get("top_k") {
            if let Ok(n) = v.parse() {
                cfg.top_k = n;
            }
        }
        if let Some(v) = config_entries.get("confidence_threshold") {
            if let Ok(n) = v.parse() {
                cfg.confidence_threshold = n;
            }
        }
        if let Some(v) = config_entries.get("ollama_url") {
            cfg.ollama_url = v.clone();
        }
        if let Some(v) = config_entries.get("backfill_limit") {
            if let Ok(n) = v.parse() {
                cfg.backfill_limit = n;
            }
        }
        if let Some(v) = config_entries.get("draft_enabled") {
            cfg.draft_enabled = v == "true" || v == "1";
        }
        if let Some(v) = config_entries.get("draft_use_cloud_llm") {
            cfg.draft_use_cloud_llm = v == "true" || v == "1";
        }
        if let Some(v) = config_entries.get("sync_mode") {
            cfg.sync_mode = v.clone();
        }
        if let Some(v) = config_entries.get("dependency_manifests") {
            cfg.dependency_manifests = parse_list(v);
        }
        if let Some(v) = config_entries.get("source_dirs") {
            cfg.source_dirs = parse_list(v);
        }

        // Env vars always override stored config
        if let Ok(v) = std::env::var("OPENAI_API_KEY") {
            cfg.openai_api_key = Some(v);
        }
        if let Ok(v) = std::env::var("ANTHROPIC_API_KEY") {
            cfg.anthropic_api_key = Some(v);
        }
        if let Ok(v) = std::env::var("WHY_EMBEDDING_PROVIDER") {
            cfg.embedding_provider = v;
        }
        if let Ok(v) = std::env::var("WHY_LLM_PROVIDER") {
            cfg.llm_provider = v;
        }
        if let Ok(v) = std::env::var("WHY_LLM_MODEL") {
            cfg.llm_model = v;
        }
        if let Ok(v) = std::env::var("WHY_SYNC_MODE") {
            cfg.sync_mode = v;
        }

        cfg
    }

    /// Whether reasons are stored in (and synced through) git notes.
    pub fn notes_enabled(&self) -> bool {
        self.sync_mode != "local"
    }

    /// Check if an LLM backend is configured and available.
    pub fn has_llm(&self) -> bool {
        match self.llm_provider.as_str() {
            "none" | "" => false,
            "openai" => self.openai_api_key.is_some(),
            "anthropic" => self.anthropic_api_key.is_some(),
            "ollama" => true, // Assumes local ollama is running
            _ => false,
        }
    }
}
