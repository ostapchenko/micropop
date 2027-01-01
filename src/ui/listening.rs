//! How a pop-up with a text box shows its microphone.

use objc2_app_kit::NSColor;

use super::controls::IconButton;
use super::waveform::Motion;

/// How far listening has come, as the owner sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listening {
    /// The microphone is not in use.
    Off,
    /// Getting ready; the microphone is not on yet.
    Starting,
    /// macOS is asking the owner to allow the microphone.
    WaitingForPermission,
    /// The microphone is on.
    On,
    /// The microphone is off and the last words are awaited.
    Finishing,
}

/// Has the microphone button offer to start or to stop.
pub(super) fn microphone_button(button: &IconButton, listening: Listening) {
    let (image, tint, words) = match listening {
        Listening::Off => ("mic", NSColor::secondaryLabelColor(), "Dictate"),
        Listening::Starting | Listening::WaitingForPermission | Listening::Finishing => {
            ("mic", NSColor::systemRedColor(), "Stop dictating")
        }
        Listening::On => ("mic.fill", NSColor::systemRedColor(), "Stop dictating"),
    };
    button.set(image, words, "", &tint);
}

/// What the microphone is doing, in words.
pub(super) fn status(listening: Listening) -> &'static str {
    match listening {
        Listening::Starting => "Starting…",
        Listening::WaitingForPermission => "Waiting for microphone permission",
        Listening::On => "Listening",
        Listening::Finishing => "Finishing…",
        Listening::Off => "",
    }
}

/// The wave moves only while the microphone is on.
pub(super) fn motion(listening: Listening) -> Motion {
    match listening {
        Listening::Off => Motion::Hidden,
        Listening::Starting | Listening::WaitingForPermission | Listening::Finishing => {
            Motion::Resting
        }
        Listening::On => Motion::Moving,
    }
}
