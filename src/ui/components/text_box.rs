//! A plain-text box that grows with its text.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSAttributedStringNSStringDrawing, NSAutoresizingMaskOptions, NSColor, NSFont,
    NSFontAttributeName, NSForegroundColorAttributeName, NSLayoutConstraint, NSParagraphStyle,
    NSParagraphStyleAttributeName, NSScrollView, NSStringDrawing, NSTextInputClient,
    NSTextInputTraitType, NSTextView, NSView,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRange, NSRect, NSSize, NSString};

use super::color::shade;
use super::rich_text::rich;
use crate::draft::Cursor;
use crate::ui::keys::EditCommand;

const FONT_SIZE: f64 = 15.0;
const PLACEHOLDER_SHADE: f64 = 0.5;

struct ViewIvars {
    on_edit: Box<dyn Fn()>,
    /// Whether the text is being changed from code.
    quiet: Cell<bool>,
    /// Shown while there is no text.
    placeholder: RefCell<Retained<NSString>>,
}

define_class!(
    // SAFETY: NSTextView's subclassing rules are kept (`didChangeText` calls super), and
    // PlainTextView does not implement Drop.
    #[unsafe(super(NSTextView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ViewIvars]
    struct PlainTextView;

    impl PlainTextView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            // SAFETY: the superclass implements this method with this signature.
            let () = unsafe { msg_send![super(self), drawRect: dirty] };
            self.draw_placeholder();
        }

        // Sent for the owner's changes, but also when code makes AppKit accept a half-typed word.
        #[unsafe(method(didChangeText))]
        fn did_change_text(&self) {
            // SAFETY: the superclass implements this method with this signature.
            let () = unsafe { msg_send![super(self), didChangeText] };
            if !self.ivars().quiet.get() {
                (self.ivars().on_edit)();
            }
        }

        // The pop-up takes Enter and Escape before they get here. Only an input method that has
        // just used one to accept or drop a word hands it on, and then its work is done.
        #[unsafe(method(insertNewline:))]
        fn insert_newline(&self, _sender: Option<&AnyObject>) {}

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {}
    }
);

impl PlainTextView {
    fn new(mtm: MainThreadMarker, on_edit: Box<dyn Fn()>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ViewIvars {
            on_edit,
            quiet: Cell::new(false),
            placeholder: RefCell::new(NSString::new()),
        });
        // SAFETY: NSTextView inherits this initialiser, which takes the frame.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    fn draw_placeholder(&self) {
        let (Some(font), 0) = (self.font(), self.string().length()) else {
            return;
        };
        // The system's own color for this disappears on the pop-up's material in dark mode.
        let color = shade(PLACEHOLDER_SHADE);
        // SAFETY: the constants are immutable strings that AppKit provides.
        let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
        let values: [&AnyObject; 2] = [&font, &color];
        let attributes = NSDictionary::from_slices(&keys, &values);
        // SAFETY: the attributes have the types their names ask for.
        unsafe {
            self.ivars()
                .placeholder
                .borrow()
                .drawAtPoint_withAttributes(NSPoint::ZERO, Some(&attributes));
        }
    }

    /// Makes a change that is not the owner's, so it is not reported as an edit.
    fn quietly(&self, change: impl FnOnce()) {
        self.ivars().quiet.set(true);
        change();
        self.ivars().quiet.set(false);
    }

    fn add_line(&self) {
        // SAFETY: the superclass implements this method, which allows a missing sender.
        unsafe { msg_send![super(self), insertNewline: None::<&AnyObject>] }
    }
}

/// A box for plain text that grows line by line up to a limit, then scrolls.
pub(in crate::ui) struct TextBox {
    /// `None` for a box that is always as high as its text.
    scroll: Option<Retained<NSScrollView>>,
    view: Retained<PlainTextView>,
    height: Retained<NSLayoutConstraint>,
    line_height: f64,
    max_lines: usize,
}

