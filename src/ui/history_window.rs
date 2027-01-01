//! The History window. It shows a [`View`] of History and reports what the owner does.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSBackingStoreType, NSBorderType, NSColor,
    NSControlTextEditingDelegate, NSEvent, NSEventType, NSFont, NSLayoutConstraint,
    NSLineBreakMode, NSScrollView, NSSegmentSwitchTracking, NSSegmentedControl, NSStackView,
    NSStackViewGravity, NSTableCellView, NSTableColumn, NSTableView, NSTableViewDataSource,
    NSTableViewDelegate, NSTextField, NSTextView, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRange,
    NSRect, NSSize, NSString, NSTimeZone, ns_string,
};

use super::controls::{ComputedButton, Target};
use super::logo;
use super::notice::NoticeView;
use super::text_box::selected_text;
use super::{column, line, name, present};
use crate::history_model::{Action, Contents, Tab, View, format_time, label, neighbors, preview};
use crate::keyboard::is_command_key;
use crate::notice::Notice;
use crate::store::{Entry, EntryId};

const SIZE: NSSize = NSSize::new(640.0, 560.0);
const SMALLEST: NSSize = NSSize::new(480.0, 380.0);
const MARGIN: f64 = 20.0;
const ROW_HEIGHT: f64 = 24.0;
/// Titles and widths. The last column takes what is left.
const COLUMNS: [(&str, f64); 3] = [("Time", 130.0), ("Status", 150.0), ("Text", 200.0)];

const TABS: [(Tab, &str); 4] = [
    (Tab::All, "All"),
    (Tab::Dictations, "Dictations"),
    (Tab::Prompts, "Prompts"),
    (Tab::Translations, "Translations"),
];

/// What the window says about a part of History.
struct Words {
    question: &'static str,
    empty: &'static str,
    /// The title of the second column.
    label: &'static str,
}

fn words(tab: Tab) -> Words {
    match tab {
        Tab::All => Words {
            question: "Delete all dictations, prompts and translations in History? This can't be undone.",
            empty: "Nothing here yet. Your dictations, prompts and translations will appear here.",
            label: "Kind",
        },
        Tab::Dictations => Words {
            question: "Delete all dictations? This can't be undone.",
            empty: "No dictations yet. What you dictate will appear here.",
            label: "Status",
        },
        Tab::Prompts => Words {
            question: "Delete all prompts in History? This can't be undone.",
            empty: "No prompts yet. What you ask and the answers will appear here.",
            label: "Prompt",
        },
        Tab::Translations => Words {
            question: "Delete all translations? This can't be undone.",
            empty: "No translations yet. What you translate will appear here.",
            label: "Languages",
        },
    }
}

type Send = Rc<dyn Fn(Action)>;

/// What is on screen, so that a click is about that and nothing newer.
#[derive(Default, Clone, Copy)]
struct Shown {
    entry: Option<EntryId>,
    newer: Option<usize>,
    older: Option<usize>,
    asks_to_clear: bool,
}

struct WindowIvars {
    shown: Rc<Cell<Shown>>,
    text: Retained<NSTextView>,
    send: Send,
}

define_class!(
    // SAFETY: NSWindow's subclassing rules are kept (every override calls super for what it does
    // not handle), and KeyWindow does not implement Drop.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[ivars = WindowIvars]
    struct KeyWindow;

    impl KeyWindow {
        // Offered here before the menu, whose Copy needs selected text.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the superclass implements this method with this signature.
            self.copies(event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }

        // Escape ends up here when no view uses it.
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            (self.ivars().send)(Action::CancelClear);
        }
    }
);

impl KeyWindow {
    fn new(mtm: MainThreadMarker, ivars: WindowIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        let style =
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable;
        // SAFETY: this is NSWindow's designated initialiser with the argument types it takes.
        unsafe {
            msg_send![
                super(this),
                initWithContentRect: NSRect::new(NSPoint::ZERO, SIZE),
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: true,
            ]
        }
    }

