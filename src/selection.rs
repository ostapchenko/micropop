//! The text that is selected in another app.

use std::ptr::{self, NonNull};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_application_services::{AXError, AXUIElement};
use objc2_foundation::{NSString, ns_string};

use crate::typing::RunningApp;

/// How long the app may take for each answer, in seconds. The pop-up waits for it.
const LIMIT: f32 = 0.2;

/// The text selected in this app. `None` if there is none, or the app does not tell. Needs the
/// Accessibility permission, and can take a moment.
pub(crate) fn read(app: RunningApp) -> Option<String> {
    // SAFETY: this only makes an object that stands for the app, which may be gone.
    let element = unsafe { AXUIElement::new_application(app.0) };
    limit(&element);
    let focused = attribute(&element, ns_string!("AXFocusedUIElement"))?;
    // SAFETY: macOS documents the value of this attribute to be an accessibility object, and
    // `focused` keeps it alive.
    let focused_element = unsafe { &*Retained::as_ptr(&focused).cast::<AXUIElement>() };
    limit(focused_element);
    let selected = attribute(focused_element, ns_string!("AXSelectedText"))?;
    let text = selected.downcast::<NSString>().ok()?.to_string();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn limit(element: &AXUIElement) {
    // SAFETY: the limit is a positive number. Without it, the one of macOS applies.
    unsafe { element.set_messaging_timeout(LIMIT) };
}

fn attribute(element: &AXUIElement, name: &NSString) -> Option<Retained<AnyObject>> {
    let mut value = ptr::null();
    // SAFETY: `value` is a valid place for the result, which is only read on success.
    let error = unsafe { element.copy_attribute_value(name.as_ref(), NonNull::from(&mut value)) };
    if error != AXError::Success {
        return None;
    }
    // SAFETY: on success the caller owns the value, and every Core Foundation value is an object.
    unsafe { Retained::from_raw(value.cast_mut().cast()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_that_is_gone_has_no_selection() {
        assert_eq!(read(RunningApp(i32::MAX)), None);
    }
}
