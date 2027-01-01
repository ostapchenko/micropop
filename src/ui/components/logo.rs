//! Micropop's logo, the "m" with a sparkle that `packaging/icon.swift` draws.

use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSColor, NSImage, NSImageScaling, NSImageView, NSView,
};
use objc2_foundation::{NSData, NSPoint, ns_string};

use super::color::by_theme;
use super::icon;
use super::layout::{set_height, set_width};

/// The logo in one color, which is that of the text around it.
pub(in crate::ui) fn image() -> Option<Retained<NSImage>> {
    let pdf = NSData::with_bytes(include_bytes!("../../../packaging/menu-bar-icon.pdf"));
    let image = NSImage::initWithData(NSImage::alloc(), &pdf)?;
    image.setTemplate(true);
    image.setAccessibilityDescription(Some(ns_string!("Micropop")));
    Some(image)
}

/// How large the tile is in the corner of a pop-up.
pub(in crate::ui) const SIDE: f64 = 18.0;
/// How large it is in a window, beside its name.
pub(in crate::ui) const LARGE_SIDE: f64 = 22.0;

/// The logo on its dark tile, as in the app's icon.
pub(in crate::ui) fn tile(mtm: MainThreadMarker, side: f64) -> Retained<NSView> {
    let image_view = NSImageView::new(mtm);
    image_view.setImage(image().as_deref());
    image_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    set_width(&image_view, side * 0.77);
    set_height(&image_view, side * 0.77);
    // The window's title says the same.
    image_view.setAccessibilityElement(false);
    // The letter is in the middle, and the sparkle reaches out of it.
    let off = NSPoint::new(side * 0.085, -side * 0.065);
    // Lighter in dark mode, where it would vanish in the window.
    let [light, dark] = [0.2, 0.36].map(|white| NSColor::colorWithWhite_alpha(white, 1.0));
    let graphite = by_theme(light, dark);
    icon::tile(mtm, &image_view, off, &graphite, side)
}

/// The icon that the app has in the Finder.
pub(in crate::ui) fn app_icon(mtm: MainThreadMarker, side: f64) -> Retained<NSView> {
    let view = NSImageView::new(mtm);
    let app = NSApplication::sharedApplication(mtm);
    view.setImage(app.applicationIconImage().as_deref());
    set_width(&view, side);
    set_height(&view, side);
    Retained::into_super(Retained::into_super(view))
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
