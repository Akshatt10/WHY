use super::LlmProvider;
use anyhow::{Context, Result};

/// Anthropic LLM provider (Claude).
pub struct AnthropicProvider {
    api_key: String,
    model: String,
    client: reqwest::blocking::Client,
}

impl AnthropicProvider {
    pub fn new(api_key: String, model: String) -> Self {
        let model = if model.starts_with("claude") {
            model
        } else {
            "claude-opus-4-8".to_string()
        };
        Self {
            api_key,
            model,
            client: reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(60))
                .build()
                .unwrap_or_default(),
        }
    }
}

impl LlmProvider for AnthropicProvider {
    fn generate(&self, system_prompt: &str, user_message: &str) -> Result<String> {
        let body = serde_json::json!({
            "model": self.model,
            "max_tokens": 1024,
            "system": system_prompt,
            "messages": [
                {"role": "user", "content": user_message}
            ],
        });

        let resp = self
            .client
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .context("Anthropic API request failed")?;

        let json: serde_json::Value = resp.json().context("Failed to parse Anthropic response")?;

        json["content"][0]["text"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| anyhow::anyhow!("Unexpected Anthropic response format"))
    }

    fn name(&self) -> &str {
        "anthropic"
    }
}
