//! What the pages of Settings are made of: cards with rows, and the words around them.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSColor, NSLayoutAttribute, NSStackView, NSView};
use objc2_foundation::NSEdgeInsets;

use super::label::Label;
use super::layout::{add_trailing, column, fill, line, rounded, separator, set_width};
use super::notice::NoticeView;

/// The width of everything on a page.
pub(in crate::ui) const PAGE_WIDTH: f64 = 500.0;
/// Between the edge of a card and what is in it.
pub(super) const PADDING: f64 = 14.0;
/// The width of what is in a card.
pub(in crate::ui) const CARD_WIDTH: f64 = PAGE_WIDTH - 2.0 * PADDING;
/// How much of a row a field for text takes, with its buttons. All of them start in line.
pub(in crate::ui) const FIELD_WIDTH: f64 = 330.0;
const ROW_PADDING: f64 = 10.0;
const CORNER_RADIUS: f64 = 10.0;

/// A page with these parts below each other.
pub(in crate::ui) fn page(mtm: MainThreadMarker, parts: &[&NSView]) -> Retained<NSStackView> {
    let page = column(mtm, parts);
    page.setSpacing(20.0);
    page
}

/// A card with a heading above it and an explanation below; either may be empty.
pub(in crate::ui) fn section(
    mtm: MainThreadMarker,
    heading: &str,
    card: &NSView,
    explanation: &str,
) -> Retained<NSStackView> {
    section_with(mtm, heading, &[], card, explanation)
}

/// The same with what can be done about it beside the heading.
pub(in crate::ui) fn section_with(
    mtm: MainThreadMarker,
    heading: &str,
    actions: &[&NSView],
    card: &NSView,
    explanation: &str,
) -> Retained<NSStackView> {
    let heading_view = Label::heading(mtm, heading);
    let head = spread(mtm, PAGE_WIDTH, &[heading_view.view()], actions);
    head.setHidden(heading.is_empty());
    let explanation_view = Label::note(mtm, explanation);
    explanation_view.view().setHidden(explanation.is_empty());
    set_width(explanation_view.view(), PAGE_WIDTH);
    let section = column(mtm, &[&head, card, explanation_view.view()]);
    section.setSpacing(8.0);
    section
}

/// Rows on a rounded background.
pub(in crate::ui) struct Card {
    view: Retained<NSView>,
    rows: Retained<NSStackView>,
}

impl Card {
    /// A card with these rows, each made by [`row`].
    pub(in crate::ui) fn new(mtm: MainThreadMarker, rows: &[&NSStackView]) -> Self {
        let stack = column(mtm, &[]);
        stack.setSpacing(0.0);
        let card = Self {
            view: on_card(mtm, &stack),
            rows: stack,
        };
        for row in rows {
            card.add(row);
        }
        card
    }

    fn add(&self, row: &NSStackView) {
        // Only between rows is there something to separate.
        if self.rows.arrangedSubviews().is_empty() {
            row.setEdgeInsets(insets(ROW_PADDING));
            if let Some(separator) = row.arrangedSubviews().firstObject() {
                separator.setHidden(true);
            }
        }
        self.rows.addArrangedSubview(row);
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}

/// The background of a card with something else than rows on it.
pub(in crate::ui) fn on_card(mtm: MainThreadMarker, content: &NSView) -> Retained<NSView> {
    let view = NSView::new(mtm);
    set_width(&view, PAGE_WIDTH);
    let back = rounded(mtm, CORNER_RADIUS, &NSColor::quaternarySystemFillColor());
    fill(&view, &back, 0.0, 0.0);
    fill(&view, content, 0.0, 0.0);
    view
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
pub(in crate::ui) fn row(mtm: MainThreadMarker, parts: &[&NSView]) -> Retained<NSStackView> {
    let separator = separator(mtm);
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
pub(in crate::ui) fn entry(
    mtm: MainThreadMarker,
    label: &NSView,
    controls: &[&NSView],
) -> Retained<NSStackView> {
    spread(mtm, CARD_WIDTH, &[label], controls)
}

/// The title of a page, with what can be done there on the right.
pub(in crate::ui) fn title_row(
    mtm: MainThreadMarker,
    title: &Label,
    actions: &[&NSView],
) -> Retained<NSStackView> {
    spread(mtm, PAGE_WIDTH, &[title.view()], actions)
}

/// What can be done about the row or page above, on the right as everywhere. What deletes
/// something comes last.
pub(in crate::ui) fn actions(
    mtm: MainThreadMarker,
    width: f64,
    buttons: &[&NSView],
) -> Retained<NSStackView> {
    spread(mtm, width, &[], buttons)
}

fn spread(
    mtm: MainThreadMarker,
    width: f64,
    left: &[&NSView],
    right: &[&NSView],
) -> Retained<NSStackView> {
    let spread = line(mtm, left);
    add_trailing(&spread, right);
    spread.setAlignment(NSLayoutAttribute::CenterY);
    set_width(&spread, width);
    spread
}

/// A small explanation in a card, hidden without words.
pub(in crate::ui) fn hint(mtm: MainThreadMarker, text: &str) -> Label {
    let hint = Label::note(mtm, text);
    set_width(hint.view(), CARD_WIDTH);
    hint.view().setHidden(text.is_empty());
    hint
}

/// A message in a card. What can be done about it is offered elsewhere.
pub(in crate::ui) fn notice(mtm: MainThreadMarker) -> NoticeView {
    notice_of_width(mtm, CARD_WIDTH)
}

/// The same in this width.
pub(in crate::ui) fn notice_of_width(mtm: MainThreadMarker, width: f64) -> NoticeView {
    let notice = NoticeView::new(mtm, |_| {});
    set_width(notice.view(), width);
    notice
}
