//! A list below a text field, which looks like a menu but leaves the keyboard to the field.

use std::cell::RefCell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSColor, NSControlTextEditingDelegate, NSEvent, NSEventMask,
    NSLayoutConstraint, NSLineBreakMode, NSPanel, NSScrollView, NSScrollerStyle, NSTableCellView,
    NSTableColumn, NSTableRowView, NSTableView, NSTableViewDataSource, NSTableViewDelegate,
    NSTableViewStyle, NSTrackingArea, NSTrackingAreaOptions, NSView, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindowDidResignKeyNotification,
    NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSNotification, NSNotificationCenter, NSObject,
    NSObjectProtocol, NSPoint, NSRect, NSSize, ns_string,
};

use super::form::label;
use crate::ui::name;
use crate::ui::panel::rounded_mask;

const ROW_HEIGHT: f64 = 24.0;
/// How many rows are shown before the list scrolls.
const VISIBLE_ROWS: f64 = 12.0;
/// Above the first row and below the last, and beside the highlight.
const MARGIN: f64 = 5.0;
const CORNER_RADIUS: f64 = 8.0;
const HIGHLIGHT_RADIUS: f64 = 5.0;
/// Between the edge and the text.
const INDENT: f64 = 12.0;
/// Between the field and the list.
const GAP: f64 = 4.0;

define_class!(
    // SAFETY: NSTableRowView puts no requirements on subclasses, and RowView does not implement
    // Drop.
    #[unsafe(super(NSTableRowView))]
    #[thread_kind = MainThreadOnly]
    struct RowView;

    impl RowView {
        // The list never has the keyboard, without which the highlight would be gray.
        #[unsafe(method(isEmphasized))]
        fn is_emphasized(&self) -> bool {
            true
        }

        #[unsafe(method(drawSelectionInRect:))]
        fn draw_selection(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let highlight = NSRect::new(
                NSPoint::new(MARGIN, 0.0),
                NSSize::new(bounds.size.width - 2.0 * MARGIN, bounds.size.height),
            );
            NSColor::selectedContentBackgroundColor().setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                highlight,
                HIGHLIGHT_RADIUS,
                HIGHLIGHT_RADIUS,
            )
            .fill();
        }
    }
);

define_class!(
    // SAFETY: NSTableView's subclassing rules are kept (the overrides only handle the mouse), and
    // MenuTable does not implement Drop.
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Box<dyn Fn(usize)>]
    struct MenuTable;

    impl MenuTable {
        // Its window never becomes the key window.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            if let Some(row) = self.row_under(event) {
                highlight(self, row);
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(row) = self.row_under(event) {
                (self.ivars())(row);
            }
        }
    }
);

impl MenuTable {
    fn new(mtm: MainThreadMarker, on_pick: impl Fn(usize) + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Box::new(on_pick));
        // SAFETY: this is NSTableView's designated initialiser with the argument it takes.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    fn row_under(&self, event: &NSEvent) -> Option<usize> {
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        usize::try_from(self.rowAtPoint(point)).ok()
    }
}

fn highlight(table: &NSTableView, row: usize) {
    let index = NSIndexSet::indexSetWithIndex(row);
    table.selectRowIndexes_byExtendingSelection(&index, false);
}

pub(super) struct Ivars {
    panel: Retained<NSPanel>,
    table: Retained<MenuTable>,
    items: RefCell<Vec<String>>,
    /// What the list is below, while it is open.
    anchor: RefCell<Option<Retained<NSView>>>,
    /// Sees the clicks elsewhere while the list is open.
    monitor: RefCell<Option<Retained<AnyObject>>>,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Suggestions does not implement
    // Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    /// The list. While it is closed it holds nothing.
    pub(super) struct Suggestions;

    impl Suggestions {
        #[unsafe(method(windowResigned:))]
        fn window_resigned(&self, _notification: &NSNotification) {
            self.close();
        }
    }

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Suggestions {}