    /// Copies the selected part of the text, or else all of it, if this is Command+C.
    fn copies(&self, event: &NSEvent) -> bool {
        if event.r#type() != NSEventType::KeyDown || !is_command_key(self.mtm(), event, 'c') {
            return false;
        }
        let ivars = self.ivars();
        let part = selected_text(&ivars.text).map(Action::CopyPart);
        if let Some(action) = part.or_else(|| ivars.shown.get().entry.map(Action::Copy)) {
            (ivars.send)(action);
        }
        true
    }
}

/// An entry as the table shows it.
#[derive(PartialEq, Eq)]
struct Row {
    id: EntryId,
    /// One text for each of [`COLUMNS`].
    cells: [String; COLUMNS.len()],
}

struct DelegateIvars {
    rows: RefCell<Vec<Row>>,
    /// Whether the selection is being changed from code.
    quiet: Cell<bool>,
    send: Send,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    struct Delegate;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signature matches that of NSWindowDelegate.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            (self.ivars().send)(Action::Close);
        }
    }

    // SAFETY: the method signature matches that of NSTableViewDataSource.
    unsafe impl NSTableViewDataSource for Delegate {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &NSTableView) -> NSInteger {
            // Never fails: a page holds a few entries.
            self.ivars().rows.borrow().len().try_into().unwrap_or(0)
        }
    }

    // SAFETY: NSControlTextEditingDelegate has only optional methods, and none is implemented.
    unsafe impl NSControlTextEditingDelegate for Delegate {}

    // SAFETY: the method signatures match those of NSTableViewDelegate.
    unsafe impl NSTableViewDelegate for Delegate {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_column(
            &self,
            table: &NSTableView,
            column: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            self.cell_view(table, column, row)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_did_change(&self, notification: &NSNotification) {
            if self.ivars().quiet.get() {
                return;
            }
            let table = notification.object();
            let row = table
                .and_then(|table| table.downcast::<NSTableView>().ok())
                .and_then(|table| usize::try_from(table.selectedRow()).ok());
            let id = row.and_then(|row| self.ivars().rows.borrow().get(row).map(|row| row.id));
            if let Some(id) = id {
                (self.ivars().send)(Action::Select(id));
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, send: Send) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars {
            rows: RefCell::default(),
            quiet: Cell::new(false),
            send,
        });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }

    fn cell_view(
        &self,
        table: &NSTableView,
        column: Option<&NSTableColumn>,
        row: NSInteger,
    ) -> Option<Retained<NSView>> {
        let column = table.columnWithIdentifier(&column?.identifier());
        let rows = self.ivars().rows.borrow();
        let row = rows.get(usize::try_from(row).ok()?)?;
        let text = row.cells.get(usize::try_from(column).ok()?)?;
        Some(Retained::into_super(cell(self.mtm(), text)))
    }
}

/// The History window.
pub struct HistoryWindow {
    window: Retained<KeyWindow>,
    /// Why there are no entries to show.
    unreadable: NoticeView,
    /// What went wrong with the last thing the owner did.
    notice: NoticeView,
    tabs: Tabs,
    question: Retained<NSStackView>,
    warning: NoticeView,
    cancel: ComputedButton,
    /// Shown instead of the entries when there are none.
    message: Retained<NSTextField>,
    /// The table and everything below it.
    entries: Retained<NSStackView>,
    table: Retained<NSTableView>,
    page: Retained<NSTextField>,
    newer: ComputedButton,
    older: ComputedButton,
    open: ComputedButton,
    text: Retained<NSTextView>,
    shown: Rc<Cell<Shown>>,
    // The window and the table hold it weakly.
    delegate: Retained<Delegate>,
    /// The buttons that never change, which have to stay alive to work.
    _buttons: [ComputedButton; 4],
}

