//! Messages for the owner, whichever window shows them.

/// What the owner can do about a notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeAction {
    /// Open the part of Micropop's settings that is about dictation.
    OpenAudioSettings,
    /// Open the part of Micropop's settings that is about text providers.
    OpenTextSettings,
    /// Open the microphone permission in System Settings.
    OpenMicrophoneSettings,
    /// Open the Accessibility permission in System Settings.
    OpenAccessibilitySettings,
}

/// A message for the owner. It must never contain a key or dictated text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// Something failed.
    Error {
        /// What went wrong.
        text: String,
        /// What can be done about it.
        action: Option<NoticeAction>,
    },
    /// Something needs attention.
    Warning(String),
    /// Something worth knowing.
    Info(String),
}
