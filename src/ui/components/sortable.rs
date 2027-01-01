//! A list whose rows can be dragged into another order.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityCustomAction, NSAnimatablePropertyContainer, NSBox, NSButton,
    NSColor, NSCursor, NSEvent, NSLayoutConstraint, NSView,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSPoint, NSRect, NSSize, ns_string};

use super::card::{PADDING, PAGE_WIDTH};
use super::color::{Ink, by_theme};
use super::icon::Icon;
use super::layout::{TopDown, fill, rounded, separator, set_height, set_width};
use super::motion::is_reduced;
use super::name;

/// The width of the symbol that says that a row can be dragged, and the space after it.
const HANDLE: f64 = 16.0;
const HANDLE_GAP: f64 = 8.0;
/// Around the row that is being dragged.
const LIFTED_MARGIN: f64 = 3.0;
const LIFTED_RADIUS: f64 = 8.0;

/// The width of what is in a row.
pub(in crate::ui) const ROW_WIDTH: f64 = PAGE_WIDTH - 2.0 * PADDING - HANDLE - HANDLE_GAP;

/// The list. It only says where a row was dropped; the next [`settle`](Self::settle) shows what
/// came of it.
pub(in crate::ui) struct SortableList {
    view: Retained<TopDown>,
    height: Retained<NSLayoutConstraint>,
    list: Rc<List>,
}

struct List {
    /// Every row is as high, so that a place is easy to tell from a position.
    row_height: f64,
    rows: RefCell<Vec<Row>>,
    drag: Cell<Option<Drag>>,
    enabled: Cell<bool>,
    on_move: Box<dyn Fn(usize, usize)>,
}

struct Row {
    view: Retained<RowView>,
    handle: Icon,
    /// The background while the row is dragged.
    lifted: Retained<NSBox>,
    separator: Retained<NSBox>,
    top: Retained<NSLayoutConstraint>,
}

#[derive(Clone, Copy)]
struct Drag {
    /// The place the row came from.
    from: usize,
    /// The place it would have if it was dropped now.
    to: usize,
    /// Where the mouse went down, from the top of the list.
    start: f64,
}

