//! The Deepgram service.

use std::time::Duration;

/// Where speech is turned into text.
pub(crate) const LISTEN_URL: &str = "wss://api.deepgram.com/v1/listen";

/// Where text is read aloud.
pub(crate) const SPEAK_URL: &str = "wss://api.deepgram.com/v2/speak";

/// How long connecting may take.
pub(crate) const CONNECT_LIMIT: Duration = Duration::from_secs(10);
