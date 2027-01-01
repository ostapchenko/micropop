//! The list of pages on the left of Settings.

use std::cell::Cell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSControlTextEditingDelegate, NSLayoutConstraint, NSScrollView, NSTableCellView, NSTableColumn,
    NSTableView, NSTableViewDataSource, NSTableViewDelegate, NSTableViewStyle, NSView,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSNotification, NSObject, NSObjectProtocol, ns_string,
};

use super::controls::Send;
use crate::settings_model::{Action, Pane};
use crate::ui::components::color::Ink;
use crate::ui::components::icon::Icon;
use crate::ui::components::label::Label;
use crate::ui::components::layout::{scrolling, set_width};
use crate::ui::components::{logo, name};

const ROW_HEIGHT: f64 = 34.0;
/// The size of a page's symbol.
const SYMBOL: f64 = 14.0;
/// The space that sets About apart.
const GAP_HEIGHT: f64 = 14.0;
/// Room around the logo, so that it does not look like a page.
const LOGO_HEIGHT: f64 = 44.0;

/// A row of the list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// Whose settings these are.
    Logo,
    /// What the pages below have in common.
    Heading(&'static str),
    /// Room before what belongs to no group.
    Gap,
    /// A page.
    Page(Pane),
}

/// The list: what Micropop does, and below it who does the work.
const ENTRIES: [Entry; 11] = [
    Entry::Logo,
    Entry::Page(Pane::General),
    Entry::Heading("Features"),
    Entry::Page(Pane::Dictation),
    Entry::Page(Pane::Prompts),
    Entry::Page(Pane::Translation),
    Entry::Heading("Providers"),
    Entry::Page(Pane::Audio),
    Entry::Page(Pane::Text),
    Entry::Gap,
    Entry::Page(Pane::About),
];

/// What the list calls a page, and its symbol.
fn look(pane: Pane) -> (&'static str, &'static str) {
    match pane {
        Pane::General => ("General", "gearshape.fill"),
        Pane::Dictation => ("Dictation", "mic.fill"),
        Pane::Prompts => ("Prompts", "text.bubble.fill"),
        Pane::Translation => ("Translation", "translate"),
        Pane::Audio => ("Audio", "waveform"),
        Pane::Text => ("Text", "sparkles"),
        Pane::About => ("About", "info.circle.fill"),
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
            let mtm = self.mtm();
            let cell = entry_at(row).and_then(|entry| match entry {
                Entry::Page(pane) => Some(cell(mtm, pane)),
                Entry::Logo => Some(logo_cell(mtm)),
                Entry::Heading(words) => Some(heading(mtm, words)),
                Entry::Gap => None,
            });
            cell.map(Retained::into_super)
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn height_of_row(&self, _table: &NSTableView, row: NSInteger) -> f64 {
            match entry_at(row) {
                Some(Entry::Logo) => LOGO_HEIGHT,
                Some(Entry::Gap) => GAP_HEIGHT,
                _ => ROW_HEIGHT,
            }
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
        // SAFETY: the table holds it weakly, and `Sidebar` keeps it alive.
        unsafe { table.setDataSource(Some(ProtocolObject::from_ref(&*list))) };
        // SAFETY: as above.
        unsafe { table.setDelegate(Some(ProtocolObject::from_ref(&*list))) };
        let view = scrolling(mtm, &table);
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
    let label = Label::small(mtm);
    label.set(words);
    let caption = label.view();
    caption.setTranslatesAutoresizingMaskIntoConstraints(false);
    let cell = NSTableCellView::new(mtm);
    cell.addSubview(caption);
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

/// The logo with Micropop's name.
fn logo_cell(mtm: MainThreadMarker) -> Retained<NSTableCellView> {
    let logo = logo::tile(mtm, logo::LARGE_SIDE);
    beside(mtm, &logo, &Label::caption(mtm, "Micropop"))
}

/// A page's icon and name.
fn cell(mtm: MainThreadMarker, pane: Pane) -> Retained<NSTableCellView> {
    let (words, image) = look(pane);
    let icon = Icon::new(mtm, Ink::Strong).sized(SYMBOL);
    icon.set(image, "");
    // As wide as the logo, so that all names are in line.
    set_width(icon.view(), logo::LARGE_SIDE);
    beside(mtm, icon.view(), &Label::new(mtm, words))
}

/// A cell with an image and words.
fn beside(mtm: MainThreadMarker, image: &NSView, caption: &Label) -> Retained<NSTableCellView> {
    let caption = caption.view();
    let cell = NSTableCellView::new(mtm);
    for view in [image, caption] {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        cell.addSubview(view);
    }
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        image
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&cell.leadingAnchor(), 2.0),
        image
            .centerYAnchor()
            .constraintEqualToAnchor(&cell.centerYAnchor()),
        caption
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&image.trailingAnchor(), 8.0),
        caption
            .centerYAnchor()
            .constraintEqualToAnchor(&cell.centerYAnchor()),
    ]));
    cell
}
