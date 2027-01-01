//! The voice bar: how every pop-up shows that it listens, and lets the owner start and stop.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSView};

use super::button::IconButton;
use super::color::Ink;
use super::label::Label;
use super::layout::line;
use super::tip::Side;
use super::waveform::{Motion, Waveform};
use crate::level::Level;

/// The size of the button. It is as high as the wave, so that nothing moves when that comes, and
/// as wide as the logo, so that both are in line.
const WIDTH: f64 = super::logo::SIDE;
const HEIGHT: f64 = 24.0;
const SYMBOL: f64 = 15.0;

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

/// The microphone button with the wave and the words that say what it is doing beside it. It
/// belongs at the lower left of a pop-up.
pub(in crate::ui) struct VoiceBar {
    view: Retained<NSStackView>,
    microphone: IconButton,
    waveform: Waveform,
    words: Label,
}

impl VoiceBar {
    /// A bar that shows this level. A click on the microphone is for the pop-up to act on.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        level: Level,
        on_click: impl Fn() + 'static,
    ) -> Self {
        let microphone = IconButton::new(mtm, Side::Above, on_click).sized(WIDTH, HEIGHT, SYMBOL);
        let waveform = Waveform::new(mtm, level);
        let words = Label::small(mtm);
        let view = line(mtm, &[microphone.view(), waveform.view(), words.view()]);
        let bar = Self {
            view,
            microphone,
            waveform,
            words,
        };
        bar.set(Listening::Off);
        bar
    }

    /// The same without words, for a pop-up that has them elsewhere.
    pub(in crate::ui) fn without_words(self) -> Self {
        self.view.removeView(self.words.view());
        self
    }

    /// Shows what the microphone is doing.
    pub(in crate::ui) fn set(&self, listening: Listening) {
        let (image, ink, label) = match listening {
            Listening::Off => ("mic", Ink::Plain, "Dictate"),
            Listening::Starting | Listening::WaitingForPermission | Listening::Finishing => {
                ("mic", Ink::Strong, "Stop dictating")
            }
            Listening::On => ("mic.fill", Ink::Strong, "Stop dictating"),
        };
        self.microphone.set(image, label, "", ink);
        self.waveform.set(motion(listening));
        self.words.set(status(listening));
    }

    /// Stops all movement, as the pop-up goes.
    pub(in crate::ui) fn rest(&self) {
        self.waveform.set(Motion::Hidden);
        self.microphone.end_tip();
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}

/// What the microphone is doing, in words.
pub(in crate::ui) fn status(listening: Listening) -> &'static str {
    match listening {
        Listening::Starting => "Starting…",
        Listening::WaitingForPermission => "Waiting for microphone permission",
        Listening::On => "Listening",
        Listening::Finishing => "Finishing…",
        Listening::Off => "",
    }
}

/// The wave moves only while the microphone is on.
fn motion(listening: Listening) -> Motion {
    match listening {
        Listening::Off => Motion::Hidden,
        Listening::Starting | Listening::WaitingForPermission | Listening::Finishing => {
            Motion::Resting
        }
        Listening::On => Motion::Moving,
    }
}