impl HistoryWindow {
    /// A hidden window.
    ///
    /// `on_action` runs while macOS is still handling the key press or click, so it should pass
    /// the news on and return, and must not drop the window.
    #[must_use]
    pub fn new(mtm: MainThreadMarker, on_action: impl Fn(Action) + 'static) -> Self {
        let send: Send = Rc::new(on_action);
        let shown = Rc::<Cell<Shown>>::default();
        let button = |title, label, action: fn(Shown) -> Option<Action>| {
            let (shown, send) = (Rc::clone(&shown), Rc::clone(&send));
            let button = ComputedButton::new(mtm, title, move || {
                let Some(action) = action(shown.get()) else {
                    return;
                };
                let event = NSApplication::sharedApplication(mtm).currentEvent();
                let repeated = event.is_some_and(|event| is_repeat(&event));
                // By the second click, Delete is already about the next entry.
                if !(repeated && matches!(action, Action::Delete(_))) {
                    send(action);
                }
            });
            name(button.view(), label);
            button
        };

        let delegate = Delegate::new(mtm, Rc::clone(&send));
        let table = table(mtm, &delegate);
        let table_view = NSScrollView::new(mtm);
        table_view.setDocumentView(Some(&table));
        table_view.setHasVerticalScroller(true);
        let (text_view, text) = full_text(mtm);
        for scroll in [&table_view, &text_view] {
            scroll.setBorderType(NSBorderType::BezelBorder);
        }

        let newer = button("Newer", "Newer entries", |shown| {
            shown.newer.map(Action::ShowPage)
        });
        let older = button("Older", "Older entries", |shown| {
            shown.older.map(Action::ShowPage)
        });
        let clear = button("Clear All…", "Delete all entries", |_| {
            Some(Action::AskToClear)
        });
        let open = button("Open", "Go on with this prompt", |shown| {
            shown.entry.map(Action::Open)
        });
        let copy = button("Copy", "Copy the full text", |shown| {
            shown.entry.map(Action::Copy)
        });
        let delete = button("Delete", "Delete this entry", |shown| {
            shown.entry.map(Action::Delete)
        });
        let cancel = button("Cancel", "Cancel, delete nothing", |_| {
            Some(Action::CancelClear)
        });
        // Return cancels.
        cancel.view().setKeyEquivalent(ns_string!("\r"));
        let confirm = button("Delete All", "Delete all entries now", |_| {
            Some(Action::ConfirmClear)
        });

        let page = NSTextField::labelWithString(ns_string!(""), mtm);
        let paging = line(mtm, &[newer.view(), &page, older.view()]);
        trailing(&paging, &[&clear]);
        // Apart, so that one is not clicked for the other.
        // Open comes and goes, and so is last, where it moves nothing.
        let actions = line(mtm, &[copy.view(), open.view()]);
        trailing(&actions, &[&delete]);
        let entries = wide_column(mtm, &[&table_view, &paging, &text_view, &actions]);
        share_height(&table_view, &text_view);

        let [unreadable, notice, warning] = [(); 3].map(|()| NoticeView::new(mtm, |_| {}));
        let question = line(mtm, &[warning.view()]);
        trailing(&question, &[&cancel, &confirm]);
        let message = NSTextField::labelWithString(ns_string!(""), mtm);
        message.setTextColor(Some(&NSColor::secondaryLabelColor()));

        let tabs = Tabs::new(mtm, &send);
        let problems = [unreadable.view(), notice.view()];
        let rows: [&NSView; 5] = [tabs.view(), problems[0], problems[1], &question, &entries];
        let content = wide_column(mtm, &rows);
        let window = KeyWindow::new(
            mtm,
            WindowIvars {
                shown: Rc::clone(&shown),
                text: text.clone(),
                send,
            },
        );
        set_up_window(&window, &content, &message, &delegate);
        window.setInitialFirstResponder(Some(&table));

        Self {
            window,
            unreadable,
            notice,
            tabs,
            question,
            warning,
            cancel,
            message,
            entries,
            table,
            page,
            newer,
            older,
            open,
            text,
            shown,
            delegate,
            _buttons: [clear, copy, delete, confirm],
        }
    }

