//! The ways to go back that macOS and mice have, for windows with a button that does.

use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};

/// The button that mice have for it, counted from 0.
const MOUSE_BUTTON: isize = 3;
/// The key to the right of P, which is `[` on a US keyboard.
const BRACKET: u16 = 33;

/// Whether an event asks to go back: the mouse's own button, a swipe, or Command+[. Some mice
/// send one of the last two for their button.
pub(super) fn is_back(event: &NSEvent) -> bool {
    match event.r#type() {
        NSEventType::OtherMouseDown => event.buttonNumber() == MOUSE_BUTTON,
        NSEventType::Swipe => event.deltaX() > 0.0,
        NSEventType::KeyDown => is_back_key(event.keyCode(), event.modifierFlags()),
        _ => false,
    }
}

fn is_back_key(code: u16, flags: NSEventModifierFlags) -> bool {
    let held = flags
        & (NSEventModifierFlags::Command
            | NSEventModifierFlags::Shift
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option);
    code == BRACKET && held == NSEventModifierFlags::Command
}

#[cfg(test)]
mod tests {
    use objc2::rc::Retained;
    use objc2_core_graphics::{CGEvent, CGEventType, CGMouseButton};
    use objc2_foundation::NSPoint;

    use super::*;

    fn press(button: u32) -> Retained<NSEvent> {
        let event = CGEvent::new_mouse_event(
            None,
            CGEventType::OtherMouseDown,
            NSPoint::ZERO,
            CGMouseButton(button),
        );
        NSEvent::eventWithCGEvent(&event.unwrap()).unwrap()
    }

    #[test]
    fn only_the_back_button_of_a_mouse_goes_back() {
        assert!(is_back(&press(3)));
        assert!(!is_back(&press(2)), "the wheel");
        assert!(!is_back(&press(4)), "forward");
    }

    #[test]
    fn command_and_the_left_bracket_go_back() {
        const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
        assert!(is_back_key(BRACKET, COMMAND));
        assert!(is_back_key(
            BRACKET,
            COMMAND | NSEventModifierFlags::CapsLock
        ));
        assert!(!is_back_key(BRACKET, NSEventModifierFlags::empty()));
        assert!(!is_back_key(BRACKET, COMMAND | NSEventModifierFlags::Shift));
    }
}
