use crate::git::{CommitInfo, MeaningfulAnalysis};
use crate::llm::{self, LlmProvider};

/// Auto-draft a one-line reason for a commit so the developer can accept it
/// with Enter instead of authoring one. An LLM draft is only attempted when a
/// provider is passed in — callers must only pass local providers (ollama)
/// unless the user explicitly opted into sending commit data to the cloud.
pub fn generate_draft(
    info: &CommitInfo,
    analysis: &MeaningfulAnalysis,
    llm: Option<&dyn LlmProvider>,
) -> Option<String> {
    if let Some(llm) = llm {
        let user_msg = format!(
            "Commit message: {}\nBranch: {}\nFiles: {}\nLines changed: {}\nTriggers: {}",
            info.message.trim(),
            info.branch.as_deref().unwrap_or("(unknown)"),
            info.files.join(", "),
            info.lines_changed,
            analysis.reasons.join("; "),
        );
        if let Ok(draft) = llm.generate(llm::DRAFT_SYSTEM_PROMPT, &user_msg) {
            let clean = draft.trim().trim_matches('"').trim();
            if !clean.is_empty() && clean.len() <= 200 && !clean.contains('\n') {
                return Some(clean.to_string());
            }
        }
    }
    heuristic_draft(info, analysis)
}

/// Draft from signals the developer already produced: branch name and the
/// shape of the change. No model, no network — always available.
pub fn heuristic_draft(info: &CommitInfo, analysis: &MeaningfulAnalysis) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();

    if let Some(branch) = info.branch.as_deref() {
        if let Some(h) = humanize_branch(branch) {
            parts.push(h);
        }
    }
    if !analysis.dependency_changes.is_empty() {
        parts.push(format!(
            "updated dependencies ({})",
            analysis.dependency_changes.join(", ")
        ));
    }
    if !analysis.new_source_files.is_empty() {
        parts.push(format!(
            "introduced {}",
            analysis.new_source_files.join(", ")
        ));
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("; "))
    }
}

/// Turn an intent-bearing branch name into readable text:
/// "fix/stripe-double-charge" → "fix: stripe double charge".
/// Returns None for uninformative branches (main, master, ...).
pub fn humanize_branch(branch: &str) -> Option<String> {
    const BORING: &[&str] = &[
        "main", "master", "develop", "dev", "trunk", "HEAD", "staging", "release",
    ];
    if BORING.contains(&branch) {
        return None;
    }

    const TYPE_PREFIXES: &[&str] = &[
        "fix", "bugfix", "hotfix", "feat", "feature", "chore", "refactor", "perf", "docs", "test",
    ];
    let (prefix, rest) = match branch.split_once('/') {
        Some((p, r)) if TYPE_PREFIXES.contains(&p) => (Some(p), r),
        _ => (None, branch),
    };

    let words = rest.replace(['-', '_'], " ").trim().to_string();
    if words.is_empty() {
        return None;
    }

    match prefix {
        Some(p) => Some(format!("{}: {}", p, words)),
        None => Some(words),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_with_type_prefix() {
        assert_eq!(
            humanize_branch("fix/stripe-double-charge").as_deref(),
            Some("fix: stripe double charge")
        );
        assert_eq!(
            humanize_branch("feature/user_onboarding").as_deref(),
            Some("feature: user onboarding")
        );
    }

    #[test]
    fn boring_branches_yield_nothing() {
        assert_eq!(humanize_branch("main"), None);
        assert_eq!(humanize_branch("master"), None);
        assert_eq!(humanize_branch("develop"), None);
    }

    #[test]
    fn plain_branch_is_humanized() {
        assert_eq!(
            humanize_branch("rate-limit-login").as_deref(),
            Some("rate limit login")
        );
    }
}
