//! The About window.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSFont, NSFontWeightSemibold, NSImageView,
    NSLayoutAttribute, NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSEdgeInsets, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    ns_string,
};

use super::{column, present};

const WIDTH: f64 = 340.0;
const MARGIN: f64 = 24.0;
const ICON: f64 = 80.0;

/// Shown below the description, as it is what an owner should know first.
const PRIVACY: &str = "While the microphone is on, your speech goes to Deepgram, which turns it \
                       into text. History stays on this Mac.";

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Box<dyn Fn()>]
    struct Delegate;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signature matches that of NSWindowDelegate.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            (self.ivars())();
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, on_close: impl Fn() + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Box::new(on_close));
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// The window that says what Micropop is, which version this is and who made it.
pub struct AboutWindow {
    window: Retained<NSWindow>,
    // The window holds it weakly.
    _delegate: Retained<Delegate>,
}

impl AboutWindow {
    /// A hidden window.
    ///
    /// `on_close` runs while macOS is still closing the window, so it should pass the news on
    /// and return, and must not drop the window.
    #[must_use]
    pub fn new(mtm: MainThreadMarker, on_close: impl Fn() + 'static) -> Self {
        let content = content(mtm);
        // SAFETY: the window is kept in a `Retained`, and closing must not release it.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, WIDTH)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                true,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setTitle(ns_string!("About Micropop"));
        window.setCollectionBehavior(NSWindowCollectionBehavior::MoveToActiveSpace);
        window.setContentView(Some(&content));
        content.layoutSubtreeIfNeeded();
        window.setContentSize(content.fittingSize());
        let delegate = Delegate::new(mtm, on_close);
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Self {
            window,
            _delegate: delegate,
        }
    }

    /// Opens the window, or brings it to the front, and gives it the keyboard.
    pub fn show(&self) {
        present(&self.window);
    }
}

fn content(mtm: MainThreadMarker) -> Retained<NSView> {
    let icon = NSImageView::new(mtm);
    icon.setImage(
        NSApplication::sharedApplication(mtm)
            .applicationIconImage()
            .as_deref(),
    );
    for side in [icon.widthAnchor(), icon.heightAnchor()] {
        side.constraintEqualToConstant(ICON).setActive(true);
    }

    let name = text(mtm, "Micropop");
    // SAFETY: the constant is a number that AppKit provides.
    let weight = unsafe { NSFontWeightSemibold };
    name.setFont(Some(&NSFont::systemFontOfSize_weight(20.0, weight)));
    let version = text(mtm, concat!("Version ", env!("CARGO_PKG_VERSION")));
    let purpose = text(mtm, env!("CARGO_PKG_DESCRIPTION"));
    let privacy = text(mtm, PRIVACY);
    let author = text(mtm, concat!("Made by ", env!("CARGO_PKG_AUTHORS")));
    for minor in [&version, &privacy, &author] {
        minor.setFont(Some(&NSFont::systemFontOfSize(
            NSFont::smallSystemFontSize(),
        )));
        minor.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }

    let rows = column(mtm, &[&icon, &name, &version, &purpose, &privacy, &author]);
    rows.setAlignment(NSLayoutAttribute::CenterX);
    rows.setSpacing(12.0);
    // The name and its version belong together.
    rows.setCustomSpacing_afterView(2.0, &name);
    rows.setEdgeInsets(NSEdgeInsets {
        top: MARGIN,
        left: MARGIN,
        bottom: MARGIN,
        right: MARGIN,
    });
    rows.widthAnchor()
        .constraintEqualToConstant(WIDTH)
        .setActive(true);
    Retained::into_super(rows)
}

/// Centered text that wraps and can be selected, such as to report the version.
fn text(mtm: MainThreadMarker, words: &str) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(&NSString::from_str(words), mtm);
    label.setAlignment(NSTextAlignment::Center);
    label.setPreferredMaxLayoutWidth(WIDTH - 2.0 * MARGIN);
    label
}