    // SAFETY: the method signature matches that of NSTableViewDataSource.
    unsafe impl NSTableViewDataSource for Suggestions {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &NSTableView) -> NSInteger {
            // Never fails: memory would run out first.
            self.ivars().items.borrow().len().try_into().unwrap_or(0)
        }
    }

    // SAFETY: NSControlTextEditingDelegate has only optional methods, and none is implemented.
    unsafe impl NSControlTextEditingDelegate for Suggestions {}

    // SAFETY: the method signatures match those of NSTableViewDelegate.
    unsafe impl NSTableViewDelegate for Suggestions {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_column(
            &self,
            _table: &NSTableView,
            _column: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            let items = self.ivars().items.borrow();
            let text = usize::try_from(row).ok().and_then(|row| items.get(row));
            text.map(|text| Retained::into_super(cell(self.mtm(), text)))
        }

        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn row_view(&self, _table: &NSTableView, _row: NSInteger) -> Retained<NSTableRowView> {
            let this = RowView::alloc(self.mtm()).set_ivars(());
            // SAFETY: this is NSView's designated initialiser with the argument it takes.
            let row: Retained<RowView> =
                unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
            Retained::into_super(row)
        }
    }
);

impl Suggestions {
    /// A closed list, which says the place of what was clicked.
    pub(super) fn new(mtm: MainThreadMarker, on_pick: impl Fn(usize) + 'static) -> Retained<Self> {
        let table = MenuTable::new(mtm, on_pick);
        let column =
            NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), ns_string!("item"));
        table.addTableColumn(&column);
        table.setHeaderView(None);
        table.setStyle(NSTableViewStyle::Plain);
        table.setBackgroundColor(&NSColor::clearColor());
        table.setRowHeight(ROW_HEIGHT);
        table.setIntercellSpacing(NSSize::ZERO);
        table.setRefusesFirstResponder(true);
        name(&table, "Suggestions");
        let options = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the owner is the table itself, which implements what the options call, and
        // which holds the area as long as it lives.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(&table),
                None,
            )
        };
        table.addTrackingArea(&area);

        let this = Self::alloc(mtm).set_ivars(Ivars {
            panel: panel(mtm, &table),
            table: table.clone(),
            items: RefCell::default(),
            anchor: RefCell::new(None),
            monitor: RefCell::new(None),
        });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // SAFETY: the table holds both weakly, and this object keeps the table, which is not
        // shown once it is gone.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*this)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        }
        this
    }

    /// Opens the list with these items below a view, or changes what an open one holds.
    /// `on_leave` runs when something else in the app is clicked.
    pub(super) fn open(
        &self,
        anchor: &NSView,
        items: Vec<String>,
        highlighted: Option<usize>,
        on_leave: impl Fn() + 'static,
    ) {
        let ivars = self.ivars();
        ivars.items.replace(items);
        ivars.table.reloadData();
        match highlighted {
            Some(row) => self.show_row(row),
            // SAFETY: a missing sender is allowed.
            None => unsafe { ivars.table.deselectAll(None) },
        }
        let was_open = ivars.anchor.replace(Some(anchor.into())).is_some();
        let Some(window) = anchor.window().filter(|window| window.isVisible()) else {
            return;
        };
        ivars.panel.setFrame_display(self.frame(anchor), true);
        if was_open {
            return;
        }
        ivars.panel.setAlphaValue(window.alphaValue());
        // SAFETY: the panel is no window's child yet, and `close` takes it away again.
        unsafe { window.addChildWindow_ordered(&ivars.panel, NSWindowOrderingMode::Above) };
        // SAFETY: `windowResigned:` takes the notification. macOS forgets an observer by itself
        // once it is gone.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                self,
                sel!(windowResigned:),
                Some(NSWindowDidResignKeyNotification),
                Some(&window),
            );
        }
        self.watch_clicks(anchor, on_leave);
    }

    fn watch_clicks(&self, anchor: &NSView, on_leave: impl Fn() + 'static) {
        let (anchor, panel) = (anchor.retain(), self.ivars().panel.clone());
        let seen = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit passes an event that lives during the call.
            let clicked = unsafe { event.as_ref() };
            let mtm = anchor.mtm();
            let in_list = clicked.window(mtm).is_some_and(|window| *window == **panel);
            let point = anchor.convertPoint_fromView(clicked.locationInWindow(), None);
            let in_field = clicked.window(mtm) == anchor.window()
                && anchor.mouse_inRect(point, anchor.bounds());
            if !in_list && !in_field {
                on_leave();
            }
            event.as_ptr()
        });
        let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
        // SAFETY: the block returns the event it was given.
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &seen) };
        self.ivars().monitor.replace(monitor);
    }

    /// Closes the list and lets go of what it held.
    pub(super) fn close(&self) {
        let ivars = self.ivars();
        if ivars.anchor.take().is_none() {
            return;
        }
        if let Some(monitor) = ivars.monitor.take() {
            // SAFETY: this is a monitor that was added and not removed yet.
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
        // SAFETY: this only takes back what `open` did.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(self) };
        if let Some(parent) = ivars.panel.parentWindow() {
            parent.removeChildWindow(&ivars.panel);
        }
        ivars.panel.orderOut(None);
        ivars.items.take();
        ivars.table.reloadData();
    }

    pub(super) fn is_open(&self) -> bool {
        self.ivars().anchor.borrow().is_some()
    }

    /// The item at this place.
    pub(super) fn item(&self, place: usize) -> Option<String> {
        self.ivars().items.borrow().get(place).cloned()
    }

    /// The place of the highlighted item.
    pub(super) fn highlighted(&self) -> Option<usize> {
        usize::try_from(self.ivars().table.selectedRow()).ok()
    }

    /// Highlights the next item, or the one before. The ends stay where they are.
    pub(super) fn step(&self, down: bool) {
        let last = self.ivars().items.borrow().len().saturating_sub(1);
        self.show_row(match self.highlighted() {
            None => 0,
            Some(row) if down => (row + 1).min(last),
            Some(row) => row.saturating_sub(1),
        });
    }

    fn show_row(&self, row: usize) {
        highlight(&self.ivars().table, row);
        if let Ok(row) = row.try_into() {
            self.ivars().table.scrollRowToVisible(row);
        }
    }

    /// Where the list goes on the screen: below the view, or above it if there is no room.
    fn frame(&self, anchor: &NSView) -> NSRect {
        let Some(window) = anchor.window() else {
            return NSRect::ZERO;
        };
        let field = window.convertRectToScreen(anchor.convertRect_toView(anchor.bounds(), None));
        let rows = u32::try_from(self.ivars().items.borrow().len()).map_or(VISIBLE_ROWS, f64::from);
        let size = NSSize::new(
            field.size.width,
            rows.min(VISIBLE_ROWS) * ROW_HEIGHT + 2.0 * MARGIN,
        );
        let below = field.min().y - GAP - size.height;
        let bottom = window
            .screen()
            .map_or(below, |screen| screen.visibleFrame().min().y);
        let y = if below < bottom {
            field.max().y + GAP
        } else {
            below
        };
        NSRect::new(NSPoint::new(field.min().x, y), size)
    }
}

