//! A plain-text box that grows with its text.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSAutoresizingMaskOptions, NSColor, NSFont, NSLayoutConstraint, NSScrollView,
    NSTextInputClient, NSTextInputTraitType, NSTextView, NSView,
};
use objc2_foundation::{NSRange, NSRect, NSSize, NSString};

use super::keys::EditCommand;

const FONT_SIZE: f64 = 15.0;

struct ViewIvars {
    on_edit: Box<dyn Fn()>,
    /// Whether the text is being changed from code.
    quiet: Cell<bool>,
}

define_class!(
    // SAFETY: NSTextView's subclassing rules are kept (`didChangeText` calls super), and
    // PlainTextView does not implement Drop.
    #[unsafe(super(NSTextView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ViewIvars]
    struct PlainTextView;

    impl PlainTextView {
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
        });
        // SAFETY: NSTextView inherits this initialiser, which takes the frame.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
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
pub struct TextBox {
    scroll: Retained<NSScrollView>,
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
    pub fn new(
        mtm: MainThreadMarker,
        max_lines: usize,
        label: &str,
        on_edit: impl Fn() + 'static,
    ) -> Self {
        let font = NSFont::systemFontOfSize(FONT_SIZE);
        let view = PlainTextView::new(mtm, Box::new(on_edit));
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

        view.setVerticallyResizable(true);
        view.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        // SAFETY: the view keeps its text container for as long as it lives.
        if let Some(container) = unsafe { view.textContainer() } {
            // Lines the text up with what is above and below the box.
            container.setLineFragmentPadding(0.0);
        }

        let scroll = NSScrollView::new(mtm);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&view));
        let height =
            scroll
                .heightAnchor()
                .constraintEqualToConstant(box_height(1, line_height, max_lines));
        height.setActive(true);

        Self {
            scroll,
            view,
            height,
            line_height,
            max_lines,
        }
    }

    /// The text as it is now.
    #[must_use]
    pub fn text(&self) -> String {
        self.view.string().to_string()
    }

    /// Replaces the text. The same text again changes nothing, not even the selection.
    pub fn set_text(&self, text: &str) {
        let text = NSString::from_str(text);
        if self.view.string().isEqualToString(&text) {
            return;
        }
        self.view.quietly(|| self.view.setString(&text));
        // Older edits no longer fit this text.
        self.forget_edits();
        self.fit();
    }

    /// Makes the edits so far impossible to undo.
    pub fn forget_edits(&self) {
        self.view.breakUndoCoalescing();
        if let Some(undo) = self.view.undoManager() {
            undo.removeAllActions();
        }
    }

    /// Whether there is no text.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.view.string().length() == 0
    }

    /// The selected text, or `None` when nothing is selected.
    #[must_use]
    pub fn selection(&self) -> Option<String> {
        selected_text(&self.view)
    }

    /// Selects all the text.
    pub fn select_all(&self) {
        // SAFETY: a missing sender is allowed.
        unsafe { self.view.selectAll(None) };
    }

    /// Sets whether the owner can change the text. It can be selected either way.
    pub fn set_editable(&self, on: bool) {
        self.view.quietly(|| self.view.setEditable(on));
    }

    /// Adds a line at the cursor, if the text is editable.
    pub fn add_line(&self) {
        if self.view.isEditable() {
            self.view.add_line();
        }
    }

    /// Carries out an editing shortcut. Read-only text can only be selected.
    pub fn edit(&self, command: EditCommand) {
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
            EditCommand::Cut | EditCommand::Paste | EditCommand::Undo => {}
        }
    }

    /// Whether an input method is in the middle of a word.
    #[must_use]
    pub fn is_composing(&self) -> bool {
        self.view.hasMarkedText()
    }

    /// Ends a word an input method is in the middle of, leaving what is there of it.
    pub fn end_composing(&self) {
        if self.is_composing() {
            self.view.quietly(|| self.view.unmarkText());
            // The input method keeps the word too, and would go on with it.
            if let Some(input) = self.view.inputContext() {
                input.discardMarkedText();
            }
        }
    }

    /// Gives the box the height its text needs. The width must have been laid out.
    pub fn fit(&self) {
        // SAFETY: the view keeps both for as long as it lives.
        let (layout, container) = unsafe { (self.view.layoutManager(), self.view.textContainer()) };
        if let (Some(layout), Some(container)) = (layout, container) {
            layout.ensureLayoutForTextContainer(&container);
            let used = layout.usedRectForTextContainer(&container).size.height;
            let lines = line_count(used, self.line_height, self.max_lines);
            self.height
                .setConstant(box_height(lines, self.line_height, self.max_lines));
        }
    }

    /// Brings the end of the text into view.
    pub fn scroll_to_end(&self) {
        self.view
            .scrollRangeToVisible(NSRange::new(self.view.string().length(), 0));
    }

    /// Brings the cursor into view.
    pub fn scroll_to_cursor(&self) {
        self.view.scrollRangeToVisible(self.view.selectedRange());
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSView {
        &self.scroll
    }

    /// The view that takes the keyboard.
    pub(super) fn input(&self) -> &NSView {
        &self.view
    }
}

/// The text selected in this view, or `None` when nothing is selected.
pub(super) fn selected_text(view: &NSTextView) -> Option<String> {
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
