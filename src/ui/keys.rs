//! What a key press means in a pop-up.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSEventModifierFlags};

use super::menu_bar::Command;
use crate::keyboard::{KEYPAD_ENTER, RETURN, is_command_key};

/// The modifier keys held during a key press.
pub type Modifiers = NSEventModifierFlags;

/// The keys pop-ups act on, whatever the keyboard layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Return, or Enter on the keypad.
    Enter,
    /// Escape.
    Escape,
    /// The key for Command+A.
    A,
    /// The key for Command+C.
    C,
    /// The key for Command+H.
    H,
    /// The key for Command+Q.
    Q,
    /// The key for Command+S.
    S,
    /// The key for Command+V.
    V,
    /// The key for Command+X.
    X,
    /// The key for Command+Y.
    Y,
    /// The key for Command+Z.
    Z,
    /// The key for Command+comma.
    Comma,
    /// Any other key, or a letter pressed without Command alone.
    Other,
}

/// What a pop-up does with a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    /// Finish, insert or send.
    Enter {
        /// Whether this comes from holding the key down.
        repeat: bool,
    },
    /// Add a line to the text.
    NewLine,
    /// Copy the result.
    Copy,
    /// Cancel or close.
    Escape,
    /// Have two sides change places, where there are two.
    Swap,
    /// Open a window of Micropop, or quit it.
    Run(Command),
    /// Nothing special: the key does what it normally does.
    PassThrough,
}

/// An editing shortcut the pop-up carries out itself, because the Edit menu can't be
/// relied on while another app is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    /// Command+A.
    SelectAll,
    /// Command+X.
    Cut,
    /// Command+V.
    Paste,
    /// Command+Z.
    Undo,
    /// Command+Y.
    Redo,
}

/// One key going down, or repeating while held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    /// The key.
    pub key: Key,
    /// The modifier keys held with it.
    pub modifiers: Modifiers,
    /// Whether this comes from holding the key down.
    pub repeat: bool,
}

impl KeyPress {
    /// Reads a key-down event. Other events have no key to read and must not be passed.
    pub(super) fn from_event(mtm: MainThreadMarker, event: &NSEvent) -> Self {
        Self {
            key: named_key(event.keyCode()).unwrap_or_else(|| command_key(mtm, event)),
            modifiers: event.modifierFlags(),
            repeat: event.isARepeat(),
        }
    }
}

/// The keys that are the same in every layout.
fn named_key(code: u16) -> Option<Key> {
    const ESCAPE: u16 = 53;
    match code {
        RETURN | KEYPAD_ENTER => Some(Key::Enter),
        ESCAPE => Some(Key::Escape),
        _ => None,
    }
}

/// The letter pressed with Command, in the active layout.
fn command_key(mtm: MainThreadMarker, event: &NSEvent) -> Key {
    // Reading the layout takes work that plain typing doesn't need.
    if !event
        .modifierFlags()
        .contains(NSEventModifierFlags::Command)
    {
        return Key::Other;
    }
    [
        ('a', Key::A),
        ('c', Key::C),
        ('h', Key::H),
        ('q', Key::Q),
        ('s', Key::S),
        ('v', Key::V),
        ('x', Key::X),
        ('y', Key::Y),
        ('z', Key::Z),
        (',', Key::Comma),
    ]
    .into_iter()
    .find(|&(letter, _)| is_command_key(mtm, event, letter))
    .map_or(Key::Other, |(_, key)| key)
}

/// What a key press does. While an input method is composing a word, Enter and Escape are its.
#[must_use]
pub fn key_action(key: Key, modifiers: Modifiers, repeat: bool, composing: bool) -> KeyAction {
    const NONE: Modifiers = Modifiers::empty();
    match (key, shortcut_modifiers(modifiers)) {
        (Key::Enter | Key::Escape, _) if composing => KeyAction::PassThrough,
        (Key::Enter, NONE) => KeyAction::Enter { repeat },
        (Key::Enter, Modifiers::Shift) => KeyAction::NewLine,
        (Key::Escape, NONE) => KeyAction::Escape,
        (Key::C, Modifiers::Command) => KeyAction::Copy,
        (Key::S, Modifiers::Command) => KeyAction::Swap,
        (Key::Comma, Modifiers::Command) => KeyAction::Run(Command::Settings),
        (Key::H, Modifiers::Command) => KeyAction::Run(Command::History),
        (Key::Q, Modifiers::Command) => KeyAction::Run(Command::Quit),
        _ => KeyAction::PassThrough,
    }
}

/// The editing shortcut a key press stands for, if any.
#[must_use]
pub fn edit_command(key: Key, modifiers: Modifiers) -> Option<EditCommand> {
    if shortcut_modifiers(modifiers) != Modifiers::Command {
        return None;
    }
    match key {
        Key::A => Some(EditCommand::SelectAll),
        Key::X => Some(EditCommand::Cut),
        Key::V => Some(EditCommand::Paste),
        Key::Y => Some(EditCommand::Redo),
        Key::Z => Some(EditCommand::Undo),
        Key::C | Key::H | Key::Q | Key::S | Key::Comma | Key::Enter | Key::Escape | Key::Other => {
            None
        }
    }
}