impl TextBox {
    /// An empty, editable box that `VoiceOver` calls `label`.
    ///
    /// `on_edit` is called after each change the owner makes, and never for changes from code.
    #[must_use]
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        max_lines: usize,
        label: &str,
        on_edit: impl Fn() + 'static,
    ) -> Self {
        let (view, line_height) = text_view(mtm, label, Box::new(on_edit));
        view.setVerticallyResizable(true);
        view.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);

        let scroll = NSScrollView::new(mtm);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&view));
        let height = fixed_height(&scroll, line_height);
        Self {
            scroll: Some(scroll),
            view,
            height,
            line_height,
            max_lines,
        }
    }

    /// As [`new`](Self::new), but always as high as its text, for a place that scrolls itself.
    #[must_use]
    pub(in crate::ui) fn unlimited(
        mtm: MainThreadMarker,
        label: &str,
        on_edit: impl Fn() + 'static,
    ) -> Self {
        let (view, line_height) = text_view(mtm, label, Box::new(on_edit));
        view.setVerticallyResizable(false);
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        let height = fixed_height(&view, line_height);
        Self {
            scroll: None,
            view,
            height,
            line_height,
            max_lines: usize::MAX,
        }
    }

    /// The text as it is now.
    #[must_use]
    pub(in crate::ui) fn text(&self) -> String {
        self.view.string().to_string()
    }

    /// Replaces the text. The same text again changes nothing, not even the selection.
    pub(in crate::ui) fn set_text(&self, text: &str) {
        let text = NSString::from_str(text);
        if self.view.string().isEqualToString(&text) {
            return;
        }
        self.view.quietly(|| self.view.setString(&text));
        // Older edits no longer fit this text.
        self.forget_edits();
        self.fit();
    }

    /// Shows this in the box while there is no text.
    pub(in crate::ui) fn set_placeholder(&self, words: &str) {
        let words = NSString::from_str(words);
        self.view.setAccessibilityPlaceholderValue(Some(&words));
        self.view.ivars().placeholder.replace(words);
        self.view.setNeedsDisplay(true);
    }

    /// The width the text needs to have no line broken.
    pub(in crate::ui) fn natural_width(&self) -> f64 {
        // SAFETY: the view keeps its text storage for as long as it lives.
        let storage = unsafe { self.view.textStorage() };
        // Layout rounds differently than measuring.
        storage.map_or(0.0, |storage| storage.size().width.ceil() + 1.0)
    }

    /// Shows a text that mostly grows at its end, and keeps what is selected in it.
    pub(in crate::ui) fn follow(&self, text: &str) {
        let before = self.text();
        let Some(more) = text.strip_prefix(before.as_str()) else {
            return self.set_text(text);
        };
        // SAFETY: the view keeps its text storage for as long as it lives.
        if let Some(storage) = unsafe { self.view.textStorage() }
            && !before.is_empty()
            && !more.is_empty()
        {
            let end = NSRange::new(storage.length(), 0);
            storage.replaceCharactersInRange_withString(end, &NSString::from_str(more));
        } else {
            self.set_text(text);
        }
    }

    /// Shows Markdown as it is meant to look. What is selected stays, as far as it is there.
    pub(in crate::ui) fn show_markdown(&self, text: &str) {
        let selected = self.view.selectedRange();
        let text = rich(text, FONT_SIZE);
        // SAFETY: the view keeps its text storage for as long as it lives.
        if let Some(storage) = unsafe { self.view.textStorage() } {
            self.view.quietly(|| storage.setAttributedString(&text));
        }
        let end = text.length();
        let start = selected.location.min(end);
        let length = selected.length.min(end - start);
        self.view.setSelectedRange(NSRange::new(start, length));
    }

    /// Shows a text in the one style there is, after [`show_markdown`](Self::show_markdown).
    pub(in crate::ui) fn show_source(&self, text: &str) {
        // An empty text in between takes the styles with it.
        self.set_text("");
        // SAFETY: the attributes have the types their names ask for.
        unsafe { self.view.setTypingAttributes(&plain_style()) };
        self.set_text(text);
        self.view
            .setFont(Some(&NSFont::systemFontOfSize(FONT_SIZE)));
        self.view.setTextColor(Some(&NSColor::labelColor()));
        self.forget_edits();
    }

    /// The text before, in and after the selection.
    #[must_use]
    pub(in crate::ui) fn cursor(&self) -> Cursor {
        let text = self.view.string();
        let selected = self.view.selectedRange();
        Cursor {
            before: text.substringToIndex(selected.location).to_string(),
            selected: text.substringWithRange(selected).to_string(),
            after: text.substringFromIndex(selected.end()).to_string(),
        }
    }

    /// Puts the cursor at the end of the text, and brings it into view.
    pub(in crate::ui) fn place_cursor_at_end(&self) {
        self.place_cursor(self.view.string().length());
        self.scroll_to_cursor();
    }

    /// Whether the owner can change the text.
    #[must_use]
    pub(in crate::ui) fn is_editable(&self) -> bool {
        self.view.isEditable()
    }

    /// Puts the cursor after this many UTF-16 units.
    pub(in crate::ui) fn place_cursor(&self, place: usize) {
        let end = self.view.string().length();
        self.view.setSelectedRange(NSRange::new(place.min(end), 0));
    }

    /// Makes the edits so far impossible to undo.
    pub(in crate::ui) fn forget_edits(&self) {
        self.view.breakUndoCoalescing();
        if let Some(undo) = self.view.undoManager() {
            undo.removeAllActions();
        }
    }

    /// Whether there is no text.
    #[must_use]
    pub(in crate::ui) fn is_empty(&self) -> bool {
        self.view.string().length() == 0
    }

    /// The selected text, or `None` when nothing is selected.
    #[must_use]
    pub(in crate::ui) fn selection(&self) -> Option<String> {
        selected_text(&self.view)
    }

    /// Selects all the text.
    pub(in crate::ui) fn select_all(&self) {
        // SAFETY: a missing sender is allowed.
        unsafe { self.view.selectAll(None) };
    }

    /// Sets whether the owner can change the text. It can be selected either way.
    pub(in crate::ui) fn set_editable(&self, on: bool) {
        self.view.quietly(|| self.view.setEditable(on));
    }

    /// Adds a line at the cursor, if the text is editable.
    pub(in crate::ui) fn add_line(&self) {
        if self.view.isEditable() {
            self.view.add_line();
        }
    }

    /// Carries out an editing shortcut. Read-only text can only be selected.
    pub(in crate::ui) fn edit(&self, command: EditCommand) {
        let editable = self.view.isEditable();
        match command {
            EditCommand::SelectAll => self.select_all(),
            // SAFETY: a missing sender is allowed.
            EditCommand::Cut if editable => unsafe { self.view.cut(None) },
            // SAFETY: a missing sender is allowed.
            EditCommand::Paste if editable => unsafe { self.view.pasteAsPlainText(None) },
            EditCommand::Undo if editable => {
                if let Some(undo) = self.view.undoManager() {
                    undo.undo();
                }
            }
            EditCommand::Redo if editable => {
                if let Some(undo) = self.view.undoManager() {
                    undo.redo();
                }
            }
            EditCommand::Cut | EditCommand::Paste | EditCommand::Undo | EditCommand::Redo => {}
        }
    }

    /// Whether an input method is in the middle of a word.
    #[must_use]
    pub(in crate::ui) fn is_composing(&self) -> bool {
        self.view.hasMarkedText()
    }

    /// Ends a word an input method is in the middle of, leaving what is there of it.
    pub(in crate::ui) fn end_composing(&self) {
        if self.is_composing() {
            self.view.quietly(|| self.view.unmarkText());
            // The input method keeps the word too, and would go on with it.
            if let Some(input) = self.view.inputContext() {
                input.discardMarkedText();
            }
        }
    }

    /// Gives the box the height its text needs. The width must have been laid out.
    pub(in crate::ui) fn fit(&self) {
        if self.scroll.is_none() {
            if let Some(height) = self.exact_height() {
                self.height.setConstant(height.max(self.line_height));
            }
        } else if let Some(lines) = self.lines() {
            self.set_lines(lines);
        }
    }

    /// How many lines the text takes, up to the limit.
    pub(in crate::ui) fn lines(&self) -> Option<usize> {
        // SAFETY: the view keeps both for as long as it lives.
        let (layout, container) = unsafe { (self.view.layoutManager(), self.view.textContainer()) };
        let (layout, container) = (layout?, container?);
        layout.ensureLayoutForTextContainer(&container);
        let used = layout.usedRectForTextContainer(&container).size.height;
        Some(line_count(used, self.line_height, self.max_lines))
    }

    /// The height of what is in the box, whose parts can have different ones.
    fn exact_height(&self) -> Option<f64> {
        // SAFETY: the view keeps both for as long as it lives.
        let (layout, container) = unsafe { (self.view.layoutManager(), self.view.textContainer()) };
        let (layout, container) = (layout?, container?);
        layout.ensureLayoutForTextContainer(&container);
        Some(
            layout
                .usedRectForTextContainer(&container)
                .size
                .height
                .ceil(),
        )
    }

    /// Makes the box this many lines high, all of which can be clicked.
    pub(in crate::ui) fn set_lines(&self, lines: usize) {
        let height = box_height(lines, self.line_height, self.max_lines);
        self.height.setConstant(height);
        if self.scroll.is_some() {
            self.view.setMinSize(NSSize::new(0.0, height));
        }
    }

    /// Brings the end of the text into view.
    pub(in crate::ui) fn scroll_to_end(&self) {
        self.view
            .scrollRangeToVisible(NSRange::new(self.view.string().length(), 0));
    }

    /// Brings the cursor into view.
    pub(in crate::ui) fn scroll_to_cursor(&self) {
        self.view.scrollRangeToVisible(self.view.selectedRange());
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        match &self.scroll {
            Some(scroll) => scroll,
            None => &self.view,
        }
    }

    /// The view that takes the keyboard.
    pub(in crate::ui) fn input(&self) -> &NSView {
        &self.view
    }
}

