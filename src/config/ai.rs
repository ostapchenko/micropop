//! The services that write text. Their first models are the ones for everyday writing, which are
//! fast and cost less than the largest.

use std::time::Duration;

/// Where Claude is.
pub(crate) const CLAUDE_URL: &str = "https://api.anthropic.com";
/// The Claude model used until another is chosen.
pub(crate) const CLAUDE_MODEL: &str = "claude-sonnet-5-6";
/// The most Claude may write in one answer, thinking included. Rig knows no limit for models
/// newer than itself, and the service insists on one.
pub(crate) const CLAUDE_LIMIT: u64 = 32_000;

/// Where `OpenAI` is.
pub(crate) const OPENAI_URL: &str = "https://api.openai.com/v1";
/// The `OpenAI` model used until another is chosen.
pub(crate) const OPENAI_MODEL: &str = "gpt-6.1-terra";

/// Where Ollama is, on this Mac.
pub(crate) const OLLAMA_URL: &str = "http://localhost:11434";

/// How long the list of models may take.
pub(crate) const LIST_LIMIT: Duration = Duration::from_secs(15);
