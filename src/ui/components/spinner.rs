//! The turning wheel that shows that something is loading.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSControlSize, NSProgressIndicator, NSProgressIndicatorStyle, NSView};

use super::name;

/// The wheel, seen only while it turns.
pub(in crate::ui) struct Spinner {
    view: Retained<NSProgressIndicator>,
}

impl Spinner {
    /// A wheel that `VoiceOver` calls `label`.
    pub(in crate::ui) fn new(mtm: MainThreadMarker, label: &str) -> Self {
        let view = NSProgressIndicator::new(mtm);
        view.setStyle(NSProgressIndicatorStyle::Spinning);
        view.setControlSize(NSControlSize::Small);
        view.setDisplayedWhenStopped(false);
        name(&view, label);
        Self { view }
    }

    pub(in crate::ui) fn set(&self, turning: bool) {
        if turning {
            // SAFETY: a missing sender is allowed.
            unsafe { self.view.startAnimation(None) };
        } else {
            // SAFETY: as above.
            unsafe { self.view.stopAnimation(None) };
        }
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}