/// The modifiers that change what a shortcut means, leaving out Caps Lock and the like.
fn shortcut_modifiers(modifiers: Modifiers) -> Modifiers {
    modifiers
        & (NSEventModifierFlags::Command
            | NSEventModifierFlags::Shift
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = NSEventModifierFlags::empty();
    const SHIFT: Modifiers = NSEventModifierFlags::Shift;
    const COMMAND: Modifiers = NSEventModifierFlags::Command;
    const CONTROL: Modifiers = NSEventModifierFlags::Control;
    const OPTION: Modifiers = NSEventModifierFlags::Option;

    fn action(key: Key, modifiers: Modifiers) -> KeyAction {
        key_action(key, modifiers, false, false)
    }

    #[test]
    fn enter_reports_whether_it_is_held() {
        for repeat in [false, true] {
            assert_eq!(
                key_action(Key::Enter, NONE, repeat, false),
                KeyAction::Enter { repeat }
            );
        }
    }

    #[test]
    fn shift_enter_adds_a_line() {
        assert_eq!(action(Key::Enter, SHIFT), KeyAction::NewLine);
    }

    #[test]
    fn escape_escapes() {
        assert_eq!(action(Key::Escape, NONE), KeyAction::Escape);
    }

    #[test]
    fn command_c_copies() {
        assert_eq!(action(Key::C, COMMAND), KeyAction::Copy);
    }

    #[test]
    fn command_comma_h_and_q_run_commands() {
        for (key, command) in [
            (Key::Comma, Command::Settings),
            (Key::H, Command::History),
            (Key::Q, Command::Quit),
        ] {
            assert_eq!(action(key, COMMAND), KeyAction::Run(command));
            for other in [NONE, COMMAND | SHIFT, COMMAND | OPTION] {
                assert_eq!(action(key, other), KeyAction::PassThrough);
            }
            assert_eq!(edit_command(key, COMMAND), None);
        }
    }

    #[test]
    fn enter_and_escape_belong_to_an_input_method_that_is_composing() {
        for (key, modifiers) in [(Key::Enter, NONE), (Key::Enter, SHIFT), (Key::Escape, NONE)] {
            assert_eq!(
                key_action(key, modifiers, false, true),
                KeyAction::PassThrough
            );
        }
    }

    #[test]
    fn caps_lock_and_the_keypad_flag_change_nothing() {
        let extra = NSEventModifierFlags::CapsLock | NSEventModifierFlags::NumericPad;
        assert_eq!(
            action(Key::Enter, extra),
            KeyAction::Enter { repeat: false }
        );
        assert_eq!(action(Key::C, COMMAND | extra), KeyAction::Copy);
        assert_eq!(
            edit_command(Key::A, COMMAND | extra),
            Some(EditCommand::SelectAll)
        );
    }

    #[test]
    fn everything_else_passes_through() {
        for key in [Key::A, Key::X, Key::V, Key::Z] {
            assert_eq!(action(key, COMMAND), KeyAction::PassThrough, "{key:?}");
        }
        for (key, modifiers) in [
            (Key::Other, NONE),
            (Key::Other, COMMAND),
            (Key::C, NONE),
            (Key::C, COMMAND | SHIFT),
            (Key::Enter, COMMAND),
            (Key::Enter, CONTROL),
            (Key::Enter, OPTION),
            (Key::Escape, COMMAND),
        ] {
            assert_eq!(action(key, modifiers), KeyAction::PassThrough, "{key:?}");
        }
    }

    #[test]
    fn the_editing_keys_need_command_and_nothing_else() {
        for (key, command) in [
            (Key::A, EditCommand::SelectAll),
            (Key::X, EditCommand::Cut),
            (Key::V, EditCommand::Paste),
            (Key::Y, EditCommand::Redo),
            (Key::Z, EditCommand::Undo),
        ] {
            assert_eq!(edit_command(key, COMMAND), Some(command));
            assert_eq!(edit_command(key, NONE), None);
            assert_eq!(edit_command(key, COMMAND | OPTION), None);
        }
    }

    #[test]
    fn copy_enter_and_escape_are_not_editing_shortcuts() {
        for key in [Key::C, Key::Enter, Key::Escape, Key::Other] {
            assert_eq!(edit_command(key, COMMAND), None, "{key:?}");
        }
    }

    #[test]
    fn return_and_keypad_enter_are_both_enter() {
        assert_eq!(named_key(36), Some(Key::Enter));
        assert_eq!(named_key(76), Some(Key::Enter));
        assert_eq!(named_key(53), Some(Key::Escape));
        assert_eq!(named_key(8), None);
    }
}
