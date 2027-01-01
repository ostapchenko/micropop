//! Keys as the active keyboard layout sees them, and the Carbon calls that need declaring.

use std::ffi::c_void;
use std::ptr;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSEventModifierFlags};
use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID};

/// The key code of Return.
pub(crate) const RETURN: u16 = 36;
/// The key code of Enter on a keypad.
pub(crate) const KEYPAD_ENTER: u16 = 76;

/// Virtual key codes are below this.
const KEY_CODES: u16 = 128;

/// A key code no keyboard has.
const NO_KEY: u16 = u16::MAX;

/// What one key types in a layout.
#[derive(Debug, Clone, Copy, Default)]
struct Typed {
    plain: Option<char>,
    shift: Option<char>,
    command: Option<char>,
}

/// How to type a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// Which key.
    pub code: u16,
    /// Whether Shift is held.
    pub shift: bool,
}

impl Key {
    /// For a character that no key of the layout types. It is a key that exists, as apps can
    /// lose the character of one that does not, and one that does no harm in an app that looks
    /// only at the key.
    pub(crate) const SPACE: Key = Key {
        code: 49,
        shift: false,
    };
}

/// Whether Return or the keypad's Enter is physically down.
#[must_use]
pub fn enter_is_down() -> bool {
    [RETURN, KEYPAD_ENTER]
        .into_iter()
        .any(|key| CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, key))
}

/// Whether Command, Control, Option or Shift is physically down.
#[must_use]
pub fn modifier_is_down() -> bool {
    CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).intersects(
        CGEventFlags::MaskCommand
            | CGEventFlags::MaskControl
            | CGEventFlags::MaskAlternate
            | CGEventFlags::MaskShift,
    )
}

/// How to type a character in the active layout.
#[must_use]
pub fn key_for(mtm: MainThreadMarker, character: char) -> Key {
    find_character(&current_layout(mtm), character)
}

fn find_character(layout: &[Typed], character: char) -> Key {
    (0..KEY_CODES)
        .zip(layout)
        .find_map(|(code, typed)| {
            let shift = if typed.plain == Some(character) {
                false
            } else if typed.shift == Some(character) {
                true
            } else {
                return None;
            };
            Some(Key { code, shift })
        })
        .unwrap_or(Key::SPACE)
}

/// The key code to use for Command and a lowercase letter in the active layout.
#[must_use]
pub fn key_code_for(mtm: MainThreadMarker, letter: char) -> u16 {
    find_key(&current_layout(mtm), letter)
}

/// Whether a key event is Command and this lowercase letter, in any layout.
#[must_use]
pub fn is_command_key(mtm: MainThreadMarker, event: &NSEvent, letter: char) -> bool {
    is_command_letter(
        event.modifierFlags(),
        event.keyCode(),
        key_code_for(mtm, letter),
    )
}

fn is_command_letter(flags: NSEventModifierFlags, pressed: u16, letter_key: u16) -> bool {
    let held = flags
        & (NSEventModifierFlags::Command
            | NSEventModifierFlags::Shift
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option);
    held == NSEventModifierFlags::Command && pressed == letter_key
}

/// Looks a letter up in a table indexed by key code.
fn find_key(layout: &[Typed], letter: char) -> u16 {
    let key_that = |types: fn(&Typed) -> Option<char>| {
        (0..KEY_CODES)
            .zip(layout)
            .find(|(_, typed)| types(typed) == Some(letter))
            .map(|(code, _)| code)
    };
    // Non-Latin layouts type Latin letters only while Command is held.
    key_that(|typed| typed.command)
        .or_else(|| key_that(|typed| typed.plain))
        .unwrap_or_else(|| us_key(letter))
}

/// Where the letters the app uses are on a US keyboard.
fn us_key(letter: char) -> u16 {
    match letter {
        'a' => 0,
        'z' => 6,
        'x' => 7,
        'c' => 8,
        'v' => 9,
        'q' => 12,
        'y' => 16,
        ',' => 43,
        _ => NO_KEY,
    }
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        key_code: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_key_state: *mut u32,
        capacity: usize,
        length: *mut usize,
        characters: *mut u16,
    ) -> i32;
    fn IsSecureEventInputEnabled() -> u8;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(object: *const c_void);
}

/// Whether some app, such as a password field, is blocking simulated keys.
pub(crate) fn secure_input_enabled(_mtm: MainThreadMarker) -> bool {
    // SAFETY: not thread safe; the marker proves this is the main thread.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

/// What each key types now; empty if the layout cannot be read.
fn current_layout(_mtm: MainThreadMarker) -> Vec<Typed> {
    // SAFETY: the marker proves this is the main thread, which Text Input Sources require.
    let source = unsafe { TISCopyCurrentKeyboardLayoutInputSource() };
    if source.is_null() {
        return Vec::new();
    }
    // SAFETY: `source` is a live input source and the key is the constant Carbon provides.
    // The result follows the Get rule: `source` owns it, so it is not released here.
    let data = unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) };
    let table = if data.is_null() {
        Vec::new()
    } else {
        // SAFETY: this property is a CFData, alive as long as `source`.
        let layout = unsafe { CFDataGetBytePtr(data) };
        // `cmdKey >> 8` and `shiftKey >> 8`, the form UCKeyTranslate takes modifiers in.
        let (command, shift) = (1, 2);
        (0..KEY_CODES)
            .map(|code| Typed {
                // SAFETY: `layout` points into `data`, still owned by `source`, and the marker
                // proves this is the main thread.
                plain: unsafe { translate(layout, code, 0) },
                // SAFETY: as above.
                command: unsafe { translate(layout, code, command) },
                // SAFETY: as above.
                shift: unsafe { translate(layout, code, shift) },
            })
            .collect()
    };
    // SAFETY: we own `source` by the Copy rule, and nothing borrowed from it is used again.
    unsafe { CFRelease(source) };
    table
}

