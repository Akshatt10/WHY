use super::LlmProvider;
use anyhow::{Context, Result};

/// Ollama LLM provider (local models).
pub struct OllamaProvider {
    base_url: String,
    model: String,
    client: reqwest::blocking::Client,
}

impl OllamaProvider {
    pub fn new(base_url: String, model: String) -> Self {
        let model = if model.is_empty() {
            "llama3.1".to_string()
        } else {
            model
        };
        Self {
            base_url,
            model,
            // Short-ish timeout: ollama is also used to draft reasons inside
            // the commit prompt, where a hung request must not wedge a commit.
            client: reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .unwrap_or_default(),
        }
    }
}

impl LlmProvider for OllamaProvider {
    fn generate(&self, system_prompt: &str, user_message: &str) -> Result<String> {
        let body = serde_json::json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": system_prompt},
                {"role": "user", "content": user_message}
            ],
            "stream": false,
        });

        let resp = self
            .client
            .post(format!("{}/api/chat", self.base_url))
            .json(&body)
            .send()
            .context("Ollama API request failed")?;

        let json: serde_json::Value = resp.json().context("Failed to parse Ollama response")?;

        json["message"]["content"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| anyhow::anyhow!("Unexpected Ollama response format"))
    }

    fn name(&self) -> &str {
        "ollama"
    }
}
