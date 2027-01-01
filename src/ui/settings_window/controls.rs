//! Controls that send a Settings action when used.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2_app_kit::NSButton;

use crate::settings_model::Action;
use crate::ui::components::button::{Button, Face};
use crate::ui::components::picker::Picker;
use crate::ui::components::switch::Switch;

/// Where the actions go.
pub(super) type Send = Rc<dyn Fn(Action)>;

/// A button whose look and action can change; without an action it is hidden.
pub(super) struct ActionButton {
    button: Button,
    action: Rc<RefCell<Option<Action>>>,
}

impl ActionButton {
    /// A hidden button.
    pub(super) fn push(mtm: MainThreadMarker, send: &Send) -> Self {
        let action = Rc::<RefCell<Option<Action>>>::default();
        let button = Button::new(mtm, {
            let (action, send) = (Rc::clone(&action), Rc::clone(send));
            move || {
                let action = action.borrow().clone();
                if let Some(action) = action {
                    send(action);
                }
            }
        });
        button.view().setHidden(true);
        Self { button, action }
    }

    /// Looks like this and does this action, or hides the button.
    pub(super) fn set(&self, choice: Option<(Face<'_>, Action)>) {
        self.button.view().setHidden(choice.is_none());
        if let Some((face, _)) = &choice {
            self.button.set(*face);
        }
        self.action.replace(choice.map(|(_, action)| action));
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSButton {
        self.button.view()
    }
}

/// A menu of actions that shows what is chosen, and that `VoiceOver` calls `label`.
pub(super) fn menu(mtm: MainThreadMarker, send: &Send, label: &str) -> Picker<Action> {
    let send = Rc::clone(send);
    Picker::new(mtm, label, move |action| send(action))
}

/// A switch that sends an action when the owner turns it.
pub(super) fn switch(
    mtm: MainThreadMarker,
    send: &Send,
    title: &'static str,
    action: fn(bool) -> Action,
) -> Switch {
    let send = Rc::clone(send);
    Switch::new(mtm, title, move |on| send(action(on)))
}
