//! The dictation pop-up's menu of microphones.

use std::cell::Cell;
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2_app_kit::NSView;

use super::components::picker::Picker;
use crate::microphones::{Device, Devices, MenuEvent};

/// Longer names are cut, so that the status beside the menu keeps its room.
const MAX_WIDTH: f64 = 220.0;

/// Hidden until the microphones are known, and while it is not wanted.
pub(super) struct MicrophoneMenu {
    picker: Picker<Option<Device>>,
    is_known: Cell<bool>,
    is_wanted: Cell<bool>,
}

impl MicrophoneMenu {
    pub(super) fn new(mtm: MainThreadMarker, on_event: impl Fn(MenuEvent) + 'static) -> Self {
        let on_event = Rc::new(on_event);
        let on_choice = Rc::clone(&on_event);
        let picker = Picker::new(mtm, "Microphone", move |device| {
            on_choice(MenuEvent::Chosen(device));
        })
        .small()
        .first_apart()
        .at_most(MAX_WIDTH)
        .on_open(mtm, move || on_event(MenuEvent::Opened));
        picker.view().setHidden(true);
        Self {
            picker,
            is_known: Cell::new(false),
            is_wanted: Cell::new(true),
        }
    }

    /// Offers these microphones and shows the one in use.
    pub(super) fn set(&self, devices: &Devices, chosen: Option<&Device>) {
        let choices = devices.choices().into_iter();
        self.picker.offer(
            choices
                .map(|choice| (choice.title, choice.device))
                .collect(),
        );
        self.picker.select(Some(devices.selected(chosen)));
        self.is_known.set(true);
        self.show();
    }

    /// Shows the menu only if it is of use now.
    pub(super) fn set_wanted(&self, is_wanted: bool) {
        self.is_wanted.set(is_wanted);
        self.show();
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSView {
        self.picker.view()
    }

    fn show(&self) {
        let is_shown = self.is_known.get() && self.is_wanted.get();
        self.view().setHidden(!is_shown);
    }
}
