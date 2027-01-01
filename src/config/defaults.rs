//! What is chosen until the owner chooses something else.

/// The shortcut that dictates.
pub(crate) const DICTATION_SHORTCUT: &str = "ctrl+shift+KeyM";
/// The shortcut that translates.
pub(crate) const TRANSLATION_SHORTCUT: &str = "ctrl+shift+KeyT";

/// The provider that turns speech into text.
pub(crate) const AUDIO: &str = "deepgram";
/// The provider that writes text.
pub(crate) const TEXT: &str = "claude";
/// The provider that reads aloud.
pub(crate) const VOICE: &str = "macos";

/// The languages offered for translating.
pub(crate) const LANGUAGES: [&str; 2] = ["en", "es"];
/// The one of them translated into.
pub(crate) const INTO: &str = "es";

/// A prompt Micropop comes with.
pub(crate) struct ReadyMade {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) shortcut: &'static str,
    pub(crate) instructions: &'static str,
}

/// The prompts Micropop comes with.
pub(crate) const PROMPTS: [ReadyMade; 2] = [
    ReadyMade {
        id: "refine",
        name: "Refine message",
        shortcut: "ctrl+shift+KeyE",
        instructions: "Improve the clarity, grammar and tone of the user's message. Keep its \
                       meaning and language. Reply only with the improved message, as plain \
                       text. Apply any follow-up requests to the latest version.",
    },
    ReadyMade {
        id: "question",
        name: "Quick question",
        shortcut: "ctrl+shift+KeyQ",
        instructions: "Answer briefly and directly.",
    },
];
