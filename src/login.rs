//! Opening Micropop when the owner logs in, which macOS keeps track of.

use std::fmt;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, class, msg_send};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSError};

// Makes macOS load the framework, where the class is.
#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

/// `SMAppServiceStatusEnabled`.
const ENABLED: isize = 1;
/// `SMAppServiceStatusRequiresApproval`.
const REQUIRES_APPROVAL: isize = 2;

/// Whether macOS opens Micropop at login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAtLogin {
    /// It does not.
    Off,
    /// It does.
    On,
    /// It was asked to, but the owner has turned it off in System Settings.
    Blocked,
}

/// Why opening at login could not be changed, in the words of macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginError(pub String);

impl fmt::Display for LoginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoginError {}

/// The service that stands for Micropop itself.
fn service() -> Retained<AnyObject> {
    // SAFETY: this class method takes nothing and returns an object, never nil.
    unsafe { msg_send![class!(SMAppService), mainAppService] }
}

/// Asks macOS whether it opens Micropop at login. Can take a moment.
#[must_use]
pub fn read() -> OpenAtLogin {
    // SAFETY: the property is an NSInteger.
    let status: isize = unsafe { msg_send![&*service(), status] };
    match status {
        ENABLED => OpenAtLogin::On,
        REQUIRES_APPROVAL => OpenAtLogin::Blocked,
        // Not registered, or not found, which macOS also says before the first time.
        _ => OpenAtLogin::Off,
    }
}

/// Has macOS open Micropop at login, or no longer. Returns what is true then.
///
/// # Errors
///
/// If macOS refuses.
pub fn change(on: bool) -> Result<OpenAtLogin, LoginError> {
    let service = service();
    let changed: Result<(), Retained<NSError>> = if on {
        // SAFETY: it takes only the place for an error and returns whether it worked.
        unsafe { msg_send![&*service, registerAndReturnError: _] }
    } else {
        // SAFETY: as above.
        unsafe { msg_send![&*service, unregisterAndReturnError: _] }
    };
    let now = read();
    match changed {
        // It also complains when there is nothing to change, or when the owner has to allow it.
        Err(error) if (now == OpenAtLogin::Off) == on => {
            Err(LoginError(error.localizedDescription().to_string()))
        }
        Ok(()) | Err(_) => Ok(now),
    }
}

/// Opens the list of login items in System Settings.
pub(crate) fn open_system_settings(_mtm: MainThreadMarker) {
    // SAFETY: this class method takes and returns nothing.
    unsafe { msg_send![class!(SMAppService), openSystemSettingsLoginItems] }
}

/// Whether macOS opened Micropop because the owner logged in. Only known while the app finishes
/// launching.
pub(crate) fn opened_at_login(_mtm: MainThreadMarker) -> bool {
    /// `keyAEPropData`.
    const REASON: u32 = u32::from_be_bytes(*b"prdt");
    /// `keyAELaunchedAsLogInItem`.
    const LOGIN: u32 = u32::from_be_bytes(*b"lgit");

    let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    // SAFETY: the method takes a four-character code and returns a descriptor or nil.
    let reason: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&*event, paramDescriptorForKeyword: REASON] };
    reason.is_some_and(|reason| {
        // SAFETY: the method takes nothing and returns a four-character code, or 0.
        let code: u32 = unsafe { msg_send![&*reason, enumCodeValue] };
        code == LOGIN
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_was_never_added_does_not_open_at_login() {
        assert_eq!(read(), OpenAtLogin::Off);
    }
}