/// An empty view for plain text, and the height of its lines.
fn text_view(
    mtm: MainThreadMarker,
    label: &str,
    on_edit: Box<dyn Fn()>,
) -> (Retained<PlainTextView>, f64) {
    let font = NSFont::systemFontOfSize(FONT_SIZE);
    let view = PlainTextView::new(mtm, on_edit);
    // Asking for the layout manager first settles which of its two text engines AppKit
    // uses; this one can measure the text.
    // SAFETY: the view keeps its layout manager for as long as it lives.
    let line_height = unsafe { view.layoutManager() }
        .map_or(FONT_SIZE, |layout| layout.defaultLineHeightForFont(&font));
    make_plain(&view);
    view.setFont(Some(&font));
    view.setTextColor(Some(&NSColor::labelColor()));
    view.setDrawsBackground(false);
    view.setAccessibilityLabel(Some(&NSString::from_str(label)));

    // SAFETY: the view keeps its text container for as long as it lives.
    if let Some(container) = unsafe { view.textContainer() } {
        // Lines the text up with what is above and below the box.
        container.setLineFragmentPadding(0.0);
    }
    (view, line_height)
}

fn fixed_height(view: &NSView, line_height: f64) -> Retained<NSLayoutConstraint> {
    let height = view.heightAnchor().constraintEqualToConstant(line_height);
    height.setActive(true);
    height
}

