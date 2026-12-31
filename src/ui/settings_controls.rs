//! Controls that send a Settings action when used.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSButton, NSCellImagePosition, NSControlStateValueOff, NSControlStateValueOn, NSPopUpButton,
};
use objc2_foundation::{NSRect, NSString, ns_string};

use super::controls::Target;
use super::symbol;
use crate::settings_model::Action;

/// Where the actions go.
pub(super) type Send = Rc<dyn Fn(Action)>;

/// A button whose title and action can change; without an action it is hidden.
pub(super) struct ActionButton {
    view: Retained<NSButton>,
    action: Rc<RefCell<Option<Action>>>,
    _target: Retained<Target>,
}

impl ActionButton {
    fn new(mtm: MainThreadMarker, view: Retained<NSButton>, send: &Send) -> Self {
        let action = Rc::new(RefCell::new(None));
        let target = Target::of(mtm, &view, {
            let (action, send) = (Rc::clone(&action), Rc::clone(send));
            move || {
                let action: Option<Action> = action.borrow().clone();
                if let Some(action) = action {
                    send(action);
                }
            }
        });
        view.setHidden(true);
        Self {
            view,
            action,
            _target: target,
        }
    }

    /// An ordinary button.
    pub(super) fn push(mtm: MainThreadMarker, send: &Send) -> Self {
        // SAFETY: there is no target or action yet, so nothing is required of them.
        let view =
            unsafe { NSButton::buttonWithTitle_target_action(ns_string!(""), None, None, mtm) };
        Self::new(mtm, view, send)
    }

    /// One of several exclusive choices.
    pub(super) fn radio(mtm: MainThreadMarker, send: &Send) -> Self {
        // SAFETY: as above.
        let view = unsafe {
            NSButton::radioButtonWithTitle_target_action(ns_string!(""), None, None, mtm)
        };
        Self::new(mtm, view, send)
    }

    /// Something picked, with a cross.
    pub(super) fn removable(mtm: MainThreadMarker, send: &Send) -> Self {
        let button = Self::push(mtm, send);
        button.view.setImage(symbol("xmark", "Remove").as_deref());
        button
            .view
            .setImagePosition(NSCellImagePosition::ImageTrailing);
        button
    }

    /// Shows this title and does this action, or hides the button.
    pub(super) fn set(&self, choice: Option<(&str, Action)>) {
        self.view.setHidden(choice.is_none());
        if let Some((title, _)) = &choice {
            self.view.setTitle(&NSString::from_str(title));
        }
        self.action.replace(choice.map(|(_, action)| action));
    }

    /// Shows whether this is the chosen one of several.
    pub(super) fn set_on(&self, on: bool) {
        self.view.setState(if on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSButton {
        &self.view
    }
}

/// Titles, each with what choosing it does.
type Items = Vec<(&'static str, Action)>;

/// A menu of actions. Typing the start of a title finds it, as in every macOS menu.
pub(super) struct PopUp {
    view: Retained<NSPopUpButton>,
    items: Rc<RefCell<Items>>,
    /// How many entries come before the items.
    offset: usize,
    _target: Retained<Target>,
}

impl PopUp {
    /// A menu that shows what is chosen.
    pub(super) fn choice(mtm: MainThreadMarker, send: &Send) -> Self {
        Self::new(mtm, None, send)
    }

    /// A menu that always shows `title`.
    pub(super) fn titled(mtm: MainThreadMarker, title: &str, send: &Send) -> Self {
        Self::new(mtm, Some(title), send)
    }

    fn new(mtm: MainThreadMarker, title: Option<&str>, send: &Send) -> Self {
        let view = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            NSRect::ZERO,
            title.is_some(),
        );
        if let Some(title) = title {
            // A pull-down menu shows its first entry as the title.
            view.addItemWithTitle(&NSString::from_str(title));
        }
        let offset = usize::from(title.is_some());
        let items = Rc::<RefCell<Items>>::default();
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let (view, items, send) = (view.clone(), Rc::clone(&items), Rc::clone(send));
            move || {
                let index = usize::try_from(view.indexOfSelectedItem()).ok();
                let action = index
                    .and_then(|index| index.checked_sub(offset))
                    .and_then(|index| items.borrow().get(index).map(|(_, action)| action.clone()));
                if let Some(action) = action {
                    send(action);
                }
            }
        });
        Self {
            view,
            items,
            offset,
            _target: target,
        }
    }

    /// Offers these items.
    pub(super) fn set(&self, items: Items) {
        // An open menu is left alone unless something changed.
        if *self.items.borrow() == items {
            return;
        }
        while let Ok(last) = usize::try_from(self.view.numberOfItems() - 1)
            && last >= self.offset
        {
            self.view.removeItemAtIndex(self.view.numberOfItems() - 1);
        }
        for (title, _) in &items {
            self.view.addItemWithTitle(&NSString::from_str(title));
        }
        self.items.replace(items);
    }

    /// Shows the item at this place as chosen, or none.
    pub(super) fn select(&self, index: Option<usize>) {
        let index = index.and_then(|index| isize::try_from(index).ok());
        self.view.selectItemAtIndex(index.unwrap_or(-1));
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSPopUpButton {
        &self.view
    }
}
