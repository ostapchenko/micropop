//! A menu that shows which of several values is chosen.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSPopUpButton;
use objc2_foundation::{NSRect, NSString};

use super::controls::Target;
use super::name;

/// Each value with its title.
type Items<T> = Vec<(String, T)>;

/// The menu. It offers nothing until [`set`](Self::set).
pub(super) struct Picker<T> {
    view: Retained<NSPopUpButton>,
    items: Rc<RefCell<Items<T>>>,
    _target: Retained<Target>,
}

impl<T: Clone + PartialEq + 'static> Picker<T> {
    /// A menu that `VoiceOver` calls `label` and that passes on what is chosen.
    pub(super) fn new(mtm: MainThreadMarker, label: &str, on_choice: impl Fn(T) + 'static) -> Self {
        let view =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        name(&view, label);
        let items = Rc::new(RefCell::new(Items::new()));
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let (view, items) = (view.clone(), Rc::clone(&items));
            move || {
                let place = usize::try_from(view.indexOfSelectedItem()).ok();
                let chosen = place.and_then(|place| {
                    items
                        .borrow()
                        .get(place)
                        .map(|(_, value): &(_, T)| value.clone())
                });
                if let Some(value) = chosen {
                    on_choice(value);
                }
            }
        });
        Self {
            view,
            items,
            _target: target,
        }
    }

    /// Offers these values and shows the chosen one.
    pub(super) fn set(&self, items: Items<T>, chosen: &T) {
        let place = items.iter().position(|(_, value)| value == chosen);
        // An open menu is left alone unless something changed.
        if *self.items.borrow() != items {
            self.view.removeAllItems();
            for (title, _) in &items {
                self.view.addItemWithTitle(&NSString::from_str(title));
            }
            self.items.replace(items);
        }
        let place = place.and_then(|place| isize::try_from(place).ok());
        self.view.selectItemAtIndex(place.unwrap_or(-1));
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSPopUpButton {
        &self.view
    }
}