define_class!(
    // SAFETY: NSView's subclassing rules are kept: the overrides only handle the mouse, and
    // `hitTest:` returns this view or one in it. RowView does not implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Weak<List>]
    struct RowView;

    impl RowView {
        // Everything but a button is there to drag the row.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: the superclass implements this method with this signature.
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            let this: &NSView = self;
            hit.map(|hit| match hit.downcast::<NSButton>() {
                Ok(button) => Retained::into_super(Retained::into_super(button)),
                Err(_) => this.retain(),
            })
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            let handle = NSSize::new(PADDING + HANDLE + HANDLE_GAP, self.bounds().size.height);
            if self.ivars().upgrade().is_some_and(|list| list.can_move()) {
                self.addCursorRect_cursor(
                    NSRect::new(NSPoint::ZERO, handle),
                    &NSCursor::openHandCursor(),
                );
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(list) = self.ivars().upgrade() {
                list.lift(self, self.mouse(event));
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if let Some(list) = self.ivars().upgrade() {
                self.autoscroll(event);
                list.drag_to(self.mouse(event));
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            if let Some(list) = self.ivars().upgrade() {
                list.drop_row();
            }
        }
    }
);

impl RowView {
    fn new(mtm: MainThreadMarker, list: Weak<List>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(list);
        // SAFETY: NSView's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }

    /// How far the mouse is from the top of the list.
    fn mouse(&self, event: &NSEvent) -> f64 {
        // SAFETY: the view is in its list, which is alive while it gets events.
        let list = unsafe { self.superview() };
        list.map_or(0.0, |list| {
            list.convertPoint_fromView(event.locationInWindow(), None).y
        })
    }
}

impl SortableList {
    /// An empty list with rows of this height. `on_move` takes the place a row had, and the one it was dropped at.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        row_height: f64,
        on_move: impl Fn(usize, usize) + 'static,
    ) -> Self {
        let view = TopDown::new(mtm);
        set_width(&view, PAGE_WIDTH);
        let height = view.heightAnchor().constraintEqualToConstant(0.0);
        height.setActive(true);
        Self {
            view,
            height,
            list: Rc::new(List {
                row_height,
                rows: RefCell::default(),
                drag: Cell::new(None),
                enabled: Cell::new(true),
                on_move: Box::new(on_move),
            }),
        }
    }

    /// Adds a row with this in it, which is [`ROW_WIDTH`] wide, at the end.
    pub(in crate::ui) fn push(&self, mtm: MainThreadMarker, content: &NSView) {
        self.list.drag.set(None);
        let view = RowView::new(mtm, Rc::downgrade(&self.list));
        view.setWantsLayer(true);
        // Nothing under it shows through.
        let [light, dark] = [1.0, 0.25].map(|white| NSColor::colorWithWhite_alpha(white, 1.0));
        let lifted = rounded(mtm, LIFTED_RADIUS, &by_theme(light, dark));
        lifted.setBorderWidth(1.0);
        lifted.setBorderColor(&NSColor::separatorColor());
        lifted.setHidden(true);
        fill(&view, &lifted, LIFTED_MARGIN, LIFTED_MARGIN);
        let handle = Icon::new(mtm, Ink::Faint);
        handle.set("line.3.horizontal", "");
        set_width(handle.view(), HANDLE);
        let separator = separator(mtm);
        for part in [handle.view(), content, &separator] {
            part.setTranslatesAutoresizingMaskIntoConstraints(false);
            view.addSubview(part);
        }
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        self.view.addSubview(&view);
        set_height(&view, self.list.row_height);
        let top = view
            .topAnchor()
            .constraintEqualToAnchor(&self.view.topAnchor());
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            top.clone(),
            view.leadingAnchor()
                .constraintEqualToAnchor(&self.view.leadingAnchor()),
            view.trailingAnchor()
                .constraintEqualToAnchor(&self.view.trailingAnchor()),
            handle
                .view()
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&view.leadingAnchor(), PADDING),
            handle
                .view()
                .centerYAnchor()
                .constraintEqualToAnchor(&view.centerYAnchor()),
            content
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&view.trailingAnchor(), -PADDING),
            content
                .centerYAnchor()
                .constraintEqualToAnchor(&view.centerYAnchor()),
            separator
                .topAnchor()
                .constraintEqualToAnchor(&view.topAnchor()),
            separator
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&view.leadingAnchor(), PADDING),
            separator
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&view.trailingAnchor(), -PADDING),
        ]));
        self.offer_moves(&view, handle.view());
        self.list.rows.borrow_mut().push(Row {
            view,
            handle,
            lifted,
            separator,
            top,
        });
        self.resize();
    }

    /// Lets `VoiceOver` move a row, as it can't drag.
    fn offer_moves(&self, view: &RowView, handle: &NSView) {
        let action = |name, step: fn(usize) -> Option<usize>| {
            let (list, view) = (Rc::downgrade(&self.list), objc2::rc::Weak::from(view));
            let act = RcBlock::new(move || {
                let moved = list.upgrade().zip(view.load()).is_some_and(|(list, view)| {
                    list.place_of(&view)
                        .is_some_and(|from| list.step(from, step(from)))
                });
                Bool::new(moved)
            });
            NSAccessibilityCustomAction::initWithName_handler(
                NSAccessibilityCustomAction::alloc(),
                name,
                Some(&act),
            )
        };
        let moves = [
            action(ns_string!("Move Up"), |place| place.checked_sub(1)),
            action(ns_string!("Move Down"), |place| place.checked_add(1)),
        ];
        handle.setAccessibilityElement(true);
        handle.setAccessibilityCustomActions(Some(&NSArray::from_retained_slice(&moves)));
    }

    /// Takes the last row away.
    pub(in crate::ui) fn pop(&self) {
        self.list.drag.set(None);
        if let Some(row) = self.list.rows.borrow_mut().pop() {
            row.view.removeFromSuperview();
        }
        self.resize();
    }

    fn resize(&self) {
        self.height.setConstant(self.list.top_of(self.list.len()));
    }

    /// Has `VoiceOver` say what is in the row at this place.
    pub(in crate::ui) fn name_row(&self, place: usize, title: &str) {
        if let Some(row) = self.list.rows.borrow().get(place) {
            name(row.handle.view(), &format!("Reorder {title}"));
        }
    }

    /// Puts every row back at its place, now that they show the new order. A row that is being
    /// dragged stays with the mouse.
    pub(in crate::ui) fn settle(&self, enabled: bool) {
        self.list.enabled.set(enabled);
        if self.list.drag.get().is_none() {
            self.list.arrange(None);
        }
        let can_move = self.list.can_move();
        for row in &*self.list.rows.borrow() {
            // Alone or locked, a row can't go anywhere.
            row.handle.view().setHidden(!can_move);
        }
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}