    /// Opens the window, or brings it to the front, and gives it the keyboard.
    pub fn show(&self) {
        present(&self.window);
    }

    /// Shows History as it is now.
    pub fn render(&self, view: &View) {
        let words = words(view.tab());
        self.tabs.select(view.tab());
        self.warning
            .set(Some(&Notice::Warning(words.question.into())));
        if let Some(column) = self.table.tableColumns().iter().nth(1) {
            column.setTitle(&NSString::from_str(words.label));
        }
        let mut shown = Shown {
            asks_to_clear: view.asks_to_clear,
            ..Shown::default()
        };
        // Whatever takes the place of the entries also clears them from the hidden views.
        let (entries, message, unreadable): (&[Entry], _, _) = match &view.contents {
            Contents::Loading => (&[], "Loading…", None),
            Contents::Unreadable(problem) => (&[], "", Some(problem)),
            Contents::Page { page, selected } => {
                shown.entry = *selected;
                (shown.newer, shown.older) = neighbors(page);
                let label = format!("Page {} of {}", page.page + 1, page.pages);
                self.page.setStringValue(&NSString::from_str(&label));
                let empty = page.entries.is_empty();
                (&page.entries, if empty { words.empty } else { "" }, None)
            }
        };
        self.render_entries(entries, shown.entry, view.tab());
        let is_prompting = matches!(shown.entry, Some(EntryId::Prompting(_)));
        self.open.view().setHidden(!is_prompting);
        self.unreadable.set(unreadable);
        self.notice.set(view.notice.as_ref());
        self.message.setStringValue(&NSString::from_str(message));
        self.message.setHidden(message.is_empty());
        self.entries.setHidden(shown.entry.is_none());
        self.newer.view().setEnabled(shown.newer.is_some());
        self.older.view().setEnabled(shown.older.is_some());

        self.question.setHidden(!shown.asks_to_clear);
        let before = self.shown.replace(shown);
        let appeared = before.entry.is_none() && shown.entry.is_some();
        if appeared && self.nothing_has_the_keyboard() {
            self.window.makeFirstResponder(Some(&self.table));
        }
        if shown.asks_to_clear && !before.asks_to_clear {
            self.window.makeFirstResponder(Some(self.cancel.view()));
        } else if before.asks_to_clear && !shown.asks_to_clear {
            self.window.makeFirstResponder(Some(&self.table));
        }
    }

    /// Without a view to give keys to, a window keeps them itself.
    fn nothing_has_the_keyboard(&self) -> bool {
        self.window
            .firstResponder()
            .is_none_or(|focus| focus.isEqual(Some(&self.window)))
    }

    fn render_entries(&self, entries: &[Entry], selected: Option<EntryId>, tab: Tab) {
        let now = now_ms();
        let zone = NSTimeZone::localTimeZone();
        let rows: Vec<Row> = entries
            .iter()
            .map(|entry| row(entry, tab, now, &zone))
            .collect();
        let place = rows.iter().position(|row| Some(row.id) == selected);
        let ivars = self.delegate.ivars();
        ivars.quiet.set(true);
        if *ivars.rows.borrow() != rows {
            ivars.rows.replace(rows);
            self.table.reloadData();
        }
        if let Some(place) = place
            && let Ok(row) = NSInteger::try_from(place)
            && self.table.selectedRow() != row
        {
            let index = NSIndexSet::indexSetWithIndex(place);
            self.table
                .selectRowIndexes_byExtendingSelection(&index, false);
            self.table.scrollRowToVisible(row);
        }
        ivars.quiet.set(false);

        let entry = place.and_then(|place| entries.get(place));
        let text = NSString::from_str(entry.map_or("", |entry| &entry.text));
        // The same text again must not take away what is selected in it.
        if self.shown.get().entry != selected || !self.text.string().isEqualToString(&text) {
            self.text.setString(&text);
            self.text.setSelectedRange(NSRange::new(0, 0));
            self.text.scrollRangeToVisible(NSRange::new(0, 0));
        }
    }
}

