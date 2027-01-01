//! The list of pages on the left of Settings.

use std::cell::Cell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSColor, NSControlTextEditingDelegate, NSLayoutConstraint, NSScrollView, NSTableCellView,
    NSTableColumn, NSTableView, NSTableViewDataSource, NSTableViewDelegate, NSTableViewStyle,
    NSView,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSNotification, NSObject, NSObjectProtocol, ns_string,
};

use super::form::{label, small};
use crate::settings_model::{Action, Pane};
use crate::ui::controls::tile;
use crate::ui::name;
use crate::ui::settings_controls::Send;

const ROW_HEIGHT: f64 = 34.0;
const ICON_SIDE: f64 = 22.0;

/// A row of the list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// What the pages below have in common.
    Heading(&'static str),
    /// A page.
    Page(Pane),
}

/// The list: what Micropop does, and below it who does the work.
const ENTRIES: [Entry; 8] = [
    Entry::Page(Pane::General),
    Entry::Heading("Features"),
    Entry::Page(Pane::Dictation),
    Entry::Page(Pane::Conversations),
    Entry::Page(Pane::Translation),
    Entry::Heading("Providers"),
    Entry::Page(Pane::Audio),
    Entry::Page(Pane::Text),
];

/// What the list calls a page, and its symbol with the color behind it.
fn look(pane: Pane) -> (&'static str, &'static str, Retained<NSColor>) {
    match pane {
        Pane::General => ("General", "gearshape.fill", NSColor::systemGrayColor()),
        Pane::Dictation => ("Dictation", "mic.fill", NSColor::systemPinkColor()),
        Pane::Conversations => (
            "Conversations",
            "text.bubble.fill",
            NSColor::systemOrangeColor(),
        ),
        Pane::Translation => ("Translation", "translate", NSColor::systemGreenColor()),
        Pane::Audio => ("Audio", "waveform", NSColor::systemTealColor()),
        Pane::Text => ("Text", "sparkles", NSColor::systemBlueColor()),
    }
}

fn entry_at(row: NSInteger) -> Option<Entry> {
    let row = usize::try_from(row).ok()?;
    ENTRIES.get(row).copied()
}

struct ListIvars {
    /// Whether the selection is being changed from code.
    quiet: Cell<bool>,
    send: Send,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and List does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ListIvars]
    struct List;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for List {}

    // SAFETY: the method signature matches that of NSTableViewDataSource.
    unsafe impl NSTableViewDataSource for List {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &NSTableView) -> NSInteger {
            // Never fails: there are a few rows.
            ENTRIES.len().try_into().unwrap_or(0)
        }
    }

    // SAFETY: NSControlTextEditingDelegate has only optional methods, and none is implemented.
    unsafe impl NSControlTextEditingDelegate for List {}

    // SAFETY: the method signatures match those of NSTableViewDelegate.
    unsafe impl NSTableViewDelegate for List {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_column(
            &self,
            _table: &NSTableView,
            _column: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            entry_at(row).map(|entry| match entry {
                Entry::Page(pane) => Retained::into_super(cell(self.mtm(), pane)),
                Entry::Heading(words) => Retained::into_super(heading(self.mtm(), words)),
            })
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn can_select(&self, _table: &NSTableView, row: NSInteger) -> bool {
            matches!(entry_at(row), Some(Entry::Page(_)))
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_did_change(&self, notification: &NSNotification) {
            if self.ivars().quiet.get() {
                return;
            }
            let table = notification.object();
            let row = table
                .and_then(|table| table.downcast::<NSTableView>().ok())
                .and_then(|table| entry_at(table.selectedRow()));
            if let Some(Entry::Page(pane)) = row {
                (self.ivars().send)(Action::ShowPane(pane));
            }
        }
    }
);

impl List {
    fn new(mtm: MainThreadMarker, send: Send) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ListIvars {
            quiet: Cell::new(false),
            send,
        });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// The list of pages.
pub(super) struct Sidebar {
    view: Retained<NSScrollView>,
    table: Retained<NSTableView>,
    // The table holds it weakly.
    list: Retained<List>,
}

impl Sidebar {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let list = List::new(mtm, Rc::clone(send));
        let table = NSTableView::new(mtm);
        let column =
            NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("page"));
        table.addTableColumn(&column);
        table.setHeaderView(None);
        table.setStyle(NSTableViewStyle::SourceList);
        table.setRowHeight(ROW_HEIGHT);
        table.setAllowsEmptySelection(false);
        name(&table, "Settings pages");
        // SAFETY: the table holds both weakly, and `Sidebar` keeps them alive.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*list)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*list)));
        }
        let view = NSScrollView::new(mtm);
        view.setDrawsBackground(false);
        view.setDocumentView(Some(&table));
        Self { view, table, list }
    }

    /// Shows which page is open.
    pub(super) fn select(&self, pane: Pane) {
        let Some(place) = ENTRIES.iter().position(|known| *known == Entry::Page(pane)) else {
            return;
        };
        if usize::try_from(self.table.selectedRow()) != Ok(place) {
            let quiet = &self.list.ivars().quiet;
            quiet.set(true);
            let index = NSIndexSet::indexSetWithIndex(place);
            self.table
                .selectRowIndexes_byExtendingSelection(&index, false);
            quiet.set(false);
        }
    }

    /// The view that takes the keyboard.
    pub(super) fn input(&self) -> &NSView {
        &self.table
    }

    pub(super) fn view(&self) -> &NSView {
        &self.view
    }
}

/// The heading of a group, low in its row so that it belongs to what follows.
fn heading(mtm: MainThreadMarker, words: &str) -> Retained<NSTableCellView> {
    let caption = small(mtm, words);
    caption.setTranslatesAutoresizingMaskIntoConstraints(false);
    let cell = NSTableCellView::new(mtm);
    cell.addSubview(&caption);
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        caption
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&cell.leadingAnchor(), 2.0),
        caption
            .bottomAnchor()
            .constraintEqualToAnchor_constant(&cell.bottomAnchor(), -4.0),
    ]));
    cell
}

/// A page's icon and name.
fn cell(mtm: MainThreadMarker, pane: Pane) -> Retained<NSTableCellView> {
    let (words, image, color) = look(pane);
    let tile = tile(mtm, image, &color, ICON_SIDE);
    let caption = label(mtm, words);

    let cell = NSTableCellView::new(mtm);
    for view in [&*tile as &NSView, &caption] {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        cell.addSubview(view);
    }
    // SAFETY: the cell holds the label strongly as its subview.
    unsafe { cell.setTextField(Some(&caption)) };
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        tile.leadingAnchor()
            .constraintEqualToAnchor_constant(&cell.leadingAnchor(), 2.0),
        tile.centerYAnchor()
            .constraintEqualToAnchor(&cell.centerYAnchor()),
        caption
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&tile.trailingAnchor(), 8.0),
        caption
            .centerYAnchor()
            .constraintEqualToAnchor(&cell.centerYAnchor()),
    ]));
    cell
}
