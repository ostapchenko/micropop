//! Symbols of macOS, always in one color.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSColor, NSImage, NSImageSymbolConfiguration, NSImageView, NSView};
use objc2_foundation::{NSArray, NSPoint, NSString};

use super::color::Ink;
use super::layout::{rounded, set_height, set_width};

/// A symbol, described for `VoiceOver`. `None` if this macOS lacks it.
pub(super) fn symbol(name: &str, description: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&NSString::from_str(description)),
    )
}

/// How large a symbol is drawn.
pub(super) fn of_size(points: f64) -> Retained<NSImageSymbolConfiguration> {
    NSImageSymbolConfiguration::configurationWithPointSize_weight(points, 0.0)
}

/// In which color a symbol is drawn, also where it could not be tinted.
pub(super) fn of_ink(ink: Ink) -> Retained<NSImageSymbolConfiguration> {
    NSImageSymbolConfiguration::configurationWithPaletteColors(&NSArray::from_retained_slice(&[
        ink.color(),
    ]))
}

/// A symbol that is only looked at.
pub(in crate::ui) struct Icon {
    view: Retained<NSImageView>,
}

impl Icon {
    /// One that shows nothing yet.
    pub(in crate::ui) fn new(mtm: MainThreadMarker, ink: Ink) -> Self {
        let view = NSImageView::new(mtm);
        view.setContentTintColor(Some(&ink.color()));
        Self { view }
    }

    /// The same, as large as text of this size.
    pub(in crate::ui) fn sized(self, points: f64) -> Self {
        self.view.setSymbolConfiguration(Some(&of_size(points)));
        self
    }

    /// Shows this symbol with its description, which is empty if words beside it say the same.
    pub(in crate::ui) fn set(&self, image: &str, description: &str) {
        self.view.setImage(symbol(image, description).as_deref());
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}

/// A white image on a small rounded tile of this color, this far right of and below its middle.
pub(super) fn tile(
    mtm: MainThreadMarker,
    icon: &NSImageView,
    off: NSPoint,
    color: &NSColor,
    side: f64,
) -> Retained<NSView> {
    let back = rounded(mtm, side / 4.0, color);
    icon.setContentTintColor(Some(&NSColor::whiteColor()));
    let tile = NSView::new(mtm);
    for (view, off) in [(&*back as &NSView, NSPoint::ZERO), (icon, off)] {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        tile.addSubview(view);
        view.centerXAnchor()
            .constraintEqualToAnchor_constant(&tile.centerXAnchor(), off.x)
            .setActive(true);
        view.centerYAnchor()
            .constraintEqualToAnchor_constant(&tile.centerYAnchor(), off.y)
            .setActive(true);
    }
    for view in [&*back as &NSView, &tile] {
        set_width(view, side);
        set_height(view, side);
    }
    tile
}
