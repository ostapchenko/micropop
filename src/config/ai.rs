//! The services that write text. Their first models are the ones for everyday writing, which are
//! fast and cost less than the largest.

use std::time::Duration;

/// Where Claude is.
pub(crate) const CLAUDE_URL: &str = "https://api.anthropic.com";
/// The Claude model used until another is chosen.
pub(crate) const CLAUDE_MODEL: &str = "claude-sonnet-5-6";
/// Which Claude models Settings suggests.
pub(crate) const CLAUDE_SUGGESTED: &str = "Suggested: claude-sonnet-5-6 for everyday writing, \
    claude-haiku-5-5 for quick and cheap answers, or claude-opus-5-6 for difficult tasks.";
/// The most Claude may write in one answer, thinking included. Rig knows no limit for models
/// newer than itself, and the service insists on one.
pub(crate) const CLAUDE_LIMIT: u64 = 32_000;

/// Where `OpenAI` is.
pub(crate) const OPENAI_URL: &str = "https://api.openai.com/v1";
/// The `OpenAI` model used until another is chosen.
pub(crate) const OPENAI_MODEL: &str = "gpt-6.1-terra";
/// Which `OpenAI` models Settings suggests.
pub(crate) const OPENAI_SUGGESTED: &str = "Suggested: gpt-6.1-terra for everyday writing, \
    gpt-6-luna for quick and cheap answers, or gpt-6.3-astra for difficult tasks. Some others in \
    the list cannot answer prompts.";

/// Where Ollama is, on this Mac.
pub(crate) const OLLAMA_URL: &str = "http://localhost:11434";
/// Which models for Ollama Settings suggests.
pub(crate) const OLLAMA_SUGGESTED: &str = "Suggested: gemma4 for everyday writing, or gemma4:e2b \
    for a smaller download. To get one, enter \"ollama pull gemma4\" in Terminal.";

/// How long the list of models may take.
pub(crate) const LIST_LIMIT: Duration = Duration::from_secs(15);