/// The single character a key types, if it types exactly one.
///
/// # Safety
/// `layout` must point to a live `UCKeyboardLayout`, and this must run on the main thread.
unsafe fn translate(layout: *const u8, code: u16, modifiers: u32) -> Option<char> {
    // `kUCKeyActionDisplay` and `kUCKeyTranslateNoDeadKeysMask`: the character on the key.
    const DISPLAY: u16 = 3;
    const NO_DEAD_KEYS: u32 = 1;
    let mut dead_keys = 0;
    let mut length = 0;
    let mut characters = [0_u16; 4];
    // SAFETY: not thread safe; this function's caller vouches for the main thread.
    let keyboard_type = u32::from(unsafe { LMGetKbdType() });
    // SAFETY: the caller vouches for `layout`; the other pointers are to locals, and the
    // capacity given is that of `characters`.
    let status = unsafe {
        UCKeyTranslate(
            layout,
            code,
            DISPLAY,
            modifiers,
            keyboard_type,
            NO_DEAD_KEYS,
            ptr::from_mut(&mut dead_keys),
            characters.len(),
            ptr::from_mut(&mut length),
            characters.as_mut_ptr(),
        )
    };
    match (status, length) {
        (0, 1) => char::from_u32(u32::from(characters[0])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layout table with the given keys and nothing on the others.
    fn layout(keys: &[(u16, char, char)]) -> Vec<Typed> {
        let mut table = vec![Typed::default(); usize::from(KEY_CODES)];
        for &(code, plain, command) in keys {
            table[usize::from(code)] = Typed {
                plain: Some(plain),
                command: Some(command),
                shift: plain.to_uppercase().next(),
            };
        }
        table
    }

    fn us() -> Vec<Typed> {
        layout(&[(8, 'c', 'c'), (9, 'v', 'v')])
    }

    fn cyrillic() -> Vec<Typed> {
        layout(&[(8, 'с', 'c'), (9, 'м', 'v')])
    }

    #[test]
    fn v_on_a_us_layout_is_key_nine() {
        assert_eq!(find_key(&us(), 'v'), 9);
    }

    #[test]
    fn a_dvorak_layout_uses_the_key_that_types_the_letter() {
        let dvorak = layout(&[(9, 'k', 'k'), (47, 'v', 'v')]);
        assert_eq!(find_key(&dvorak, 'v'), 47);
    }

    #[test]
    fn a_cyrillic_layout_uses_what_the_key_types_with_command() {
        assert_eq!(find_key(&cyrillic(), 'v'), 9);
        let moved = layout(&[(9, 'м', 'k'), (11, 'и', 'v')]);
        assert_eq!(find_key(&moved, 'v'), 11);
    }

    #[test]
    fn the_command_layer_wins_over_the_plain_one() {
        let dvorak_qwerty_command = layout(&[(9, 'k', 'v'), (47, 'v', '.')]);
        assert_eq!(find_key(&dvorak_qwerty_command, 'v'), 9);
    }

    #[test]
    fn the_plain_layer_is_used_when_command_types_no_such_letter() {
        assert_eq!(find_key(&layout(&[(47, 'v', '.')]), 'v'), 47);
    }

    #[test]
    fn without_a_match_the_us_key_is_used() {
        for (letter, code) in [
            ('a', 0),
            ('z', 6),
            ('x', 7),
            ('c', 8),
            ('v', 9),
            ('q', 12),
            ('y', 16),
            (',', 43),
        ] {
            assert_eq!(find_key(&[], letter), code, "{letter}");
        }
        assert_eq!(find_key(&layout(&[(9, 'м', 'м')]), 'v'), 9);
    }

    #[test]
    fn a_character_is_typed_with_its_key_and_shift_if_needed() {
        let key = |code, shift| Key { code, shift };
        assert_eq!(find_character(&us(), 'v'), key(9, false));
        assert_eq!(find_character(&us(), 'V'), key(9, true));
        assert_eq!(find_character(&cyrillic(), 'М'), key(9, true));
    }

    #[test]
    fn a_character_the_layout_lacks_is_sent_with_the_space_key() {
        assert_eq!(find_character(&us(), 'м'), Key::SPACE);
        assert_eq!(find_character(&[], 'v'), Key::SPACE);
    }

    #[test]
    fn command_c_is_recognised_on_a_cyrillic_layout() {
        let command = NSEventModifierFlags::Command;
        assert!(is_command_letter(command, 8, find_key(&cyrillic(), 'c')));
        assert!(is_command_letter(
            command | NSEventModifierFlags::CapsLock,
            8,
            8
        ));
    }

    #[test]
    fn other_keys_and_other_modifiers_are_not_the_command_key() {
        let command = NSEventModifierFlags::Command;
        assert!(!is_command_letter(command, 9, 8));
        assert!(!is_command_letter(NSEventModifierFlags::empty(), 8, 8));
        for extra in [
            NSEventModifierFlags::Shift,
            NSEventModifierFlags::Control,
            NSEventModifierFlags::Option,
        ] {
            assert!(!is_command_letter(command | extra, 8, 8));
        }
    }
}
