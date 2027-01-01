//! Everything Micropop puts on screen.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSAppearance, NSApplication, NSColor, NSImage, NSLayoutAttribute,
    NSLayoutConstraint, NSStackView, NSStackViewGravity, NSUserInterfaceLayoutOrientation, NSView,
    NSWindow,
};
use objc2_foundation::{NSArray, NSString};

pub mod about_window;
mod controls;
pub mod conversation_popup;
pub mod dictation_popup;
pub mod history_window;
pub mod keys;
mod language_menu;
mod listening;
pub(crate) mod menu_bar;
mod microphone_menu;
mod motion;
mod notice;
pub mod panel;
mod picker;
mod rich_text;
mod settings_controls;
pub mod settings_window;
pub mod text_box;
mod tip;
pub mod translation_popup;
mod waiting;
mod waveform;

/// A system symbol, described for `VoiceOver`. `None` if this macOS lacks it.
fn symbol(name: &str, description: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&NSString::from_str(description)),
    )
}

/// A little darker than what is behind it, or lighter in dark mode.
fn shade(strength: f64) -> Retained<NSColor> {
    let [light, dark] = [0.0, 1.0].map(|white| NSColor::colorWithWhite_alpha(white, strength));
    let provider = RcBlock::new(move |appearance: NonNull<NSAppearance>| {
        // SAFETY: AppKit passes the appearance to draw for, which lives during the call.
        let name = unsafe { appearance.as_ref() }.name();
        // So are all of macOS's dark ones called.
        let is_dark = name.to_string().contains("Dark");
        NonNull::from(if is_dark { &*dark } else { &*light })
    });
    // SAFETY: the block returns a color that it keeps alive itself.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &provider) }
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

define_class!(
    // SAFETY: NSView puts no requirements on subclasses that only change this, and TopDown does
    // not implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    /// A view that fills from the top, for what is scrolled.
    struct TopDown;

    impl TopDown {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl TopDown {
    /// One that is as large as this view.
    fn around(mtm: MainThreadMarker, content: &NSView) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSView's `init` takes no arguments and returns the initialised object.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        for view in [&*this as &NSView, content] {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
        }
        this.addSubview(content);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            content
                .topAnchor()
                .constraintEqualToAnchor(&this.topAnchor()),
            content
                .bottomAnchor()
                .constraintEqualToAnchor(&this.bottomAnchor()),
            content
                .leadingAnchor()
                .constraintEqualToAnchor(&this.leadingAnchor()),
            content
                .trailingAnchor()
                .constraintEqualToAnchor(&this.trailingAnchor()),
        ]));
        this
    }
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
