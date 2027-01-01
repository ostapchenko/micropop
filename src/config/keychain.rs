//! The names that API keys are saved under in the Keychain. A key's account is the kind of
//! provider and its ID, such as `audio.deepgram`. Changing a name loses the keys saved under it.

/// The service that all keys are filed under.
pub(crate) const SERVICE: &str = super::app::ID;

/// The kind of a provider that turns speech into text, or reads aloud with the same key.
pub(crate) const AUDIO: &str = "audio";

/// The kind of a provider that writes text.
pub(crate) const TEXT: &str = "text";
