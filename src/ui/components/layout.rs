//! How views are put together.

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBorderType, NSBox, NSBoxType, NSColor, NSLayoutAttribute, NSLayoutConstraint, NSScrollView,
    NSScrollerStyle, NSStackView, NSStackViewGravity, NSTitlePosition,
    NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::{NSArray, NSEdgeInsets};

/// The space between views side by side.
pub(super) const GAP: f64 = 8.0;

/// Views side by side.
pub(in crate::ui) fn line(mtm: MainThreadMarker, views: &[&NSView]) -> Retained<NSStackView> {
    let line = NSStackView::new(mtm);
    line.setSpacing(GAP);
    for view in views {
        line.addView_inGravity(view, NSStackViewGravity::Leading);
    }
    line
}

/// Puts views at the end of a line.
pub(in crate::ui) fn add_trailing(line: &NSStackView, views: &[&NSView]) {
    for view in views {
        line.addView_inGravity(view, NSStackViewGravity::Trailing);
    }
}

/// Views below each other.
pub(in crate::ui) fn column(mtm: MainThreadMarker, views: &[&NSView]) -> Retained<NSStackView> {
    let column = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    column.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    column.setAlignment(NSLayoutAttribute::Leading);
    column
}

/// The rows of a pop-up of this width, each as wide as the margin around them leaves.
pub(in crate::ui) fn full_rows(
    mtm: MainThreadMarker,
    rows: &[&NSView],
    width: f64,
    margin: f64,
) -> Retained<NSStackView> {
    let column = column(mtm, rows);
    column.setSpacing(10.0);
    column.setEdgeInsets(around(margin));
    for row in rows {
        set_width(row, width - 2.0 * margin);
    }
    column
}

/// The same space on every side.
pub(in crate::ui) fn around(space: f64) -> NSEdgeInsets {
    NSEdgeInsets {
        top: space,
        left: space,
        bottom: space,
        right: space,
    }
}

pub(in crate::ui) fn set_width(view: &NSView, width: f64) {
    view.widthAnchor()
        .constraintEqualToConstant(width)
        .setActive(true);
}

pub(in crate::ui) fn set_height(view: &NSView, height: f64) {
    view.heightAnchor()
        .constraintEqualToConstant(height)
        .setActive(true);
}

/// Adds a view that is smaller than what it is in by this much on every side.
pub(in crate::ui) fn fill(outer: &NSView, view: &NSView, x: f64, y: f64) {
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
    outer.addSubview(view);
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        view.topAnchor()
            .constraintEqualToAnchor_constant(&outer.topAnchor(), y),
        view.bottomAnchor()
            .constraintEqualToAnchor_constant(&outer.bottomAnchor(), -y),
        view.leadingAnchor()
            .constraintEqualToAnchor_constant(&outer.leadingAnchor(), x),
        view.trailingAnchor()
            .constraintEqualToAnchor_constant(&outer.trailingAnchor(), -x),
    ]));
}

/// A rounded background of this color.
pub(in crate::ui) fn rounded(
    mtm: MainThreadMarker,
    radius: f64,
    color: &NSColor,
) -> Retained<NSBox> {
    let back = NSBox::new(mtm);
    back.setBoxType(NSBoxType::Custom);
    back.setTitlePosition(NSTitlePosition::NoTitle);
    back.setBorderWidth(0.0);
    back.setCornerRadius(radius);
    back.setFillColor(color);
    back
}

/// A thin line between rows.
pub(in crate::ui) fn separator(mtm: MainThreadMarker) -> Retained<NSBox> {
    let separator = NSBox::new(mtm);
    separator.setBoxType(NSBoxType::Separator);
    separator
}

/// A view that scrolls what is in it, and shows nothing of itself.
pub(in crate::ui) fn scrolling(mtm: MainThreadMarker, content: &NSView) -> Retained<NSScrollView> {
    let scroll = NSScrollView::new(mtm);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    // The other style takes room from the content.
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);
    scroll.setDocumentView(Some(content));
    scroll
}

/// A view that scrolls what is in it, with a border around it.
pub(in crate::ui) fn bordered_scrolling(
    mtm: MainThreadMarker,
    content: &NSView,
) -> Retained<NSScrollView> {
    let scroll = NSScrollView::new(mtm);
    scroll.setDocumentView(Some(content));
    scroll.setHasVerticalScroller(true);
    scroll.setBorderType(NSBorderType::BezelBorder);
    scroll
}

define_class!(
    // SAFETY: NSView puts no requirements on subclasses that only change this, and TopDown does
    // not implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    /// A view that fills from the top, for what is scrolled.
    pub(in crate::ui) struct TopDown;

    impl TopDown {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl TopDown {
    /// An empty one.
    pub(in crate::ui) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSView's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }

    /// One that is as large as this view.
    pub(in crate::ui) fn around(mtm: MainThreadMarker, content: &NSView) -> Retained<Self> {
        let this = Self::new(mtm);
        this.setTranslatesAutoresizingMaskIntoConstraints(false);
        fill(&this, content, 0.0, 0.0);
        this
    }
}
