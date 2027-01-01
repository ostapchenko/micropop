//! Typing text into the active app.

use std::error::Error;
use std::fmt;
use std::ops::Deref;
use std::ptr;

use objc2::MainThreadMarker;
use objc2_app_kit::NSWorkspace;
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventTapLocation, CGPreflightPostEventAccess};

use crate::keyboard::{self, Key};

/// The key code of the left Shift key.
const LEFT_SHIFT: u16 = 56;
/// Shift, and that it is the left one (`NX_DEVICELSHIFTKEYMASK`).
const SHIFT_DOWN: CGEventFlags = CGEventFlags(CGEventFlags::MaskShift.0 | 0x2);

/// Whether typing would reach the active app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    /// It would.
    Ready,
    /// The Accessibility permission has not been given.
    NeedsPermission,
    /// macOS is blocking simulated keys, as it does in password fields.
    SecureInput,
}

/// The key events for a character could not be created. It never carries the character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypingError;

impl fmt::Display for TypingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("The text could not be typed")
    }
}

impl Error for TypingError {}

/// A running app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunningApp(pub i32);

/// The app that gets what is typed.
#[must_use]
pub fn front_app(_mtm: MainThreadMarker) -> Option<RunningApp> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| RunningApp(app.processIdentifier()))
}

/// Asks macOS whether typing would work, without prompting.
#[must_use]
pub fn readiness(mtm: MainThreadMarker) -> Readiness {
    classify(
        CGPreflightPostEventAccess(),
        keyboard::secure_input_enabled(mtm),
    )
}

// Permission comes first: the owner can do something about it.
fn classify(may_post: bool, secure_input: bool) -> Readiness {
    match (may_post, secure_input) {
        (false, _) => Readiness::NeedsPermission,
        (true, true) => Readiness::SecureInput,
        (true, false) => Readiness::Ready,
    }
}

/// The text with every line break, tab and other control character turned into one space, as
/// typing those could send a message or leave the field.
#[must_use]
pub fn single_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    let mut broken = false;
    for character in text.chars() {
        if is_break(character) {
            broken = true;
        } else if !broken {
            line.push(character);
        } else if !character.is_whitespace() {
            line.truncate(line.trim_end().len());
            if !line.is_empty() {
                line.push(' ');
            }
            line.push(character);
            broken = false;
        }
    }
    line
}

/// Control characters, and Unicode's line and paragraph separators.
fn is_break(character: char) -> bool {
    character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')
}

/// Types one character into the active app. Line breaks and control characters are left out.
///
/// # Errors
/// When the key events cannot be created.
pub fn type_character(mtm: MainThreadMarker, character: char) -> Result<(), TypingError> {
    if is_break(character) {
        return Ok(());
    }
    for event in key_events(character, keyboard::key_for(mtm, character))? {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    }
    Ok(())
}

/// The key going down and up, with a real Shift around it if needed: remote desktop apps pass on
/// single keys and ignore what an event says about modifiers.
///
/// # Errors
/// When the events cannot be created.
pub fn key_events(
    character: char,
    key: Key,
) -> Result<Vec<impl Deref<Target = CGEvent> + use<>>, TypingError> {
    let event = |code, down, flags| {
        let event = CGEvent::new_keyboard_event(None, code, down).ok_or(TypingError)?;
        // Replaces the flags, so keys the owner is holding do not make this a shortcut.
        CGEvent::set_flags(Some(&event), flags);
        Ok(event)
    };
    let flags = if key.shift {
        SHIFT_DOWN
    } else {
        CGEventFlags::empty()
    };
    let (down, up) = (
        event(key.code, true, flags)?,
        event(key.code, false, flags)?,
    );
    for event in [&down, &up] {
        set_character(event, character);
    }
    // All exist before any is posted, so no key is left down.
    Ok(if key.shift {
        vec![
            event(LEFT_SHIFT, true, SHIFT_DOWN)?,
            down,
            up,
            event(LEFT_SHIFT, false, CGEventFlags::empty())?,
        ]
    } else {
        vec![down, up]
    })
}

