//! Named global shortcuts.

use crate::debug::debug_name_only;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::rc::Rc;

use global_hotkey::hotkey::{HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use objc2::MainThreadMarker;

/// The name of the shortcut that starts a dictation.
pub const DICTATION: &str = "dictation";
/// The name of the shortcut that opens a translation.
pub const TRANSLATION: &str = "translation";

/// Why a shortcut could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutError {
    /// The text does not name a key combination.
    Unrecognized,
    /// The combination has none of Command, Control and Option.
    NeedsModifier,
    /// The shortcut of this name already uses the combination.
    InUse(String),
    /// macOS refused the combination.
    Refused(String),
    /// macOS did not release a combination of these shortcuts, and it is no longer listened for.
    NotReleased(Vec<String>),
    /// These shortcuts could not be registered again and do not work.
    NotResumed(Vec<String>),
    /// Global shortcuts could not be set up at all.
    Unavailable(String),
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unrecognized => f.write_str("This is not a key combination"),
            Self::NeedsModifier => f.write_str("A shortcut needs Command, Control or Option"),
            Self::InUse(name) => write!(f, "Already used by the {name} shortcut"),
            Self::Refused(reason) => write!(f, "macOS refused the shortcut: {reason}"),
            Self::NotReleased(names) => {
                let names = names.join(", ");
                write!(f, "macOS did not release a combination of: {names}")
            }
            Self::NotResumed(names) => {
                write!(f, "Could not restore the shortcuts: {}", names.join(", "))
            }
            Self::Unavailable(reason) => write!(f, "Shortcuts are unavailable: {reason}"),
        }
    }
}

impl Error for ShortcutError {}

/// Reads a combination such as `ctrl+shift+KeyM`.
///
/// # Errors
/// When the text names no combination, or one without Command, Control or Option.
pub fn parse(s: &str) -> Result<HotKey, ShortcutError> {
    let key: HotKey = s.parse().map_err(|_| ShortcutError::Unrecognized)?;
    if key
        .mods
        .intersects(Modifiers::META | Modifiers::CONTROL | Modifiers::ALT)
    {
        Ok(key)
    } else {
        Err(ShortcutError::NeedsModifier)
    }
}

/// The combination of a key press, given its virtual key code.
///
/// # Errors
/// As for [`parse`], which decides what is accepted. Media keys have no name here.
pub fn from_press(code: u16, modifiers: Modifiers) -> Result<HotKey, ShortcutError> {
    let (_, key) = KEYS
        .iter()
        .find(|(known, _)| *known == code)
        .ok_or(ShortcutError::Unrecognized)?;
    let held: String = [
        (Modifiers::CONTROL, "ctrl+"),
        (Modifiers::ALT, "alt+"),
        (Modifiers::SHIFT, "shift+"),
        (Modifiers::META, "cmd+"),
    ]
    .into_iter()
    .filter(|(modifier, _)| modifiers.contains(*modifier))
    .map(|(_, name)| name)
    .collect();
    parse(&(held + key))
}

