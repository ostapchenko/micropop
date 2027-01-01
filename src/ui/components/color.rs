//! The colors of Micropop. Everything is in shades of gray, and only what deletes something, or has
//! failed, stands out.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::{NSAppearance, NSColor};

/// The color of a symbol or of words, by what they mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Ink {
    /// What matters now.
    Strong,
    /// What is there if it is needed.
    Plain,
    /// What can't be used now.
    Faint,
    /// What deletes something, or words about what does not work.
    Danger,
}

impl Ink {
    pub(in crate::ui) fn color(self) -> Retained<NSColor> {
        match self {
            Self::Strong => NSColor::labelColor(),
            Self::Plain => NSColor::secondaryLabelColor(),
            Self::Faint => NSColor::tertiaryLabelColor(),
            Self::Danger => NSColor::systemRedColor(),
        }
    }
}

/// A little darker than what is behind it, or lighter in dark mode.
pub(in crate::ui) fn shade(strength: f64) -> Retained<NSColor> {
    let [light, dark] = [0.0, 1.0].map(|white| NSColor::colorWithWhite_alpha(white, strength));
    by_theme(light, dark)
}

/// The first color, or the second in dark mode.
pub(in crate::ui) fn by_theme(
    light: Retained<NSColor>,
    dark: Retained<NSColor>,
) -> Retained<NSColor> {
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
