//! The pop-up's menu of microphones.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSControlSize, NSFont, NSLayoutConstraintOrientation, NSLineBreakMode,
    NSMenuItem, NSPopUpButton, NSPopUpButtonWillPopUpNotification,
};
use objc2_foundation::{NSRect, NSString, ns_string};

use super::controls::Target;
use crate::microphones::{Choice, Device, Devices, MenuEvent};

/// Longer names are cut, so that the status beside the menu keeps its room.
const MAX_WIDTH: f64 = 220.0;

/// Below that of every other text in the row.
const SHRINKS: f32 = 490.0;

/// Hidden until the microphones are known.
pub(super) struct MicrophoneMenu {
    view: Retained<NSPopUpButton>,
    choices: Rc<RefCell<Vec<Choice>>>,
    _targets: [Retained<Target>; 2],
}

impl MicrophoneMenu {
    pub(super) fn new(mtm: MainThreadMarker, on_event: impl Fn(MenuEvent) + 'static) -> Self {
        let view =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        view.setControlSize(NSControlSize::Small);
        view.setFont(Some(&NSFont::systemFontOfSize(
            NSFont::smallSystemFontSize(),
        )));
        view.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        view.setAccessibilityLabel(Some(ns_string!("Microphone")));
        view.setHidden(true);
        // Gives way before the status beside it does.
        view.setContentCompressionResistancePriority_forOrientation(
            SHRINKS,
            NSLayoutConstraintOrientation::Horizontal,
        );
        view.widthAnchor()
            .constraintLessThanOrEqualToConstant(MAX_WIDTH)
            .setActive(true);

        let on_event = Rc::new(on_event);
        let choices = Rc::<RefCell<Vec<Choice>>>::default();
        let chosen = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let (view, choices, on_event) =
                (view.clone(), Rc::clone(&choices), Rc::clone(&on_event));
            move || {
                let choice = view
                    .selectedItem()
                    .and_then(|item| usize::try_from(item.tag()).ok())
                    .and_then(|index| choices.borrow().get(index).cloned());
                if let Some(choice) = choice {
                    on_event(MenuEvent::Chosen(choice.device));
                }
            }
        });
        // SAFETY: the constant is an immutable string that AppKit provides.
        let will_open = unsafe { NSPopUpButtonWillPopUpNotification };
        let opened = Target::of_notification(mtm, will_open, &view, move || {
            on_event(MenuEvent::Opened);
        });
        Self {
            view,
            choices,
            _targets: [chosen, opened],
        }
    }

    /// Offers these microphones and shows the one in use.
    pub(super) fn set(&self, devices: &Devices, chosen: Option<&Device>) {
        let choices = devices.choices();
        // An open menu is left alone unless something changed.
        if *self.choices.borrow() != choices {
            self.fill(&choices);
            self.choices.replace(choices);
        }
        let selected = isize::try_from(devices.selected(chosen)).unwrap_or(0);
        self.view.selectItemWithTag(selected);
        self.view.setHidden(false);
    }

    fn fill(&self, choices: &[Choice]) {
        let mtm = self.view.mtm();
        let Some(menu) = self.view.menu() else { return };
        menu.removeAllItems();
        for (tag, choice) in (0..).zip(choices) {
            // Added to the menu itself: the button would drop an equal name.
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(&choice.title));
            item.setTag(tag);
            menu.addItem(&item);
            if choice.device.is_none() && choices.len() > 1 {
                let separator = NSMenuItem::separatorItem(mtm);
                separator.setTag(-1);
                menu.addItem(&separator);
            }
        }
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSPopUpButton {
        &self.view
    }
}
