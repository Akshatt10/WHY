pub mod local;

use anyhow::Result;

use crate::config::WhyConfig;

/// Create the configured embedding provider (local is the only backend for
/// now; unknown values fall back to local with a warning).
pub fn create_provider(config: &WhyConfig) -> Result<Box<dyn EmbeddingProvider>> {
    match config.embedding_provider.as_str() {
        "local" | "" => Ok(Box::new(local::LocalEmbeddingProvider::new()?)),
        other => {
            eprintln!(
                "  warning: unknown embedding provider '{}', falling back to local",
                other
            );
            Ok(Box::new(local::LocalEmbeddingProvider::new()?))
        }
    }
}

/// Trait for embedding providers — abstracts local vs cloud backends.
pub trait EmbeddingProvider: Send + Sync {
    /// Embed a single text string. Returns a vector of f32.
    fn embed(&self, text: &str) -> Result<Vec<f32>>;

    /// Embed multiple texts (batch). Default impl calls embed() in a loop.
    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        texts.iter().map(|t| self.embed(t)).collect()
    }

    /// The model name for tracking in the embeddings table.
    fn model_name(&self) -> &str;

    /// The dimension of the output vectors.
    fn dimension(&self) -> usize;
}

/// Cosine similarity between two vectors.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }

    let mut dot = 0.0_f32;
    let mut norm_a = 0.0_f32;
    let mut norm_b = 0.0_f32;

    for i in 0..a.len() {
        dot += a[i] * b[i];
        norm_a += a[i] * a[i];
        norm_b += b[i] * b[i];
    }

    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cosine_identical() {
        let v = vec![1.0, 2.0, 3.0];
        let sim = cosine_similarity(&v, &v);
        assert!((sim - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_cosine_orthogonal() {
        let a = vec![1.0, 0.0];
        let b = vec![0.0, 1.0];
        let sim = cosine_similarity(&a, &b);
        assert!(sim.abs() < 1e-6);
    }

    #[test]
    fn test_cosine_opposite() {
        let a = vec![1.0, 0.0];
        let b = vec![-1.0, 0.0];
        let sim = cosine_similarity(&a, &b);
        assert!((sim - (-1.0)).abs() < 1e-6);
    }
}