/// A window that looks like a menu and never takes the keyboard.
fn panel(mtm: MainThreadMarker, table: &NSTableView) -> Retained<NSPanel> {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        NSRect::ZERO,
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        true,
    );
    // SAFETY: closing must not release the panel, which `Suggestions` owns.
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(true);

    let scroll = NSScrollView::new(mtm);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);
    scroll.setDocumentView(Some(table));
    scroll.setTranslatesAutoresizingMaskIntoConstraints(false);

    let background = NSVisualEffectView::new(mtm);
    background.setMaterial(NSVisualEffectMaterial::Menu);
    background.setState(NSVisualEffectState::Active);
    background.setMaskImage(Some(&rounded_mask(CORNER_RADIUS)));
    background.addSubview(&scroll);
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        scroll
            .topAnchor()
            .constraintEqualToAnchor_constant(&background.topAnchor(), MARGIN),
        scroll
            .bottomAnchor()
            .constraintEqualToAnchor_constant(&background.bottomAnchor(), -MARGIN),
        scroll
            .leadingAnchor()
            .constraintEqualToAnchor(&background.leadingAnchor()),
        scroll
            .trailingAnchor()
            .constraintEqualToAnchor(&background.trailingAnchor()),
    ]));
    panel.setContentView(Some(&background));
    panel
}

fn cell(mtm: MainThreadMarker, text: &str) -> Retained<NSTableCellView> {
    let words = label(mtm, text);
    words.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    words.setTranslatesAutoresizingMaskIntoConstraints(false);
    let cell = NSTableCellView::new(mtm);
    cell.addSubview(&words);
    // SAFETY: the cell holds the label strongly as its subview.
    unsafe { cell.setTextField(Some(&words)) };
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        words
            .leadingAnchor()
            .constraintEqualToAnchor_constant(&cell.leadingAnchor(), INDENT),
        words
            .trailingAnchor()
            .constraintLessThanOrEqualToAnchor_constant(&cell.trailingAnchor(), -INDENT),
        words
            .centerYAnchor()
            .constraintEqualToAnchor(&cell.centerYAnchor()),
    ]));
    cell
}
