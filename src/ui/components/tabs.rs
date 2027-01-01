//! A switch between the parts of a window.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSSegmentSwitchTracking, NSSegmentedControl, NSView};
use objc2_foundation::{NSArray, NSString};

use super::name;
use super::target::Target;

/// The tabs, each of which stands for a value.
pub(in crate::ui) struct Tabs<T: 'static> {
    view: Retained<NSSegmentedControl>,
    choices: &'static [(T, &'static str)],
    _target: Retained<Target>,
}

impl<T: Copy + PartialEq + 'static> Tabs<T> {
    /// Tabs that `VoiceOver` calls `label` and that pass on what is chosen.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        label: &str,
        choices: &'static [(T, &'static str)],
        on_choice: impl Fn(T) + 'static,
    ) -> Self {
        let titles: Vec<_> = choices
            .iter()
            .map(|(_, title)| NSString::from_str(title))
            .collect();
        // SAFETY: there is no target or action yet, so nothing is required of them.
        let view = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&titles),
                NSSegmentSwitchTracking::SelectOne,
                None,
                None,
                mtm,
            )
        };
        name(&view, label);
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let view = view.clone();
            move || {
                let place = usize::try_from(view.selectedSegment()).ok();
                if let Some((tab, _)) = place.and_then(|place| choices.get(place)) {
                    on_choice(*tab);
                }
            }
        });
        Self {
            view,
            choices,
            _target: target,
        }
    }

    /// Shows this tab as chosen.
    pub(in crate::ui) fn select(&self, tab: T) {
        let place = self.choices.iter().position(|(known, _)| *known == tab);
        if let Some(place) = place.and_then(|place| place.try_into().ok()) {
            self.view.setSelectedSegment(place);
        }
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}
