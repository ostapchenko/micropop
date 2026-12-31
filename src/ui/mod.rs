//! Everything Micropop puts on screen.

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSImage, NSLayoutAttribute, NSStackView, NSStackViewGravity,
    NSUserInterfaceLayoutOrientation, NSView, NSWindow,
};
use objc2_foundation::{NSArray, NSString};

pub mod about_window;
mod controls;
pub mod dictation_popup;
pub mod history_window;
pub mod keys;
pub(crate) mod menu_bar;
mod microphone_menu;
mod notice;
pub mod panel;
mod settings_controls;
pub mod settings_window;
pub mod text_box;
mod waveform;

/// A system symbol, described for `VoiceOver`. `None` if this macOS lacks it.
fn symbol(name: &str, description: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&NSString::from_str(description)),
    )
}

/// The space between views side by side.
const GAP: f64 = 8.0;

/// What `VoiceOver` calls a view.
fn name(view: &NSView, label: &str) {
    view.setAccessibilityLabel(Some(&NSString::from_str(label)));
}

/// Views side by side.
fn line(mtm: MainThreadMarker, views: &[&NSView]) -> Retained<NSStackView> {
    let line = NSStackView::new(mtm);
    line.setSpacing(GAP);
    for view in views {
        line.addView_inGravity(view, NSStackViewGravity::Leading);
    }
    line
}

/// Views below each other.
fn column(mtm: MainThreadMarker, views: &[&NSView]) -> Retained<NSStackView> {
    let column = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    column.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    column.setAlignment(NSLayoutAttribute::Leading);
    column
}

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
