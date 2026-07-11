pub mod anthropic;
pub mod ollama;
pub mod openai;

use anyhow::Result;

use crate::config::WhyConfig;

/// Create the configured LLM provider, if any.
pub fn create_provider(config: &WhyConfig) -> Option<Box<dyn LlmProvider>> {
    match config.llm_provider.as_str() {
        "openai" => config.openai_api_key.as_ref().map(|key| {
            Box::new(openai::OpenAiProvider::new(
                key.clone(),
                config.llm_model.clone(),
            )) as Box<dyn LlmProvider>
        }),
        "anthropic" => config.anthropic_api_key.as_ref().map(|key| {
            Box::new(anthropic::AnthropicProvider::new(
                key.clone(),
                config.llm_model.clone(),
            )) as Box<dyn LlmProvider>
        }),
        "ollama" => Some(Box::new(ollama::OllamaProvider::new(
            config.ollama_url.clone(),
            config.llm_model.clone(),
        ))),
        _ => None,
    }
}

/// Trait for LLM providers — used only for answer synthesis in `why ask`.
pub trait LlmProvider: Send + Sync {
    /// Generate a response given a system prompt and user message.
    fn generate(&self, system_prompt: &str, user_message: &str) -> Result<String>;

    /// Provider name for display.
    fn name(&self) -> &str;
}

/// The anti-hallucination system prompt used for `why ask` synthesis.
pub const SYNTHESIS_SYSTEM_PROMPT: &str = r#"You are an engineering intent retrieval assistant for the "why" tool.

Your task is to answer questions about WHY code changes were made, using ONLY the context provided below.

HARD RULES:
1. ONLY use information from the provided context (commit messages, developer reasons, file lists, dates).
2. NEVER use outside knowledge, training data, or assumptions.
3. ALWAYS cite commit hashes when referencing specific changes. Use the format [<short_hash>].
4. If the provided context does not contain enough information to answer the question, respond with:
   "Not enough recorded context to answer this question confidently."
   Then show the closest matches you found.
5. Be concise and direct. Engineers want facts, not fluff.
6. When multiple commits are relevant, present them chronologically.
7. Include the developer's stated reason (if recorded) as a direct quote.

FORMAT:
- Start with a direct answer (1-2 sentences)
- Follow with supporting evidence from the context
- End with the commit citations used
"#;

/// System prompt for auto-drafting a commit reason at capture time.
/// Only used with local providers (ollama) unless the user explicitly
/// opts into sending commit data to a cloud LLM.
pub const DRAFT_SYSTEM_PROMPT: &str = r#"You draft a one-line explanation of WHY a code change was likely made.

Given a commit's message, branch, files, and stats, respond with ONE short sentence (max 20 words) describing the probable intent behind the change.

Rules:
- Respond with ONLY the sentence. No quotes, no preamble, no bullet points.
- Describe intent ("stop duplicate webhook charges"), not mechanics ("edited payment.rs").
- If the intent is genuinely unclear, summarize what area changed and the likely goal.
"#;

/// Build the user message for LLM synthesis from search results.
pub fn build_synthesis_prompt(query: &str, context: &str) -> String {
    format!(
        "## Question\n{}\n\n## Retrieved Context\n{}\n\n## Instructions\nAnswer the question using ONLY the context above. Cite commit hashes. If context is insufficient, say so.",
        query, context
    )
}
