//! What moves on screen, and when.

use std::cell::RefCell;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAnimatablePropertyContainer, NSColor, NSView, NSWorkspace};
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};

/// Seconds between two pictures. Smooth enough for soft movement, at half the display's work.
pub(in crate::ui) const FRAME: f64 = 1.0 / 30.0;

/// From violet to pink, as red, green and blue.
const FIRST_COLOR: [f64; 3] = [0.46, 0.40, 1.0];
const LAST_COLOR: [f64; 3] = [0.93, 0.38, 0.80];

/// The color at `place`, from 0 at the left to 1 at the right.
pub(in crate::ui) fn gradient(place: f64, opacity: f64) -> Retained<NSColor> {
    let mix = |first: f64, last: f64| first + (last - first) * place;
    let [red, green, blue] = FIRST_COLOR;
    let [last_red, last_green, last_blue] = LAST_COLOR;
    NSColor::colorWithSRGBRed_green_blue_alpha(
        mix(red, last_red),
        mix(green, last_green),
        mix(blue, last_blue),
        opacity,
    )
}

/// Whether the owner has asked macOS for less motion.
pub(in crate::ui) fn is_reduced() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Lets a view that was just added appear softly.
pub(in crate::ui) fn fade_in(view: &NSView) {
    if !is_reduced() {
        view.setAlphaValue(0.0);
        view.animator().setAlphaValue(1.0);
    }
}

/// Asks for a new picture again and again while it runs, and costs nothing otherwise.
#[derive(Default)]
pub(in crate::ui) struct Ticker {
    timer: RefCell<Option<Retained<NSTimer>>>,
}

impl Ticker {
    pub(in crate::ui) fn is_running(&self) -> bool {
        self.timer.borrow().is_some()
    }

    pub(in crate::ui) fn start(&self, mtm: MainThreadMarker, next: impl Fn() + 'static) {
        self.stop();
        self.timer.replace(Some(timer(mtm, FRAME, true, next)));
    }

    pub(in crate::ui) fn stop(&self) {
        if let Some(timer) = self.timer.take() {
            timer.invalidate();
        }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        // The run loop would keep the timer going.
        self.stop();
    }
}

/// Runs `then` once, after this many seconds.
pub(in crate::ui) fn after(mtm: MainThreadMarker, seconds: f64, then: impl Fn() + 'static) {
    timer(mtm, seconds, false, then);
}

fn timer(
    _mtm: MainThreadMarker,
    seconds: f64,
    repeats: bool,
    then: impl Fn() + 'static,
) -> Retained<NSTimer> {
    let block = RcBlock::new(move |_| then());
    // SAFETY: this is the main thread and the timer runs on the main run loop, so the block and
    // what it refers to stay on the main thread.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(seconds, repeats, &block) };
    // Lets macOS combine the work with other work.
    timer.setTolerance(seconds / 5.0);
    // SAFETY: the constant is an immutable string that Foundation provides. The common modes
    // keep things moving while a menu is open.
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    timer
}

/// The part of `whole` to show after `shown`. The further behind, the bigger the step, so that
/// the typing is never late by much.
pub(in crate::ui) fn typed_further<'a>(shown: &str, whole: &'a str) -> &'a str {
    let Some(rest) = whole.strip_prefix(shown) else {
        return whole;
    };
    let step = rest.chars().count().div_ceil(6);
    let end = rest
        .char_indices()
        .nth(step)
        .map_or(rest.len(), |(place, _)| place);
    whole.get(..shown.len() + end).unwrap_or(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_moves_on_faster_the_further_it_is_behind() {
        assert_eq!(typed_further("", "Hello"), "H");
        assert_eq!(typed_further("Hell", "Hello"), "Hello");
        assert_eq!(typed_further("", &"a".repeat(600)).len(), 100);
        assert_eq!(typed_further("é", "éß👋"), "éß");
        assert_eq!(typed_further("old", "new"), "new", "another text");
    }

    #[test]
    fn even_a_long_answer_is_typed_out_within_seconds() {
        let whole = "word ".repeat(2_000);
        let mut shown = "";
        let mut frames = 0;
        while shown != whole {
            shown = typed_further(shown, &whole);
            frames += 1;
        }
        assert!(frames < 90, "{frames}");
    }
}
