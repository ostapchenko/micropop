//! The dictation pop-up's menu of microphones.

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2_app_kit::NSView;

use super::components::picker::Picker;
use crate::microphones::{Device, Devices, MenuEvent};

/// Longer names are cut, so that the status beside the menu keeps its room.
const MAX_WIDTH: f64 = 220.0;

/// Hidden until the microphones are known.
pub(super) struct MicrophoneMenu(Picker<Option<Device>>);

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
        Self(picker)
    }

    /// Offers these microphones and shows the one in use.
    pub(super) fn set(&self, devices: &Devices, chosen: Option<&Device>) {
        let choices = devices.choices().into_iter();
        self.0.offer(
            choices
                .map(|choice| (choice.title, choice.device))
                .collect(),
        );
        self.0.select(Some(devices.selected(chosen)));
        self.view().setHidden(false);
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSView {
        self.0.view()
    }
}
