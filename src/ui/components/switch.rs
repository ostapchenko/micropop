//! A switch with its title.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSStackView, NSSwitch};

use super::card::entry;
use super::label::Label;
use super::name;
use super::target::Target;

/// A switch that says when the owner turns it.
pub(in crate::ui) struct Switch {
    title: &'static str,
    view: Retained<NSSwitch>,
    _target: Retained<Target>,
}

impl Switch {
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        title: &'static str,
        on_turn: impl Fn(bool) + 'static,
    ) -> Self {
        let view = NSSwitch::new(mtm);
        name(&view, title);
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let view = view.clone();
            move || on_turn(view.state() == NSControlStateValueOn)
        });
        Self {
            title,
            view,
            _target: target,
        }
    }

    /// The switch with its title, for a card.
    pub(in crate::ui) fn entry(&self, mtm: MainThreadMarker) -> Retained<NSStackView> {
        entry(mtm, Label::new(mtm, self.title).view(), &[&self.view])
    }

    pub(in crate::ui) fn set(&self, on: bool, enabled: bool) {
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
