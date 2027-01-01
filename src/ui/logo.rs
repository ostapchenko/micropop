//! Micropop's logo, the "m" with a sparkle that `packaging/icon.swift` draws.

use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAccessibility, NSColor, NSFont, NSFontWeightSemibold, NSImage, NSImageScaling, NSImageView,
    NSTextField, NSView,
};
use objc2_foundation::{NSData, NSPoint, NSString, ns_string};

use super::controls;

/// The logo in one color, which is that of the text around it.
pub(super) fn image() -> Option<Retained<NSImage>> {
    let pdf = NSData::with_bytes(include_bytes!("../../packaging/menu-bar-icon.pdf"));
    let image = NSImage::initWithData(NSImage::alloc(), &pdf)?;
    image.setTemplate(true);
    image.setAccessibilityDescription(Some(ns_string!("Micropop")));
    Some(image)
}

/// How large the tile is in the corner of a pop-up.
pub(super) const SIDE: f64 = 18.0;
/// How large it is in a window, beside a [`caption`].
pub(super) const LARGE_SIDE: f64 = 28.0;

/// The logo on its dark tile, as in the app's icon.
pub(super) fn tile(mtm: MainThreadMarker, side: f64) -> Retained<NSView> {
    let icon = NSImageView::new(mtm);
    icon.setImage(image().as_deref());
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    for length in [icon.widthAnchor(), icon.heightAnchor()] {
        length
            .constraintEqualToConstant(side * 0.77)
            .setActive(true);
    }
    // The window's title says the same.
    icon.setAccessibilityElement(false);
    // The letter is in the middle, and the sparkle reaches out of it.
    let off = NSPoint::new(side * 0.085, -side * 0.065);
    let graphite = NSColor::colorWithWhite_alpha(0.22, 1.0);
    controls::tile(mtm, &icon, off, &graphite, side)
}

/// A heading beside the large tile.
pub(super) fn caption(mtm: MainThreadMarker, words: &str) -> Retained<NSTextField> {
    let caption = NSTextField::labelWithString(&NSString::from_str(words), mtm);
    // SAFETY: the constant is a number that AppKit provides.
    let weight = unsafe { NSFontWeightSemibold };
    caption.setFont(Some(&NSFont::systemFontOfSize_weight(15.0, weight)));
    caption
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_18_points_wide_takes_the_color_of_the_text_and_has_a_name() {
        let image = image().expect("the embedded image loads");
        let size = image.size();
        assert_eq!((size.width, size.height), (18.0, 18.0));
        assert!(image.isTemplate());
        let name = image
            .accessibilityDescription()
            .map(|name| name.to_string());
        assert_eq!(name.as_deref(), Some("Micropop"));
    }
}
