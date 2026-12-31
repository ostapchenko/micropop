//! Puts a window on the screen unseen, to find out whether macOS accepts it.

use objc2::MainThreadOnly;
use objc2_app_kit::{NSApplication, NSWindow, NSWindowAnimationBehavior};

/// Orders a window onto the screen, draws it, does `meanwhile`, draws it again and takes it away.
///
/// macOS checks some of a window, such as its corners, only then, and ends the process if it
/// finds a fault. The window is transparent, lets clicks through and goes behind all others. It
/// can't be hidden by moving it off the screen, as macOS moves windows with a title bar back.
pub(crate) fn show_unseen(window: &NSWindow, meanwhile: impl FnOnce()) {
    window.setAlphaValue(0.0);
    window.setIgnoresMouseEvents(true);
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    window.orderBack(None);
    window.displayIfNeeded();
    meanwhile();
    window.displayIfNeeded();
    let shown = window.isVisible() && window.screen().is_some();
    let disturbs =
        window.isKeyWindow() || NSApplication::sharedApplication(window.mtm()).isActive();
    window.orderOut(None);
    assert!(shown, "the window was not on a screen");
    assert!(!disturbs, "the window took the keyboard");
}