/// The switch between the parts of History.
struct Tabs {
    view: Retained<NSSegmentedControl>,
    row: Retained<NSStackView>,
    _target: Retained<Target>,
}

impl Tabs {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let titles = TABS.map(|(_, title)| NSString::from_str(title));
        // SAFETY: there is no target or action yet, so nothing is required of them.
        let view = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&titles),
                NSSegmentSwitchTracking::SelectOne,
                None,
                None,
                mtm,
            )
        };
        name(&view, "Part of History");
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let (view, send) = (view.clone(), Rc::clone(send));
            move || {
                let place = usize::try_from(view.selectedSegment()).ok();
                if let Some((tab, _)) = place.and_then(|place| TABS.get(place)) {
                    send(Action::ShowTab(*tab));
                }
            }
        });
        let heading = logo::caption(mtm, "History");
        let row = line(mtm, &[&logo::tile(mtm, logo::LARGE_SIDE), &heading]);
        row.addView_inGravity(&view, NSStackViewGravity::Center);
        Self {
            view,
            row,
            _target: target,
        }
    }

    fn select(&self, tab: Tab) {
        let place = TABS.iter().position(|(known, _)| *known == tab);
        if let Some(place) = place.and_then(|place| place.try_into().ok()) {
            self.view.setSelectedSegment(place);
        }
    }

    fn view(&self) -> &NSView {
        &self.row
    }
}

impl Drop for HistoryWindow {
    fn drop(&mut self) {
        // AppKit keeps text views and tables for a while after their window is gone.
        self.render_entries(&[], None, Tab::All);
    }
}

fn row(entry: &Entry, tab: Tab, now: i64, zone: &NSTimeZone) -> Row {
    let (name, text) = label(entry, tab);
    Row {
        id: entry.id,
        cells: [
            format_time(entry.created_ms, now, zone),
            name.into(),
            preview(text),
        ],
    }
}

fn now_ms() -> i64 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX)
}

/// Whether an event repeats the one before it, as in a double click or while a key is held.
fn is_repeat(event: &NSEvent) -> bool {
    match event.r#type() {
        NSEventType::KeyDown => event.isARepeat(),
        NSEventType::LeftMouseDown | NSEventType::LeftMouseUp => event.clickCount() > 1,
        _ => false,
    }
}

fn set_up_window(window: &KeyWindow, content: &NSView, message: &NSView, delegate: &Delegate) {
    // SAFETY: closing must not release the window, which `HistoryWindow` owns.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(ns_string!("Micropop History"));
    // The heading beside the tabs says it.
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window.setCollectionBehavior(NSWindowCollectionBehavior::MoveToActiveSpace);
    // macOS would keep a picture of the window, and so of the texts, on disk.
    window.setRestorable(false);
    window.setContentMinSize(SMALLEST);
    window.setDelegate(Some(ProtocolObject::from_ref(delegate)));

    let background = NSView::new(window.mtm());
    for view in [content, message] {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        background.addSubview(view);
    }
    let bottom = content
        .bottomAnchor()
        .constraintLessThanOrEqualToAnchor_constant(&background.bottomAnchor(), -MARGIN);
    let fills = content
        .bottomAnchor()
        .constraintEqualToAnchor_constant(&background.bottomAnchor(), -MARGIN);
    // Gives way when the entries, the only part that can grow, are hidden.
    fills.setPriority(500.0);
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        content
            .topAnchor()
            .constraintEqualToAnchor_constant(&background.topAnchor(), MARGIN),
        content
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&background.leadingAnchor(), MARGIN),
        content
            .trailingAnchor()
            .constraintEqualToAnchor_constant(&background.trailingAnchor(), -MARGIN),
        bottom,
        fills,
        message
            .centerXAnchor()
            .constraintEqualToAnchor(&background.centerXAnchor()),
        message
            .centerYAnchor()
            .constraintEqualToAnchor(&background.centerYAnchor()),
    ]));
    window.setContentView(Some(&background));
    window.setContentSize(SIZE);
}

