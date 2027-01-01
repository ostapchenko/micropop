//! What moves on screen, and when.

use std::cell::RefCell;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAnimatablePropertyContainer, NSColor, NSView, NSWorkspace};
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};

/// Seconds between two pictures. Smooth enough for soft movement, at half the display's work.
pub(super) const FRAME: f64 = 1.0 / 30.0;

/// From the violet of the app icon to pink, as red, green and blue.
const FIRST_COLOR: [f64; 3] = [0.46, 0.40, 1.0];
const LAST_COLOR: [f64; 3] = [0.93, 0.38, 0.80];

/// The color at `place`, from 0 at the left to 1 at the right.
pub(super) fn gradient(place: f64, opacity: f64) -> Retained<NSColor> {
    let mix = |part: usize| FIRST_COLOR[part] + (LAST_COLOR[part] - FIRST_COLOR[part]) * place;
    NSColor::colorWithSRGBRed_green_blue_alpha(mix(0), mix(1), mix(2), opacity)
}

/// Whether the owner has asked macOS for less motion.
pub(super) fn is_reduced() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Lets a view that was just added appear softly.
pub(super) fn fade_in(view: &NSView) {
    if !is_reduced() {
        view.setAlphaValue(0.0);
        view.animator().setAlphaValue(1.0);
    }
}

/// Asks for a new picture again and again while it runs, and costs nothing otherwise.
#[derive(Default)]
pub(super) struct Ticker {
    timer: RefCell<Option<Retained<NSTimer>>>,
}

impl Ticker {
    pub(super) fn is_running(&self) -> bool {
        self.timer.borrow().is_some()
    }

    pub(super) fn start(&self, mtm: MainThreadMarker, next: impl Fn() + 'static) {
        self.stop();
        self.timer.replace(Some(timer(mtm, FRAME, true, next)));
    }

    pub(super) fn stop(&self) {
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
pub(super) fn after(mtm: MainThreadMarker, seconds: f64, then: impl Fn() + 'static) {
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