/// Key codes with the names the shortcut library has for them, which go by position. Media keys
/// and keys that only switch something are left out.
const KEYS: &[(u16, &str)] = &[
    (0, "KeyA"),
    (1, "KeyS"),
    (2, "KeyD"),
    (3, "KeyF"),
    (4, "KeyH"),
    (5, "KeyG"),
    (6, "KeyZ"),
    (7, "KeyX"),
    (8, "KeyC"),
    (9, "KeyV"),
    (10, "IntlBackslash"),
    (11, "KeyB"),
    (12, "KeyQ"),
    (13, "KeyW"),
    (14, "KeyE"),
    (15, "KeyR"),
    (16, "KeyY"),
    (17, "KeyT"),
    (18, "Digit1"),
    (19, "Digit2"),
    (20, "Digit3"),
    (21, "Digit4"),
    (22, "Digit6"),
    (23, "Digit5"),
    (24, "Equal"),
    (25, "Digit9"),
    (26, "Digit7"),
    (27, "Minus"),
    (28, "Digit8"),
    (29, "Digit0"),
    (30, "BracketRight"),
    (31, "KeyO"),
    (32, "KeyU"),
    (33, "BracketLeft"),
    (34, "KeyI"),
    (35, "KeyP"),
    (36, "Enter"),
    (37, "KeyL"),
    (38, "KeyJ"),
    (39, "Quote"),
    (40, "KeyK"),
    (41, "Semicolon"),
    (42, "Backslash"),
    (43, "Comma"),
    (44, "Slash"),
    (45, "KeyN"),
    (46, "KeyM"),
    (47, "Period"),
    (48, "Tab"),
    (49, "Space"),
    (50, "Backquote"),
    (51, "Backspace"),
    (53, "Escape"),
    (64, "F17"),
    (65, "NumpadDecimal"),
    (67, "NumpadMultiply"),
    (69, "NumpadAdd"),
    (75, "NumpadDivide"),
    (76, "NumpadEnter"),
    (78, "NumpadSubtract"),
    (79, "F18"),
    (80, "F19"),
    (81, "NumpadEqual"),
    (82, "Numpad0"),
    (83, "Numpad1"),
    (84, "Numpad2"),
    (85, "Numpad3"),
    (86, "Numpad4"),
    (87, "Numpad5"),
    (88, "Numpad6"),
    (89, "Numpad7"),
    (90, "F20"),
    (91, "Numpad8"),
    (92, "Numpad9"),
    (96, "F5"),
    (97, "F6"),
    (98, "F7"),
    (99, "F3"),
    (100, "F8"),
    (101, "F9"),
    (103, "F11"),
    (105, "F13"),
    (106, "F16"),
    (107, "F14"),
    (109, "F10"),
    (111, "F12"),
    (113, "F15"),
    (114, "Help"),
    (115, "Home"),
    (116, "PageUp"),
    (117, "Delete"),
    (118, "F4"),
    (119, "End"),
    (120, "F2"),
    (121, "PageDown"),
    (122, "F1"),
    (123, "ArrowLeft"),
    (124, "ArrowRight"),
    (125, "ArrowDown"),
    (126, "ArrowUp"),
];

/// Writes a combination the way macOS menus do, such as `⌃⇧M`.
#[must_use]
pub fn display(h: &HotKey) -> String {
    let symbols: String = [
        (Modifiers::CONTROL, '⌃'),
        (Modifiers::ALT, '⌥'),
        (Modifiers::SHIFT, '⇧'),
        (Modifiers::META, '⌘'),
    ]
    .into_iter()
    .filter(|(modifier, _)| h.mods.contains(*modifier))
    .map(|(_, symbol)| symbol)
    .collect();
    symbols + &key_name(&h.key.to_string())
}

