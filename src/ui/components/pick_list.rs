//! Things that were picked, in an order that can be changed by dragging, with a menu to add more.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSLayoutConstraintOrientation, NSStackView, NSView};

use super::button::IconButton;
use super::color::Ink;
use super::label::Label;
use super::layout::{add_trailing, line, set_width};
use super::picker::Picker;
use super::sortable::{ROW_WIDTH, SortableList};
use super::tip::Side;

const ROW_HEIGHT: f64 = 36.0;
/// The size of the symbol that takes something away, and the room around it.
const SYMBOL: f64 = 11.0;
const SYMBOL_SIDE: f64 = 24.0;

/// What the owner did with the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Picked<T> {
    /// Added this at the end.
    Added(T),
    /// Took this away.
    Removed(T),
    /// Dropped this at another place.
    Moved(T, usize),
}

/// Each value with its title.
type Items<T> = Vec<(String, T)>;

/// The list, and apart from it the menu with the count.
pub(in crate::ui) struct PickList<T> {
    mtm: MainThreadMarker,
    list: SortableList,
    rows: Rc<RefCell<Vec<PickedRow<T>>>>,
    /// The count and the menu, to go beside a heading.
    head: Retained<NSStackView>,
    count: Label,
    add: Picker<T>,
    on_pick: Rc<dyn Fn(Picked<T>)>,
}

impl<T: Copy + PartialEq + 'static> PickList<T> {
    /// An empty list with a menu that `VoiceOver` calls `label`.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        label: &str,
        on_pick: impl Fn(Picked<T>) + 'static,
    ) -> Self {
        let on_pick: Rc<dyn Fn(Picked<T>)> = Rc::new(on_pick);
        let rows = Rc::new(RefCell::new(Vec::<PickedRow<T>>::new()));
        let list = SortableList::new(mtm, ROW_HEIGHT, {
            let (rows, on_pick) = (Rc::downgrade(&rows), Rc::clone(&on_pick));
            move |from, to| {
                let value = rows
                    .upgrade()
                    .and_then(|rows| rows.borrow().get(from).and_then(|row| row.value.get()));
                if let Some(value) = value {
                    on_pick(Picked::Moved(value, to));
                }
            }
        });
        let add = Picker::adding(mtm, label, "Add", {
            let on_pick = Rc::clone(&on_pick);
            move |value| on_pick(Picked::Added(value))
        });
        let count = Label::small(mtm);
        let head = line(mtm, &[count.view(), add.view()]);
        // Otherwise it would take the room before what is beside it.
        head.setHuggingPriority_forOrientation(750.0, NSLayoutConstraintOrientation::Horizontal);
        Self {
            mtm,
            list,
            rows,
            head,
            count,
            add,
            on_pick,
        }
    }

    /// Shows what is picked, whether that can be changed, and whether any of it can go.
    pub(in crate::ui) fn set(&self, picked: &Items<T>, can_change: bool, can_remove: bool) {
        let mut rows = self.rows.borrow_mut();
        while rows.len() > picked.len() {
            rows.pop();
            self.list.pop();
        }
        while rows.len() < picked.len() {
            let row = PickedRow::new(self.mtm, &self.on_pick);
            self.list.push(self.mtm, &row.view);
            rows.push(row);
        }
        for (place, (row, (title, value))) in rows.iter().zip(picked).enumerate() {
            row.render(title, *value, can_change && can_remove);
            self.list.name_row(place, title);
        }
        self.list.settle(can_change);
    }

    /// Offers these to add, and says how many of how many are picked.
    pub(in crate::ui) fn offer(&self, more: Items<T>, can_change: bool, most: usize) {
        let count = self.rows.borrow().len();
        self.count.set(&format!("{count} of {most}"));
        let has_room = count < most && !more.is_empty();
        self.add.view().setEnabled(can_change && has_room);
        self.add.offer(more);
    }

    /// The count and the menu.
    pub(in crate::ui) fn head(&self) -> &NSView {
        &self.head
    }

    /// The list, as wide as a card.
    pub(in crate::ui) fn view(&self) -> &NSView {
        self.list.view()
    }
}

/// One row of the list.
struct PickedRow<T> {
    view: Retained<NSStackView>,
    /// What is shown, which the button is about; `None` before the first render.
    value: Rc<Cell<Option<T>>>,
    title: Label,
    remove: IconButton,
}

impl<T: Copy + PartialEq + 'static> PickedRow<T> {
    fn new(mtm: MainThreadMarker, on_pick: &Rc<dyn Fn(Picked<T>)>) -> Self {
        let value = Rc::new(Cell::new(None));
        let remove = IconButton::new(mtm, Side::Above, {
            let (value, on_pick) = (Rc::clone(&value), Rc::clone(on_pick));
            move || {
                if let Some(value) = value.get() {
                    on_pick(Picked::Removed(value));
                }
            }
        })
        .sized(SYMBOL_SIDE, SYMBOL_SIDE, SYMBOL);
        let title = Label::new(mtm, "");
        let view = line(mtm, &[title.view()]);
        add_trailing(&view, &[remove.view()]);
        set_width(&view, ROW_WIDTH);
        Self {
            view,
            value,
            title,
            remove,
        }
    }

    fn render(&self, title: &str, value: T, can_remove: bool) {
        if self.value.replace(Some(value)) != Some(value) {
            self.remove.end_tip();
        }
        self.title.set(title);
        let ink = if can_remove { Ink::Plain } else { Ink::Faint };
        let label = format!("Remove {title}");
        self.remove.set("xmark", &label, "", ink);
        self.remove.view().setEnabled(can_remove);
    }
}