/// Makes the event type this character, whatever the key does in the active layout.
fn set_character(event: &CGEvent, character: char) {
    let mut buffer = [0; 2];
    let units = character.encode_utf16(&mut buffer);
    // At most 2, so this never falls back.
    let length = units.len().try_into().unwrap_or(0);
    // SAFETY: the pointer is to `length` UTF-16 units, which macOS copies.
    unsafe {
        CGEvent::keyboard_set_unicode_string(Some(event), length, ptr::from_ref(units).cast());
    };
}

#[cfg(test)]
mod tests {
    use objc2_core_graphics::{CGEventField, CGEventType};

    use super::*;

    #[test]
    fn typing_needs_permission_and_no_secure_input() {
        assert_eq!(classify(true, false), Readiness::Ready);
        assert_eq!(classify(false, false), Readiness::NeedsPermission);
        assert_eq!(classify(false, true), Readiness::NeedsPermission);
        assert_eq!(classify(true, true), Readiness::SecureInput);
    }

    #[test]
    fn every_kind_of_line_break_becomes_one_space() {
        for text in [
            "one\ntwo",
            "one\r\ntwo",
            "one\rtwo",
            "one \n\n  two",
            "one\u{2028}two",
            "one\u{2029}two",
            "one\u{85}two",
            "one\u{b}two",
            "one\u{c}two",
            "one\ttwo",
            "\none\n \ntwo\n",
        ] {
            assert_eq!(single_line(text), "one two", "{text:?}");
        }
    }

    #[test]
    fn text_without_line_breaks_is_unchanged() {
        for text in ["", "one  two ", "Привіт, світе ☕ 👍"] {
            assert_eq!(single_line(text), text);
        }
        assert_eq!(single_line("\n\n"), "");
    }

    // The events are only built and inspected here, never posted.
    fn events(character: char, key: Key) -> Vec<(CGEventType, i64, CGEventFlags, String)> {
        let describe = |event: &CGEvent| {
            let mut units = [0; 4];
            let mut length = 0;
            // SAFETY: both pointers are to locals, and the capacity is that of `units`.
            unsafe {
                CGEvent::keyboard_get_unicode_string(
                    Some(event),
                    4,
                    &raw mut length,
                    units.as_mut_ptr(),
                );
            }
            (
                CGEvent::r#type(Some(event)),
                CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventKeycode),
                CGEvent::flags(Some(event)),
                String::from_utf16(&units[..usize::try_from(length).unwrap()]).unwrap(),
            )
        };
        let events = key_events(character, key).unwrap();
        events.iter().map(|event| describe(event)).collect()
    }

    #[test]
    fn a_plain_character_is_its_key_down_then_up_without_modifiers() {
        let key = Key {
            code: 9,
            shift: false,
        };
        let none = CGEventFlags::empty();
        assert_eq!(
            events('v', key),
            [
                (CGEventType::KeyDown, 9, none, "v".into()),
                (CGEventType::KeyUp, 9, none, "v".into()),
            ]
        );
    }

    #[test]
    fn a_capital_has_a_real_shift_around_it() {
        let key = Key {
            code: 9,
            shift: true,
        };
        let seen: Vec<_> = events('V', key)
            .into_iter()
            .map(|(kind, code, flags, _)| (kind, code, flags))
            .collect();
        assert_eq!(
            seen,
            [
                (CGEventType::FlagsChanged, 56, SHIFT_DOWN),
                (CGEventType::KeyDown, 9, SHIFT_DOWN),
                (CGEventType::KeyUp, 9, SHIFT_DOWN),
                (CGEventType::FlagsChanged, 56, CGEventFlags::empty()),
            ]
        );
    }

    #[test]
    fn characters_no_key_types_are_carried_whole() {
        for character in ['ї', '👍'] {
            for (_, _, _, text) in events(character, Key::SPACE) {
                assert_eq!(text, character.to_string());
            }
        }
    }
}