/// How plain text looks, for what is typed next.
fn plain_style() -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: the constants are immutable strings that AppKit provides.
    let keys = unsafe {
        [
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSParagraphStyleAttributeName,
        ]
    };
    let (font, color) = (NSFont::systemFontOfSize(FONT_SIZE), NSColor::labelColor());
    let paragraph = NSParagraphStyle::defaultParagraphStyle();
    let values: [&AnyObject; 3] = [&font, &color, &paragraph];
    NSDictionary::from_slices(&keys, &values)
}

/// The text selected in this view, or `None` when nothing is selected.
pub(in crate::ui) fn selected_text(view: &NSTextView) -> Option<String> {
    let text = view.string();
    // Holding Option selects a block, which is one range per line.
    let parts: Vec<String> = view
        .selectedRanges()
        .iter()
        // SAFETY: the values in `selectedRanges` are ranges.
        .map(|range| unsafe { range.rangeValue() })
        .filter(|range| range.length > 0)
        .map(|range| text.substringWithRange(range).to_string())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Leaves only what the owner types: no styles, and nothing that rewrites or marks the text.
fn make_plain(view: &NSTextView) {
    view.setRichText(false);
    view.setImportsGraphics(false);
    view.setUsesFontPanel(false);
    view.setAllowsUndo(true);
    view.setSmartInsertDeleteEnabled(false);
    view.setContinuousSpellCheckingEnabled(false);
    view.setGrammarCheckingEnabled(false);
    view.setAutomaticSpellingCorrectionEnabled(false);
    view.setAutomaticQuoteSubstitutionEnabled(false);
    view.setAutomaticDashSubstitutionEnabled(false);
    view.setAutomaticTextReplacementEnabled(false);
    view.setAutomaticTextCompletionEnabled(false);
    view.setAutomaticLinkDetectionEnabled(false);
    view.setAutomaticDataDetectionEnabled(false);
    view.setInlinePredictionType(NSTextInputTraitType::No);
}

/// How many lines text of this height takes, counting no further than `max_lines`.
fn line_count(text_height: f64, line_height: f64, max_lines: usize) -> usize {
    // Layout adds up fractions of a point.
    const ROUNDING: f64 = 0.5;
    (1..max_lines)
        .find(|&lines| box_height(lines, line_height, max_lines) + ROUNDING >= text_height)
        .unwrap_or(max_lines)
}

/// The height of a text box that grows by line up to a limit.
#[expect(
    clippy::cast_precision_loss,
    reason = "the limit is a handful of lines"
)]
fn box_height(lines: usize, line_height: f64, max_lines: usize) -> f64 {
    lines.clamp(1, max_lines.max(1)) as f64 * line_height
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(left: f64, right: f64) -> bool {
        (left - right).abs() < 1e-9
    }

    #[test]
    fn the_box_grows_by_line() {
        for (lines, height) in [(1, 18.0), (2, 36.0), (9, 162.0), (10, 180.0)] {
            assert!(same(box_height(lines, 18.0, 10), height), "{lines}");
        }
    }

    #[test]
    fn the_box_stops_at_the_limit() {
        for lines in [11, 1000] {
            assert!(same(box_height(lines, 18.0, 10), 180.0), "{lines}");
        }
    }

    #[test]
    fn an_empty_box_is_one_line_high() {
        assert!(same(box_height(0, 18.0, 10), 18.0));
    }

    #[test]
    fn lines_are_counted_from_the_height_of_the_text() {
        for (height, lines) in [(0.0, 1), (18.0, 1), (18.001, 1), (36.0, 2), (5000.0, 10)] {
            assert_eq!(line_count(height, 18.0, 10), lines, "{height}");
        }
    }

    #[test]
    fn taller_scripts_get_the_room_they_need() {
        // Three lines of Chinese in a font whose own lines are lower.
        assert_eq!(line_count(63.0, 18.0, 10), 4);
    }
}
