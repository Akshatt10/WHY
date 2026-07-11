use super::EmbeddingProvider;
use anyhow::{Context, Result};
use fastembed::{EmbeddingModel, InitOptions, TextEmbedding};

/// Local embedding provider using fastembed (ONNX runtime).
/// Works fully offline — no network calls, zero config.
pub struct LocalEmbeddingProvider {
    model: TextEmbedding,
    model_name: String,
    dim: usize,
}

impl LocalEmbeddingProvider {
    /// Create a new local embedding provider.
    /// Downloads the model on first use (~30MB) into a per-user cache shared
    /// across repos (never inside the repo itself).
    pub fn new() -> Result<Self> {
        let cache_dir = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE")) // Windows
            .map(|h| std::path::PathBuf::from(h).join(".cache").join("why").join("models"))
            .unwrap_or_else(|| std::path::PathBuf::from(".fastembed_cache"));

        let model = TextEmbedding::try_new(
            InitOptions::new(EmbeddingModel::AllMiniLML6V2)
                .with_cache_dir(cache_dir)
                .with_show_download_progress(true),
        )
        .context("Failed to initialize local embedding model")?;

        Ok(Self {
            model,
            model_name: "all-MiniLM-L6-v2".to_string(),
            dim: 384, // all-MiniLM-L6-v2 outputs 384-dim vectors
        })
    }
}

impl EmbeddingProvider for LocalEmbeddingProvider {
    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let results = self
            .model
            .embed(vec![text], None)
            .context("Embedding failed")?;
        results
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("No embedding returned"))
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        let owned: Vec<String> = texts.iter().map(|t| t.to_string()).collect();
        let refs: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
        self.model
            .embed(refs, None)
            .context("Batch embedding failed")
    }

    fn model_name(&self) -> &str {
        &self.model_name
    }

    fn dimension(&self) -> usize {
        self.dim
    }
}
