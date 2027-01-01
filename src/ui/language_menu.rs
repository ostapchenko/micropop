//! The pop-up's menu of languages.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAccessibility, NSControlSize, NSFont, NSPopUpButton};
use objc2_foundation::{NSRect, NSString, ns_string};

use super::controls::Target;
use crate::services::{Choice, Switcher};

/// Hidden unless there is something to switch between.
pub(super) struct LanguageMenu {
    view: Retained<NSPopUpButton>,
    choices: Rc<RefCell<Vec<Choice>>>,
    _target: Retained<Target>,
}

impl LanguageMenu {
    /// A menu that passes on the value of the chosen language.
    pub(super) fn new(mtm: MainThreadMarker, on_choice: impl Fn(&'static str) + 'static) -> Self {
        let view =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        view.setControlSize(NSControlSize::Small);
        view.setFont(Some(&NSFont::systemFontOfSize(
            NSFont::smallSystemFontSize(),
        )));
        view.setAccessibilityLabel(Some(ns_string!("Language")));
        view.setHidden(true);
        let choices = Rc::<RefCell<Vec<Choice>>>::default();
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let (view, choices) = (view.clone(), Rc::clone(&choices));
            move || {
                let place = usize::try_from(view.indexOfSelectedItem()).ok();
                let choice = place.and_then(|place| choices.borrow().get(place).copied());
                if let Some(choice) = choice {
                    on_choice(choice.value);
                }
            }
        });
        Self {
            view,
            choices,
            _target: target,
        }
    }

    /// Offers these languages and shows the one in use, or hides the menu.
    pub(super) fn set(&self, languages: Option<&Switcher>) {
        self.view.setHidden(languages.is_none());
        let Some(languages) = languages else { return };
        // An open menu is left alone unless something changed.
        if *self.choices.borrow() != languages.choices {
            self.view.removeAllItems();
            for choice in &languages.choices {
                self.view
                    .addItemWithTitle(&NSString::from_str(choice.label));
            }
            self.choices.replace(languages.choices.clone());
        }
        let place = languages
            .choices
            .iter()
            .position(|choice| *choice == languages.active);
        if let Some(place) = place.and_then(|place| isize::try_from(place).ok()) {
            self.view.selectItemAtIndex(place);
        }
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSPopUpButton {
        &self.view
    }
}