/// Puts buttons at the end of a line.
fn trailing(line: &NSStackView, buttons: &[&ComputedButton]) {
    for button in buttons {
        line.addView_inGravity(button.view(), NSStackViewGravity::Trailing);
    }
}

/// Gives the table somewhat more height than the text below it.
fn share_height(table: &NSView, text: &NSView) {
    table
        .heightAnchor()
        .constraintEqualToAnchor_multiplier(&text.heightAnchor(), 1.5)
        .setActive(true);
}

/// Views below each other, each as wide as the column.
fn wide_column(mtm: MainThreadMarker, views: &[&NSView]) -> Retained<NSStackView> {
    let column = column(mtm, views);
    column.setSpacing(12.0);
    for view in views {
        view.widthAnchor()
            .constraintEqualToAnchor(&column.widthAnchor())
            .setActive(true);
    }
    column
}

fn table(mtm: MainThreadMarker, delegate: &Delegate) -> Retained<NSTableView> {
    let table = NSTableView::new(mtm);
    for (title, width) in COLUMNS {
        let title = NSString::from_str(title);
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &title);
        column.setTitle(&title);
        column.setWidth(width);
        table.addTableColumn(&column);
    }
    table.setRowHeight(ROW_HEIGHT);
    table.setUsesAlternatingRowBackgroundColors(true);
    table.setAllowsColumnReordering(false);
    table.setAllowsEmptySelection(false);
    name(&table, "Entries");
    // SAFETY: the table holds both weakly, and `HistoryWindow` keeps them alive.
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(delegate)));
        table.setDelegate(Some(ProtocolObject::from_ref(delegate)));
    }
    table
}

/// A table cell with one line of text.
fn cell(mtm: MainThreadMarker, text: &str) -> Retained<NSTableCellView> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    label.setTranslatesAutoresizingMaskIntoConstraints(false);
    let cell = NSTableCellView::new(mtm);
    cell.addSubview(&label);
    // SAFETY: the cell holds the label strongly as its subview.
    unsafe { cell.setTextField(Some(&label)) };
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        label
            .leadingAnchor()
            .constraintEqualToAnchor(&cell.leadingAnchor()),
        label
            .trailingAnchor()
            .constraintEqualToAnchor(&cell.trailingAnchor()),
        label
            .centerYAnchor()
            .constraintEqualToAnchor(&cell.centerYAnchor()),
    ]));
    cell
}

/// The read-only text of the selected entry, and the scroll view around it.
fn full_text(mtm: MainThreadMarker) -> (Retained<NSScrollView>, Retained<NSTextView>) {
    let scroll = NSTextView::scrollableTextView(mtm);
    let text = scroll
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
        // Never needed: that is what the scroll view was made with.
        .unwrap_or_else(|| NSTextView::new(mtm));
    text.setEditable(false);
    text.setRichText(false);
    text.setFont(Some(&NSFont::systemFontOfSize(14.0)));
    text.setTextColor(Some(&NSColor::labelColor()));
    text.setTextContainerInset(NSSize::new(4.0, 8.0));
    text.setAccessibilityLabel(Some(ns_string!("Full text")));
    (scroll, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(count: isize) -> Retained<NSEvent> {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseUp,
            NSPoint::ZERO,
            objc2_app_kit::NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            count,
            1.0,
        )
        .unwrap()
    }

    fn space(repeat: bool) -> Retained<NSEvent> {
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::ZERO,
            objc2_app_kit::NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            ns_string!(" "),
            ns_string!(" "),
            repeat,
            49,
        )
        .unwrap()
    }

    #[test]
    fn a_double_click_and_a_held_key_are_repeats() {
        assert!(!is_repeat(&click(1)));
        assert!(is_repeat(&click(2)));
        assert!(!is_repeat(&space(false)));
        assert!(is_repeat(&space(true)));
    }
}
