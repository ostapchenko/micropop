//! Things that were picked, each of which a click takes away, with a menu to add more.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSLayoutAttribute, NSStackView, NSView};

use super::button::{Button, Face};
use super::card::{CARD_WIDTH, entry};
use super::label::Label;
use super::layout::{GAP, column, line, set_width};
use super::name;
use super::picker::Picker;

/// The room for the chips. The menu is to the right of it.
const ROOM: f64 = CARD_WIDTH - 150.0;

/// Each value with its title.
type Items<T> = Vec<(String, T)>;

/// The chips and the menu, for a row of a card.
pub(in crate::ui) struct Chips<T> {
    mtm: MainThreadMarker,
    view: Retained<NSStackView>,
    lines: Retained<NSStackView>,
    /// In place of the chips while there are none.
    empty: Label,
    count: Label,
    add: Picker<T>,
    buttons: RefCell<Vec<Button>>,
    shown: RefCell<Items<T>>,
    can_remove: Cell<bool>,
    on_remove: Rc<dyn Fn(T)>,
}

impl<T: Clone + PartialEq + 'static> Chips<T> {
    /// Chips with a menu that `VoiceOver` calls `label`. Both pass on the value that was clicked.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        label: &str,
        on_add: impl Fn(T) + 'static,
        on_remove: impl Fn(T) + 'static,
    ) -> Self {
        let lines = column(mtm, &[]);
        lines.setSpacing(6.0);
        let empty = Label::note(mtm, "");
        set_width(empty.view(), ROOM);
        let left = column(mtm, &[&lines, empty.view()]);
        let count = Label::small(mtm);
        let add = Picker::adding(mtm, label, "Add", on_add);
        let right = line(mtm, &[count.view(), add.view()]);
        let view = entry(mtm, &left, &[&right]);
        // The menu stays where it is while lines of chips are added.
        view.setAlignment(NSLayoutAttribute::Top);
        Self {
            mtm,
            view,
            lines,
            empty,
            count,
            add,
            buttons: RefCell::default(),
            shown: RefCell::default(),
            can_remove: Cell::new(true),
            on_remove: Rc::new(on_remove),
        }
    }

    /// Shows what is picked, or these words if nothing is, and whether it can be taken away.
    pub(in crate::ui) fn set(&self, picked: Items<T>, can_remove: bool, empty: &str) {
        self.empty.set(empty);
        self.empty.view().setHidden(!picked.is_empty());
        self.lines.setHidden(picked.is_empty());
        // The same chips stay, so that a click keeps the focus.
        if *self.shown.borrow() != picked {
            self.fill(&picked);
            self.shown.replace(picked);
        }
        self.can_remove.set(can_remove);
        for chip in &*self.buttons.borrow() {
            chip.view().setEnabled(can_remove);
        }
    }

    /// Offers these to add, and says how many of how many are picked.
    pub(in crate::ui) fn offer(&self, more: Items<T>, can_add: bool, most: usize) {
        let count = self.shown.borrow().len();
        self.count.set(&format!("{count} of {most}"));
        self.add
            .view()
            .setEnabled(can_add && count < most && !more.is_empty());
        self.add.offer(more);
    }

    fn fill(&self, picked: &[(String, T)]) {
        for old in self.lines.arrangedSubviews() {
            old.removeFromSuperview();
        }
        let chips: Vec<_> = picked
            .iter()
            .map(|(title, value)| {
                let (on_remove, value) = (Rc::clone(&self.on_remove), value.clone());
                let chip = Button::new(self.mtm, move || on_remove(value.clone()))
                    .icon_last()
                    .with(Face::new(title, "xmark"));
                name(chip.view(), &format!("Remove {title}"));
                chip
            })
            .collect();
        let widths: Vec<_> = chips
            .iter()
            .map(|chip| chip.view().fittingSize().width)
            .collect();
        let mut left = &chips[..];
        for count in in_lines(&widths, ROOM) {
            let (now, later) = left.split_at(count);
            let views: Vec<&NSView> = now.iter().map(|chip| &***chip.view()).collect();
            self.lines.addArrangedSubview(&line(self.mtm, &views));
            left = later;
        }
        self.buttons.replace(chips);
    }

    /// The view to put in a row of a card.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}

/// How many views of these widths go in each line. Even the widest gets a line.
fn in_lines(widths: &[f64], room: f64) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut end = f64::MAX;
    for width in widths {
        end += GAP + width;
        if end > room {
            lines.push(0);
            end = *width;
        }
        if let Some(count) = lines.last_mut() {
            *count += 1;
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_go_on_in_the_next_line_when_one_is_full() {
        assert_eq!(in_lines(&[], 100.0), [] as [usize; 0]);
        assert_eq!(
            in_lines(&[46.0, 46.0], 100.0),
            [2],
            "with the space between"
        );
        assert_eq!(in_lines(&[46.0, 47.0, 20.0], 100.0), [1, 2]);
        assert_eq!(in_lines(&[300.0, 20.0], 100.0), [1, 1]);
    }
}
