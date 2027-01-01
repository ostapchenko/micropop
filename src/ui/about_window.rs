//! The About window.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSFont, NSFontAttributeName, NSFontWeightSemibold,
    NSImageView, NSLayoutAttribute, NSLinkAttributeName, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSTextAlignment, NSTextField, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSEdgeInsets, NSMutableAttributedString, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRange, NSRect, NSSize, NSString, ns_string,
};

use super::{column, present};

const WIDTH: f64 = 340.0;
const MARGIN: f64 = 24.0;
const ICON: f64 = 80.0;

const PURPOSE: &str = "A tiny helper that pops up over any app,\nthen gets out of your way.";
const FEATURES: &str = "Speak, write and ask with AI, right where you work.";
const WEBSITE: &str = "ostapchen.com";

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

/// The window that says what Micropop is, which version this is and where it comes from.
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
    version.setFont(Some(&NSFont::systemFontOfSize(
        NSFont::smallSystemFontSize(),
    )));
    version.setTextColor(Some(&NSColor::secondaryLabelColor()));
    let purpose = text(mtm, PURPOSE);
    let features = text(mtm, FEATURES);
    let website = link(mtm, WEBSITE);

    let rows = column(
        mtm,
        &[&icon, &name, &version, &purpose, &features, &website],
    );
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

/// A website's address, which opens it.
fn link(mtm: MainThreadMarker, address: &str) -> Retained<NSTextField> {
    let label = text(mtm, "");
    let words = NSMutableAttributedString::from_nsstring(&NSString::from_str(address));
    let url = NSString::from_str(&format!("https://{address}"));
    let range = NSRange::new(0, words.length());
    let centered = NSMutableParagraphStyle::new();
    centered.setAlignment(NSTextAlignment::Center);
    let font = NSFont::systemFontOfSize(NSFont::systemFontSize());
    // SAFETY: each attribute gets the type it takes, and the range is the whole text. A click
    // would take away looks that only the label has.
    unsafe {
        words.addAttribute_value_range(NSLinkAttributeName, &url, range);
        words.addAttribute_value_range(NSFontAttributeName, &font, range);
        words.addAttribute_value_range(NSParagraphStyleAttributeName, &centered, range);
    }
    // Otherwise a click would not open it.
    label.setAllowsEditingTextAttributes(true);
    label.setAttributedStringValue(&words);
    label
}

/// Centered text that wraps and can be selected, such as to report the version.
fn text(mtm: MainThreadMarker, words: &str) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(&NSString::from_str(words), mtm);
    label.setAlignment(NSTextAlignment::Center);
    label.setPreferredMaxLayoutWidth(WIDTH - 2.0 * MARGIN);
    label
}
