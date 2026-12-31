//! Keeps the window tests silent, and finds keys that would make macOS beep.
//!
//! `AppKit` beeps when a key, its text or its command reaches the last responder unused. That
//! happens in three methods of `NSResponder`, which count here instead.

use std::mem::transmute;
use std::sync::atomic::{AtomicUsize, Ordering};

use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::{ClassType, MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSResponder;

static UNUSED: AtomicUsize = AtomicUsize::new(0);

/// How often `AppKit` would have beeped since the last call.
pub(crate) fn beeps() -> usize {
    UNUSED.swap(0, Ordering::Relaxed)
}

/// Replaces the methods that beep, for the rest of this process.
pub(crate) fn install(_mtm: MainThreadMarker) {
    // SAFETY: each function has the arguments and result of the method it replaces, plus the
    // receiver and selector that every method gets.
    let replacements: [(Sel, Imp); 3] = unsafe {
        [
            (
                sel!(noResponderFor:),
                transmute::<extern "C-unwind" fn(&AnyObject, Sel, Sel), Imp>(no_responder),
            ),
            (
                sel!(insertText:),
                transmute::<extern "C-unwind" fn(&NSResponder, Sel, &AnyObject), Imp>(insert_text),
            ),
            (
                sel!(doCommandBySelector:),
                transmute::<extern "C-unwind" fn(&NSResponder, Sel, Sel), Imp>(do_command),
            ),
        ]
    };
    for (method, replacement) in replacements {
        let method = NSResponder::class().instance_method(method).unwrap();
        // SAFETY: the types match, as said above, and the replacements last as long as the
        // process. They do what the originals do, apart from the beep.
        unsafe { method.set_implementation(replacement) };
    }
}

fn count() {
    UNUSED.fetch_add(1, Ordering::Relaxed);
}

extern "C-unwind" fn no_responder(_this: &AnyObject, _method: Sel, event: Sel) {
    if event == sel!(keyDown:) {
        count();
    }
}

extern "C-unwind" fn insert_text(this: &NSResponder, _method: Sel, text: &AnyObject) {
    // SAFETY: the next responder, if there is one, lives as long as the event is handled.
    match unsafe { this.nextResponder() } {
        // SAFETY: every responder has this method, and `text` is what the caller passed.
        Some(next) => unsafe { msg_send![&*next, insertText: text] },
        None => count(),
    }
}

extern "C-unwind" fn do_command(this: &NSResponder, _method: Sel, command: Sel) {
    // SAFETY: every object has this method.
    let responds: bool = unsafe { msg_send![this, respondsToSelector: command] };
    if responds {
        // SAFETY: commands take a sender, which may be nothing. They return nothing, so the
        // result has no meaning and is not looked at.
        let _: *mut AnyObject =
            unsafe { msg_send![this, performSelector: command, withObject: None::<&AnyObject>] };
        return;
    }
    // SAFETY: the next responder, if there is one, lives as long as the event is handled.
    match unsafe { this.nextResponder() } {
        // SAFETY: every responder has this method, and `command` is what the caller passed.
        Some(next) => unsafe { msg_send![&*next, doCommandBySelector: command] },
        None => count(),
    }
}
