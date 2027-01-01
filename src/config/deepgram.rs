//! The Deepgram service.

use std::time::Duration;

/// Where speech is turned into text.
pub(crate) const LISTEN_URL: &str = "wss://api.deepgram.com/v1/listen";

/// Where the models are listed.
pub(crate) const MODELS_URL: &str = "https://api.deepgram.com/v1/models";

/// The model used until another is chosen.
pub(crate) const LISTEN_MODEL: &str = "nova-3";

/// Where text is read aloud.
pub(crate) const SPEAK_URL: &str = "wss://api.deepgram.com/v2/speak";

/// How long connecting, or getting the list of models, may take.
pub(crate) const CONNECT_LIMIT: Duration = Duration::from_secs(10);