/// The name shown for a key, given its code name.
pub(crate) fn key_name(code: &str) -> String {
    let single = |prefix| code.strip_prefix(prefix).filter(|rest| rest.len() == 1);
    if let Some(character) = single("Key").or_else(|| single("Digit")) {
        return character.to_owned();
    }
    match code {
        "Enter" => "Return",
        "Escape" => "Esc",
        "Backspace" => "Delete",
        "Delete" => "Forward Delete",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "PageUp" => "Page Up",
        "PageDown" => "Page Down",
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Backquote" => "`",
        "IntlBackslash" => "§",
        other => other,
    }
    .to_owned()
}

/// The part of macOS that registers combinations.
trait Registrar {
    fn register(&self, key: HotKey) -> Result<(), String>;
    fn unregister(&self, key: HotKey) -> Result<(), String>;
}

impl Registrar for GlobalHotKeyManager {
    fn register(&self, key: HotKey) -> Result<(), String> {
        GlobalHotKeyManager::register(self, key).map_err(|error| reason(&error))
    }

    fn unregister(&self, key: HotKey) -> Result<(), String> {
        GlobalHotKeyManager::unregister(self, key).map_err(|error| reason(&error))
    }
}

/// Why macOS said no. The library's own text prints its data structures.
fn reason(error: &global_hotkey::Error) -> String {
    use global_hotkey::Error;
    match error {
        Error::AlreadyRegistered(_) => "it is already in use elsewhere".into(),
        Error::FailedToUnRegister(_) => "it could not be released".into(),
        other => other.to_string(),
    }
}

struct Binding {
    key: HotKey,
    /// Whether pressing it is heard; not so while paused or after a failure.
    live: bool,
}

/// Which name has which combination, and the rules for changing that.
struct Table<R> {
    registrar: R,
    bound: BTreeMap<String, Binding>,
    paused: bool,
}

impl<R: Registrar> Table<R> {
    fn new(registrar: R) -> Self {
        Self {
            registrar,
            bound: BTreeMap::new(),
            paused: false,
        }
    }

    fn set(&mut self, name: &str, mut key: HotKey) -> Result<(), ShortcutError> {
        // Holding a shortcut down must report it once.
        key.repeat = false;
        if let Some((other, _)) = self
            .bound
            .iter()
            .find(|(other, binding)| binding.key == key && other.as_str() != name)
        {
            return Err(ShortcutError::InUse(other.clone()));
        }
        let old = self.bound.get(name);
        if old.is_some_and(|old| old.key == key && (old.live || self.paused)) {
            return Ok(());
        }
        let old = old.filter(|old| old.live).map(|old| old.key);

        // Registering before releasing the old one keeps it working if macOS says no.
        self.registrar
            .register(key)
            .map_err(ShortcutError::Refused)?;
        // While paused the new one was only registered to find out whether macOS accepts it.
        let unwanted = if self.paused { Some(key) } else { old };
        let released = unwanted.map_or(Ok(()), |unwanted| self.registrar.unregister(unwanted));
        let binding = Binding {
            key,
            live: !self.paused,
        };
        self.bound.insert(name.to_owned(), binding);
        released.map_err(|_| ShortcutError::NotReleased(vec![name.to_owned()]))
    }

    fn remove(&mut self, name: &str) -> Result<(), ShortcutError> {
        // Forgotten whatever macOS answers, so that a later resume cannot bring it back.
        match self.bound.remove(name) {
            Some(binding) if binding.live => self
                .registrar
                .unregister(binding.key)
                .map_err(|_| ShortcutError::NotReleased(vec![name.to_owned()])),
            Some(_) | None => Ok(()),
        }
    }

    fn pause(&mut self) -> Result<(), ShortcutError> {
        self.paused = true;
        let mut failed = Vec::new();
        for (name, binding) in self.bound.iter_mut().filter(|(_, binding)| binding.live) {
            // The library forgets a shortcut even when macOS fails to release it.
            binding.live = false;
            if self.registrar.unregister(binding.key).is_err() {
                failed.push(name.clone());
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(ShortcutError::NotReleased(failed))
        }
    }

    fn resume(&mut self) -> Result<(), ShortcutError> {
        self.paused = false;
        let mut failed = Vec::new();
        for (name, binding) in self.bound.iter_mut().filter(|(_, binding)| !binding.live) {
            match self.registrar.register(binding.key) {
                Ok(()) => binding.live = true,
                Err(_) => failed.push(name.clone()),
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(ShortcutError::NotResumed(failed))
        }
    }

    /// The name to report for an event, if it is a shortcut going down.
    fn pressed(&self, event: GlobalHotKeyEvent) -> Option<&str> {
        if self.paused || event.state != HotKeyState::Pressed {
            return None;
        }
        self.bound
            .iter()
            .find(|(_, binding)| binding.live && binding.key.id() == event.id)
            .map(|(name, _)| name.as_str())
    }
}

type Listener = Rc<dyn Fn(GlobalHotKeyEvent)>;

thread_local! {
    /// What handles events, on the main thread, where macOS delivers them.
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

/// The app's global shortcuts, each known by a name.
pub struct Shortcuts {
    table: Rc<RefCell<Table<GlobalHotKeyManager>>>,
}

debug_name_only!(Shortcuts);

impl Shortcuts {
    /// Starts listening; `on_press` is told the name of each shortcut pressed.
    ///
    /// # Errors
    /// When macOS does not let shortcuts be set up.
    pub fn new(
        _mtm: MainThreadMarker,
        on_press: impl Fn(&str) + 'static,
    ) -> Result<Self, ShortcutError> {
        let manager = GlobalHotKeyManager::new()
            .map_err(|error| ShortcutError::Unavailable(error.to_string()))?;
        let table = Rc::new(RefCell::new(Table::new(manager)));
        let weak = Rc::downgrade(&table);
        let listener: Listener = Rc::new(move |event| {
            let Some(table) = weak.upgrade() else { return };
            // The borrow ends here, so `on_press` may change the shortcuts.
            let name = table.borrow().pressed(event).map(str::to_owned);
            if let Some(name) = name {
                on_press(&name);
            }
        });
        LISTENER.set(Some(listener));
        // The library accepts one handler per process, so it looks the listener up each time.
        GlobalHotKeyEvent::set_event_handler(Some(|event| {
            if let Some(listener) = LISTENER.with_borrow(Clone::clone) {
                listener(event);
            }
        }));
        Ok(Self { table })
    }

    /// Gives a name a combination, replacing the one it had.
    ///
    /// # Errors
    /// When the combination cannot be used, the old one stays as it was. With
    /// [`ShortcutError::NotReleased`] the new one has been taken all the same.
    pub fn set(&mut self, name: &str, key: HotKey) -> Result<(), ShortcutError> {
        self.table.borrow_mut().set(name, key)
    }

    /// Forgets a name and releases its combination.
    ///
    /// # Errors
    /// When macOS does not release it; the name is forgotten all the same.
    pub fn remove(&mut self, name: &str) -> Result<(), ShortcutError> {
        self.table.borrow_mut().remove(name)
    }

    /// Releases every combination, so Settings can record one.
    ///
    /// # Errors
    /// Names the shortcuts macOS did not release.
    pub fn pause(&mut self) -> Result<(), ShortcutError> {
        self.table.borrow_mut().pause()
    }

    /// Registers the combinations again.
    ///
    /// # Errors
    /// Names the shortcuts that no longer work.
    pub fn resume(&mut self) -> Result<(), ShortcutError> {
        self.table.borrow_mut().resume()
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    /// Stands in for macOS: remembers what is registered and refuses on request.
    #[derive(Default)]
    struct Fake {
        registered: RefCell<Vec<HotKey>>,
        taken: RefCell<Vec<HotKey>>,
        stuck: RefCell<Vec<HotKey>>,
    }

    impl Registrar for Fake {
        fn register(&self, key: HotKey) -> Result<(), String> {
            if self.taken.borrow().contains(&key) || self.registered.borrow().contains(&key) {
                return Err("taken".into());
            }
            self.registered.borrow_mut().push(key);
            Ok(())
        }

        // As the library does, forgets the key even when macOS fails to release it.
        fn unregister(&self, key: HotKey) -> Result<(), String> {
            self.registered.borrow_mut().retain(|k| *k != key);
            if self.stuck.borrow().contains(&key) {
                return Err("stuck".into());
            }
            Ok(())
        }
    }

    fn table() -> Table<Fake> {
        Table::new(Fake::default())
    }

    fn key(text: &str) -> HotKey {
        parse(text).unwrap()
    }

    fn registered(table: &Table<Fake>) -> Vec<HotKey> {
        table.registrar.registered.borrow().clone()
    }

    fn event(key: HotKey, state: HotKeyState) -> GlobalHotKeyEvent {
        GlobalHotKeyEvent {
            id: key.id(),
            state,
        }
    }

    fn pressed(table: &Table<Fake>, key: HotKey) -> Option<&str> {
        table.pressed(event(key, HotKeyState::Pressed))
    }

    #[test]
    fn displays_in_the_macos_order() {
        assert_eq!(display(&key("ctrl+shift+KeyM")), "⌃⇧M");
        assert_eq!(display(&key("cmd+shift+alt+ctrl+KeyA")), "⌃⌥⇧⌘A");
    }

    #[test]
    fn displays_readable_names_for_other_keys() {
        for (text, shown) in [
            ("ctrl+Space", "⌃Space"),
            ("ctrl+Enter", "⌃Return"),
            ("ctrl+Escape", "⌃Esc"),
            ("ctrl+Backspace", "⌃Delete"),
            ("ctrl+Delete", "⌃Forward Delete"),
            ("ctrl+ArrowUp", "⌃↑"),
            ("ctrl+ArrowDown", "⌃↓"),
            ("ctrl+ArrowLeft", "⌃←"),
            ("ctrl+ArrowRight", "⌃→"),
            ("ctrl+PageUp", "⌃Page Up"),
            ("ctrl+PageDown", "⌃Page Down"),
            ("cmd+F12", "⌘F12"),
            ("cmd+Digit5", "⌘5"),
            ("cmd+Minus", "⌘-"),
            ("cmd+Equal", "⌘="),
            ("cmd+BracketLeft", "⌘["),
            ("cmd+BracketRight", "⌘]"),
            ("cmd+Backslash", "⌘\\"),
            ("cmd+Semicolon", "⌘;"),
            ("cmd+Quote", "⌘'"),
            ("cmd+Comma", "⌘,"),
            ("cmd+Period", "⌘."),
            ("cmd+Slash", "⌘/"),
            ("cmd+Backquote", "⌘`"),
        ] {
            assert_eq!(display(&key(text)), shown, "{text}");
        }
    }

    #[test]
    fn a_shortcut_needs_command_control_or_option() {
        for text in ["shift+KeyM", "KeyM", "F5"] {
            assert_eq!(parse(text), Err(ShortcutError::NeedsModifier), "{text}");
        }
        for text in ["cmd+KeyM", "ctrl+KeyM", "alt+KeyM"] {
            assert!(parse(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn a_press_becomes_the_combination_it_shows() {
        let all = Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT | Modifiers::META;
        for (code, modifiers, shown) in [
            (46, Modifiers::CONTROL | Modifiers::SHIFT, "⌃⇧M"),
            (0, all, "⌃⌥⇧⌘A"),
            (18, Modifiers::ALT, "⌥1"),
            (111, Modifiers::META, "⌘F12"),
            (126, Modifiers::CONTROL, "⌃↑"),
        ] {
            assert_eq!(display(&from_press(code, modifiers).unwrap()), shown);
        }
    }

    #[test]
    fn every_key_that_can_be_recorded_can_be_saved_and_read_again() {
        assert_eq!(KEYS.len(), 100);
        for &(code, _) in KEYS {
            let recorded = from_press(code, Modifiers::CONTROL | Modifiers::SHIFT).unwrap();
            assert_eq!(parse(&recorded.to_string()), Ok(recorded), "{code}");
        }
    }

    #[test]
    fn a_press_without_a_modifier_or_of_a_media_key_is_refused() {
        assert_eq!(
            from_press(46, Modifiers::SHIFT),
            Err(ShortcutError::NeedsModifier)
        );
        let volume_up = 0x48;
        assert_eq!(
            from_press(volume_up, Modifiers::CONTROL),
            Err(ShortcutError::Unrecognized)
        );
    }

    #[test]
    fn a_combination_taken_elsewhere_is_explained_in_plain_words() {
        let error = global_hotkey::Error::AlreadyRegistered(key("ctrl+KeyM"));
        assert_eq!(
            ShortcutError::Refused(reason(&error)).to_string(),
            "macOS refused the shortcut: it is already in use elsewhere"
        );
        let error = global_hotkey::Error::FailedToUnRegister(key("ctrl+KeyM"));
        assert!(!reason(&error).contains("HotKey"));
    }

    #[test]
    fn unrecognized_text_is_refused() {
        for text in ["", "ctrl+", "ctrl+shift", "ctrl+Nope", "KeyM+ctrl"] {
            assert_eq!(parse(text), Err(ShortcutError::Unrecognized), "{text}");
        }
    }

    #[test]
    fn a_combination_used_by_another_name_is_refused() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        assert_eq!(
            table.set("refine", key("ctrl+KeyM")),
            Err(ShortcutError::InUse("dictation".into()))
        );
        assert_eq!(pressed(&table, key("ctrl+KeyM")), Some("dictation"));
    }

    #[test]
    fn setting_the_same_combination_again_succeeds() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        assert_eq!(registered(&table), [key("ctrl+KeyM")]);
    }

    #[test]
    fn a_new_combination_replaces_the_old_one() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.set("dictation", key("ctrl+KeyD")).unwrap();
        assert_eq!(registered(&table), [key("ctrl+KeyD")]);
        assert_eq!(pressed(&table, key("ctrl+KeyD")), Some("dictation"));
        assert_eq!(pressed(&table, key("ctrl+KeyM")), None);
    }

    #[test]
    fn a_refused_combination_leaves_the_old_one_working() {
        for paused in [false, true] {
            let mut table = table();
            table.set("dictation", key("ctrl+KeyM")).unwrap();
            table.registrar.taken.borrow_mut().push(key("ctrl+KeyD"));
            if paused {
                table.pause().unwrap();
            }
            assert_eq!(
                table.set("dictation", key("ctrl+KeyD")),
                Err(ShortcutError::Refused("taken".into()))
            );
            table.resume().unwrap();
            assert_eq!(registered(&table), [key("ctrl+KeyM")]);
            assert_eq!(pressed(&table, key("ctrl+KeyM")), Some("dictation"));
        }
    }

    #[test]
    fn a_new_combination_is_kept_when_the_old_one_cannot_be_released() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.registrar.stuck.borrow_mut().push(key("ctrl+KeyM"));
        assert_eq!(
            table.set("dictation", key("ctrl+KeyD")),
            Err(ShortcutError::NotReleased(vec!["dictation".into()]))
        );
        assert_eq!(registered(&table), [key("ctrl+KeyD")]);
        assert_eq!(pressed(&table, key("ctrl+KeyD")), Some("dictation"));
        assert_eq!(pressed(&table, key("ctrl+KeyM")), None);
    }

    #[test]
    fn a_combination_accepted_while_paused_is_kept_when_it_cannot_be_released() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.pause().unwrap();
        table.registrar.stuck.borrow_mut().push(key("ctrl+KeyD"));
        assert_eq!(
            table.set("dictation", key("ctrl+KeyD")),
            Err(ShortcutError::NotReleased(vec!["dictation".into()]))
        );
        table.resume().unwrap();
        assert_eq!(registered(&table), [key("ctrl+KeyD")]);
        assert_eq!(pressed(&table, key("ctrl+KeyD")), Some("dictation"));
    }

    #[test]
    fn only_key_down_is_reported() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        assert_eq!(
            table.pressed(event(key("ctrl+KeyM"), HotKeyState::Released)),
            None
        );
    }

    #[test]
    fn holding_a_shortcut_is_not_repeated() {
        let mut table = table();
        let mut repeating = key("ctrl+KeyM");
        repeating.repeat = true;
        table.set("dictation", repeating).unwrap();
        assert!(!registered(&table)[0].repeat);
    }

    #[test]
    fn a_removed_shortcut_is_released_and_free_again() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.remove("dictation").unwrap();
        table.remove("unknown").unwrap();
        assert_eq!(registered(&table), []);
        assert_eq!(pressed(&table, key("ctrl+KeyM")), None);
        table.set("refine", key("ctrl+KeyM")).unwrap();
    }

    #[test]
    fn a_shortcut_that_cannot_be_released_is_still_removed() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.registrar.stuck.borrow_mut().push(key("ctrl+KeyM"));
        assert_eq!(
            table.remove("dictation"),
            Err(ShortcutError::NotReleased(vec!["dictation".into()]))
        );
        table.pause().unwrap();
        table.resume().unwrap();
        assert_eq!(registered(&table), []);
        table.set("refine", key("ctrl+KeyM")).unwrap();
        assert_eq!(pressed(&table, key("ctrl+KeyM")), Some("refine"));
    }

    #[test]
    fn pause_releases_everything_and_resume_restores_it() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.pause().unwrap();
        assert_eq!(registered(&table), []);
        assert_eq!(pressed(&table, key("ctrl+KeyM")), None);
        table.resume().unwrap();
        assert_eq!(pressed(&table, key("ctrl+KeyM")), Some("dictation"));
        assert_eq!(registered(&table), [key("ctrl+KeyM")]);
    }

    #[test]
    fn a_combination_set_while_paused_takes_effect_on_resume() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.pause().unwrap();
        table.set("dictation", key("ctrl+KeyD")).unwrap();
        table.set("refine", key("ctrl+KeyR")).unwrap();
        assert_eq!(registered(&table), []);
        table.resume().unwrap();
        assert_eq!(registered(&table), [key("ctrl+KeyD"), key("ctrl+KeyR")]);
    }

    #[test]
    fn resume_names_what_it_could_not_register_and_it_can_be_set_again() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.set("refine", key("ctrl+KeyR")).unwrap();
        table.pause().unwrap();
        table.registrar.taken.borrow_mut().push(key("ctrl+KeyM"));
        assert_eq!(
            table.resume(),
            Err(ShortcutError::NotResumed(vec!["dictation".into()]))
        );
        assert_eq!(registered(&table), [key("ctrl+KeyR")]);
        assert_eq!(pressed(&table, key("ctrl+KeyM")), None);

        table.registrar.taken.borrow_mut().clear();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        assert_eq!(pressed(&table, key("ctrl+KeyM")), Some("dictation"));
        assert_eq!(registered(&table).len(), 2);
    }

    #[test]
    fn a_shortcut_not_released_on_pause_is_registered_again_on_resume() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.registrar.stuck.borrow_mut().push(key("ctrl+KeyM"));
        assert_eq!(
            table.pause(),
            Err(ShortcutError::NotReleased(vec!["dictation".into()]))
        );
        table.resume().unwrap();
        assert_eq!(registered(&table), [key("ctrl+KeyM")]);
        assert_eq!(pressed(&table, key("ctrl+KeyM")), Some("dictation"));
    }

    #[test]
    fn resume_reports_a_shortcut_that_stayed_taken_after_a_failed_release() {
        let mut table = table();
        table.set("dictation", key("ctrl+KeyM")).unwrap();
        table.registrar.stuck.borrow_mut().push(key("ctrl+KeyM"));
        table.registrar.taken.borrow_mut().push(key("ctrl+KeyM"));
        assert!(table.pause().is_err());
        assert_eq!(
            table.resume(),
            Err(ShortcutError::NotResumed(vec!["dictation".into()]))
        );
    }
}