impl List {
    fn len(&self) -> usize {
        self.rows.borrow().len()
    }

    /// How far from the top of the list a place is.
    fn top_of(&self, place: usize) -> f64 {
        rows_above(place) * self.row_height
    }

    fn can_move(&self) -> bool {
        self.enabled.get() && self.len() > 1
    }

    fn place_of(&self, view: &RowView) -> Option<usize> {
        let rows = self.rows.borrow();
        rows.iter().position(|row| row.view.isEqual(Some(view)))
    }

    fn lift(&self, view: &RowView, mouse: f64) {
        if let Some(from) = self.place_of(view).filter(|_| self.can_move()) {
            self.drag.set(Some(Drag {
                from,
                to: from,
                start: mouse,
            }));
        }
    }

    fn drag_to(&self, mouse: f64) {
        let Some(drag) = self.drag.get() else { return };
        let last = self.top_of(self.len().saturating_sub(1));
        let top = (self.top_of(drag.from) + mouse - drag.start).clamp(0.0, last);
        let drag = Drag {
            to: nearest(top / self.row_height, self.len()),
            ..drag
        };
        self.drag.set(Some(drag));
        NSCursor::closedHandCursor().set();
        self.arrange(Some((drag, top)));
    }

    fn drop_row(&self) {
        let Some(drag) = self.drag.take() else { return };
        if self.step(drag.from, Some(drag.to)) {
            // The rows stay as they look until what they show follows.
            self.arrange(Some((drag, self.top_of(drag.to))));
        } else {
            self.arrange(None);
        }
        NSCursor::openHandCursor().set();
    }

    /// Reports that a row goes to another place, if there is one.
    fn step(&self, from: usize, to: Option<usize>) -> bool {
        let to = to.filter(|&to| to != from && to < self.len() && self.can_move());
        if let Some(to) = to {
            (self.on_move)(from, to);
        }
        to.is_some()
    }

    /// Puts the rows at their places, or the dragged one this far down and the others around it.
    fn arrange(&self, dragged: Option<(Drag, f64)>) {
        for (place, row) in self.rows.borrow().iter().enumerate() {
            let held = dragged.filter(|(drag, _)| drag.from == place);
            let shown = dragged.map_or(place, |(drag, _)| shown_at(place, drag.from, drag.to));
            row.lifted.setHidden(held.is_none());
            row.separator.setHidden(shown == 0 || held.is_some());
            if let Some(layer) = row.view.layer() {
                let height: f64 = if held.is_some() { 1.0 } else { 0.0 };
                // SAFETY: every layer has this method, which takes a number. Its bindings are
                // in a package that Micropop does not use directly.
                let () = unsafe { msg_send![&*layer, setZPosition: height] };
            }
            let top = held.map_or(self.top_of(shown), |(_, top)| top);
            if dragged.is_some() && held.is_none() && !is_reduced() {
                row.top.animator().setConstant(top);
            } else {
                row.top.setConstant(top);
            }
        }
    }
}

/// The place that is nearest to this many rows from the top.
fn nearest(rows: f64, count: usize) -> usize {
    let distance = |place: usize| (rows_above(place) - rows).abs();
    (0..count)
        .min_by(|one, other| distance(*one).total_cmp(&distance(*other)))
        .unwrap_or(0)
}

fn rows_above(place: usize) -> f64 {
    u32::try_from(place).map_or(f64::MAX, f64::from)
}

/// Where the row at `place` is seen while the one at `from` is held over `to`.
fn shown_at(place: usize, from: usize, to: usize) -> usize {
    if place == from {
        to
    } else if from < place && place <= to {
        place - 1
    } else if to <= place && place < from {
        place + 1
    } else {
        place
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_row_goes_to_the_place_it_covers_most() {
        for (rows, place) in [(0.0, 0), (0.4, 0), (0.6, 1), (1.4, 1), (2.0, 2), (9.0, 2)] {
            assert_eq!(nearest(rows, 3), place, "{rows}");
        }
    }

    #[test]
    fn the_others_make_room_for_a_dragged_row() {
        let shown = |from, to| [0, 1, 2, 3].map(|place| shown_at(place, from, to));
        assert_eq!(shown(0, 2), [2, 0, 1, 3]);
        assert_eq!(shown(3, 1), [0, 2, 3, 1]);
        assert_eq!(shown(1, 1), [0, 1, 2, 3]);
    }
}
