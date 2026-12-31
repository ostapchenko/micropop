//! Putting text on the clipboard, which happens only when the owner copies it.

use std::error::Error;
use std::fmt;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

/// The clipboard did not take the text. It never carries the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyError;

impl fmt::Display for CopyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("The text could not be copied to the clipboard")
    }
}

impl Error for CopyError {}

/// Replaces the clipboard with this text.
///
/// # Errors
/// When the clipboard does not take it.
pub fn copy(_mtm: MainThreadMarker, text: &str) -> Result<(), CopyError> {
    copy_to(&NSPasteboard::generalPasteboard(), text)
}

fn copy_to(pasteboard: &NSPasteboard, text: &str) -> Result<(), CopyError> {
    pasteboard.clearContents();
    // SAFETY: the constant is an immutable string that AppKit provides.
    let kind = unsafe { NSPasteboardTypeString };
    if pasteboard.setString_forType(&NSString::from_str(text), kind) {
        Ok(())
    } else {
        Err(CopyError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A private pasteboard: the owner's clipboard is never touched.
    #[test]
    fn copied_text_replaces_what_was_there() {
        let pasteboard = NSPasteboard::pasteboardWithUniqueName();
        copy_to(&pasteboard, "first").unwrap();
        copy_to(&pasteboard, "Привіт ☕\nsecond").unwrap();
        // SAFETY: the constant is an immutable string that AppKit provides.
        let kind = unsafe { NSPasteboardTypeString };
        let text = pasteboard.stringForType(kind).map(|text| text.to_string());
        // SAFETY: takes no arguments; frees the private pasteboard in the pasteboard server.
        let () = unsafe { objc2::msg_send![&*pasteboard, releaseGlobally] };
        assert_eq!(text.as_deref(), Some("Привіт ☕\nsecond"));
    }
}
