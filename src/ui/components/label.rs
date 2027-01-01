//! Words that are only read.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSFont, NSFontAttributeName, NSFontWeight, NSFontWeightMedium, NSFontWeightSemibold,
    NSLayoutConstraintOrientation, NSLineBreakMode, NSLinkAttributeName, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSTextAlignment, NSTextField,
};
use objc2_foundation::{NSMutableAttributedString, NSRange, NSString};

use super::color::Ink;

/// Words in one of the styles that Micropop has.
pub(in crate::ui) struct Label {
    view: Retained<NSTextField>,
}

impl Label {
    /// Ordinary words in one line.
    pub(in crate::ui) fn new(mtm: MainThreadMarker, text: &str) -> Self {
        Self {
            view: NSTextField::labelWithString(&NSString::from_str(text), mtm),
        }
    }

    /// The large title of a page.
    pub(in crate::ui) fn title(mtm: MainThreadMarker, text: &str) -> Self {
        Self::new(mtm, text).font(20.0, semibold())
    }

    /// What a window is called, beside the logo.
    pub(in crate::ui) fn caption(mtm: MainThreadMarker, text: &str) -> Self {
        Self::new(mtm, text).font(15.0, semibold())
    }

    /// The heading of a part of a page.
    pub(in crate::ui) fn heading(mtm: MainThreadMarker, text: &str) -> Self {
        Self::new(mtm, text).font(NSFont::systemFontSize(), semibold())
    }

    /// What a pop-up is doing.
    pub(in crate::ui) fn status(mtm: MainThreadMarker) -> Self {
        Self::new(mtm, "").font(NSFont::systemFontSize(), medium())
    }

    /// What a pop-up is called.
    pub(in crate::ui) fn small_title(mtm: MainThreadMarker) -> Self {
        Self::new(mtm, "")
            .font(NSFont::smallSystemFontSize(), medium())
            .ink(Ink::Plain)
    }

    /// Words that are less important than what they are next to.
    pub(in crate::ui) fn minor(mtm: MainThreadMarker) -> Self {
        Self::new(mtm, "").ink(Ink::Plain)
    }

    /// The same, but small.
    pub(in crate::ui) fn small(mtm: MainThreadMarker) -> Self {
        let label = Self::minor(mtm);
        label.view.setFont(Some(&small_font()));
        label
    }

    /// Words that wrap.
    pub(in crate::ui) fn wrapping(mtm: MainThreadMarker, text: &str) -> Self {
        Self {
            view: NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm),
        }
    }

    /// A small explanation that wraps.
    pub(in crate::ui) fn note(mtm: MainThreadMarker, text: &str) -> Self {
        let label = Self::wrapping(mtm, text).ink(Ink::Plain);
        label.view.setFont(Some(&small_font()));
        label.view.setSelectable(false);
        label
    }

    /// A website's address, which opens it.
    pub(in crate::ui) fn link(mtm: MainThreadMarker, address: &str) -> Self {
        let label = Self::wrapping(mtm, "");
        let words = NSMutableAttributedString::from_nsstring(&NSString::from_str(address));
        let url = NSString::from_str(&format!("https://{address}"));
        let range = NSRange::new(0, words.length());
        let centered = NSMutableParagraphStyle::new();
        centered.setAlignment(NSTextAlignment::Center);
        let font = NSFont::systemFontOfSize(NSFont::systemFontSize());
        // A click would take away looks that only the label has.
        // SAFETY: a link takes a URL, and the range is the whole text.
        unsafe { words.addAttribute_value_range(NSLinkAttributeName, &url, range) };
        // SAFETY: as above, with a font.
        unsafe { words.addAttribute_value_range(NSFontAttributeName, &font, range) };
        // SAFETY: as above, with a paragraph style.
        unsafe { words.addAttribute_value_range(NSParagraphStyleAttributeName, &centered, range) };
        // Otherwise a click would not open it.
        label.view.setAllowsEditingTextAttributes(true);
        label.view.setAttributedStringValue(&words);
        label
    }

    fn font(self, size: f64, weight: NSFontWeight) -> Self {
        self.view
            .setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
        self
    }

    fn ink(self, ink: Ink) -> Self {
        self.set_ink(ink);
        self
    }

    /// The same, in the middle of its width.
    pub(in crate::ui) fn centered(self) -> Self {
        self.view.setAlignment(NSTextAlignment::Center);
        self
    }

    /// The same, cut at its end if there is no room, or if it is wider than this.
    pub(in crate::ui) fn at_most(self, width: f64) -> Self {
        self.view
            .setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        self.view
            .widthAnchor()
            .constraintLessThanOrEqualToConstant(width)
            .setActive(true);
        self.gives_way()
    }

    /// The same, which wraps or is cut before anything beside it gets smaller.
    pub(in crate::ui) fn gives_way(self) -> Self {
        self.view
            .setContentCompressionResistancePriority_forOrientation(
                250.0,
                NSLayoutConstraintOrientation::Horizontal,
            );
        self
    }

    /// Changes the words.
    pub(in crate::ui) fn set(&self, text: &str) {
        self.view.setStringValue(&NSString::from_str(text));
    }

    /// Changes the words, and hides the label without any.
    pub(in crate::ui) fn set_or_hide(&self, text: &str) {
        self.set(text);
        self.view.setHidden(text.is_empty());
    }

    /// Changes the color.
    pub(in crate::ui) fn set_ink(&self, ink: Ink) {
        self.view.setTextColor(Some(&ink.color()));
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSTextField {
        &self.view
    }
}

fn semibold() -> NSFontWeight {
    // SAFETY: the constant is a number that AppKit provides.
    unsafe { NSFontWeightSemibold }
}

fn medium() -> NSFontWeight {
    // SAFETY: as above.
    unsafe { NSFontWeightMedium }
}

fn small_font() -> Retained<NSFont> {
    NSFont::systemFontOfSize(NSFont::smallSystemFontSize())
}
