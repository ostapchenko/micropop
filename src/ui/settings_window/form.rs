//! What the pages of Settings are made of: cards with rows, and the words around them.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBox, NSBoxType, NSColor, NSFont, NSFontWeightSemibold, NSLayoutAttribute, NSLayoutConstraint,
    NSStackView, NSStackViewGravity, NSTextField, NSTitlePosition, NSView,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSString};

use crate::ui::notice::NoticeView;
use crate::ui::{column, line};

/// The width of everything on a page.
pub(super) const PAGE_WIDTH: f64 = 500.0;
const PADDING: f64 = 14.0;
/// The width of what is in a card.
pub(super) const CARD_WIDTH: f64 = PAGE_WIDTH - 2.0 * PADDING;
const ROW_PADDING: f64 = 10.0;
const CORNER_RADIUS: f64 = 10.0;

/// The large title of a page.
pub(super) fn title(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    bold(mtm, text, 20.0)
}

fn bold(mtm: MainThreadMarker, text: &str, size: f64) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    // SAFETY: the constant is a number that AppKit provides.
    let weight = unsafe { NSFontWeightSemibold };
    label.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    label
}

/// A page with these parts below each other.
pub(super) fn page(mtm: MainThreadMarker, parts: &[&NSView]) -> Retained<NSStackView> {
    let page = column(mtm, parts);
    page.setSpacing(20.0);
    page
}

/// A card with a heading above it and an explanation below; either may be empty.
pub(super) fn section(
    mtm: MainThreadMarker,
    heading: &str,
    card: &NSView,
    explanation: &str,
) -> Retained<NSStackView> {
    let heading_view = bold(mtm, heading, NSFont::systemFontSize());
    heading_view.setHidden(heading.is_empty());
    let explanation_view = small(mtm, explanation);
    explanation_view.setHidden(explanation.is_empty());
    set_width(&explanation_view, PAGE_WIDTH);
    let section = column(mtm, &[&heading_view, card, &explanation_view]);
    section.setSpacing(8.0);
    section
}

/// Rows on a rounded background.
pub(super) struct Card {
    view: Retained<NSView>,
    rows: Retained<NSStackView>,
}

impl Card {
    pub(super) fn new(mtm: MainThreadMarker, rows: &[&NSStackView]) -> Self {
        let background = NSBox::new(mtm);
        background.setBoxType(NSBoxType::Custom);
        background.setTitlePosition(NSTitlePosition::NoTitle);
        background.setBorderWidth(0.0);
        background.setCornerRadius(CORNER_RADIUS);
        background.setFillColor(&NSColor::quaternarySystemFillColor());
        let stack = column(mtm, &[]);
        stack.setSpacing(0.0);

        let view = NSView::new(mtm);
        set_width(&view, PAGE_WIDTH);
        for part in [&*background as &NSView, &stack] {
            part.setTranslatesAutoresizingMaskIntoConstraints(false);
            view.addSubview(part);
            NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
                part.topAnchor().constraintEqualToAnchor(&view.topAnchor()),
                part.bottomAnchor()
                    .constraintEqualToAnchor(&view.bottomAnchor()),
                part.leadingAnchor()
                    .constraintEqualToAnchor(&view.leadingAnchor()),
                part.trailingAnchor()
                    .constraintEqualToAnchor(&view.trailingAnchor()),
            ]));
        }
        let card = Self { view, rows: stack };
        for row in rows {
            card.add(row);
        }
        card
    }

    /// Adds a row made by [`row`] at the end.
    pub(super) fn add(&self, row: &NSStackView) {
        // Only between rows is there something to separate.
        if self.rows.arrangedSubviews().is_empty() {
            row.setEdgeInsets(insets(ROW_PADDING));
            if let Some(separator) = row.arrangedSubviews().firstObject() {
                separator.setHidden(true);
            }
        }
        self.rows.addArrangedSubview(row);
    }

    pub(super) fn view(&self) -> &NSView {
        &self.view
    }
}

fn insets(top: f64) -> NSEdgeInsets {
    NSEdgeInsets {
        top,
        left: PADDING,
        bottom: ROW_PADDING,
        right: PADDING,
    }
}

/// One row of a card, with these parts below each other.
pub(super) fn row(mtm: MainThreadMarker, parts: &[&NSView]) -> Retained<NSStackView> {
    let separator = NSBox::new(mtm);
    separator.setBoxType(NSBoxType::Separator);
    set_width(&separator, CARD_WIDTH);
    let row = column(mtm, &[&separator]);
    for part in parts {
        row.addArrangedSubview(part);
    }
    row.setSpacing(6.0);
    row.setCustomSpacing_afterView(ROW_PADDING, &separator);
    row.setEdgeInsets(insets(0.0));
    row
}

/// A label on the left and controls on the right.
pub(super) fn entry(
    mtm: MainThreadMarker,
    label: &NSView,
    controls: &[&NSView],
) -> Retained<NSStackView> {
    let entry = line(mtm, &[label]);
    for control in controls {
        entry.addView_inGravity(control, NSStackViewGravity::Trailing);
    }
    entry.setAlignment(NSLayoutAttribute::CenterY);
    set_width(&entry, CARD_WIDTH);
    entry
}

pub(super) fn label(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    NSTextField::labelWithString(&NSString::from_str(text), mtm)
}

/// Text that is less important than what it is next to.
pub(super) fn minor_label(mtm: MainThreadMarker) -> Retained<NSTextField> {
    let label = label(mtm, "");
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label
}

/// A small explanation that wraps.
pub(super) fn small(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    label.setFont(Some(&NSFont::systemFontOfSize(
        NSFont::smallSystemFontSize(),
    )));
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label.setSelectable(false);
    label
}

/// A small explanation in a card.
pub(super) fn hint(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let hint = small(mtm, text);
    set_width(&hint, CARD_WIDTH);
    hint.setHidden(text.is_empty());
    hint
}

/// A message in a card. What can be done about it is offered elsewhere.
pub(super) fn notice(mtm: MainThreadMarker) -> NoticeView {
    notice_of_width(mtm, CARD_WIDTH)
}

pub(super) fn notice_of_width(mtm: MainThreadMarker, width: f64) -> NoticeView {
    let notice = NoticeView::new(mtm, |_| {});
    set_width(notice.view(), width);
    notice
}

pub(super) fn set_width(view: &NSView, width: f64) {
    view.widthAnchor()
        .constraintEqualToConstant(width)
        .setActive(true);
}
