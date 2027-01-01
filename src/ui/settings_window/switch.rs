//! A switch with its title.

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSStackView, NSSwitch};

use super::form::{entry, label};
use crate::settings_model::Action;
use crate::ui::controls::Target;
use crate::ui::name;
use crate::ui::settings_controls::Send;

/// A switch that sends an action when the owner turns it.
pub(super) struct Switch {
    title: &'static str,
    view: Retained<NSSwitch>,
    _target: Retained<Target>,
}

impl Switch {
    pub(super) fn new(
        mtm: MainThreadMarker,
        send: &Send,
        title: &'static str,
        action: fn(bool) -> Action,
    ) -> Self {
        let view = NSSwitch::new(mtm);
        name(&view, title);
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let (view, send) = (view.clone(), Rc::clone(send));
            move || send(action(view.state() == NSControlStateValueOn))
        });
        Self {
            title,
            view,
            _target: target,
        }
    }

    /// The switch with its title, for a card.
    pub(super) fn entry(&self, mtm: MainThreadMarker) -> Retained<NSStackView> {
        entry(mtm, &label(mtm, self.title), &[&self.view])
    }

    pub(super) fn set(&self, on: bool, enabled: bool) {
        let state = if on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        };
        // Setting it again would cut its movement short.
        if self.view.state() != state {
            self.view.setState(state);
        }
        self.view.setEnabled(enabled);
    }
}
