//! Everything Micropop puts on screen.

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSWindow};

mod back;
mod components;
pub mod dictation_popup;
pub mod history_window;
pub mod keys;
mod language_menu;
pub mod menu_bar;
mod microphone_menu;
pub mod prompting_popup;
pub mod settings_window;
pub mod translation_popup;

/// Opens a window, or brings it to the front, and gives it the keyboard.
fn present(window: &NSWindow) {
    if !window.isVisible() {
        window.center();
    }
    NSApplication::sharedApplication(window.mtm()).activate();
    window.makeKeyAndOrderFront(None);
    // Activating takes a moment, and until then the usual ordering call does nothing.
    window.orderFrontRegardless();
}

/// Gives the keyboard to the frontmost open window. Pop-ups can't become the main window, so
/// they don't count.
pub(crate) fn focus_front_window(mtm: MainThreadMarker) {
    let windows = NSApplication::sharedApplication(mtm).orderedWindows();
    let front = windows
        .iter()
        .find(|window| window.isVisible() && window.canBecomeMainWindow());
    if let Some(window) = front {
        present(&window);
    }
}
