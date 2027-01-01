//! The status item with its menu, and the hidden main menu.

use std::cell::RefCell;

use global_hotkey::hotkey::{HotKey, Modifiers};
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSString, ns_string};

use super::logo;
use crate::prompts::Prompt;
use crate::shortcuts::{self, DICTATION, TRANSLATION, key_name};

/// What the owner can ask Micropop to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Start dictating.
    Dictate,
    /// Open the prompt at this place.
    Prompt(usize),
    /// Open a translation.
    Translate,
    /// Show what is in History.
    History,
    /// Change the settings.
    Settings,
    /// Show what Micropop is, its version and its author.
    About,
    /// Leave the app.
    Quit,
}

/// What the menu offers, in groups with a line between them. The prompts follow the first.
const MENU: [&[(&str, Command)]; 3] = [
    &[
        ("Dictate", Command::Dictate),
        ("Translate", Command::Translate),
    ],
    &[
        ("History", Command::History),
        ("Settings…", Command::Settings),
    ],
    &[
        ("About Micropop", Command::About),
        ("Quit Micropop", Command::Quit),
    ],
];

/// Leaves room between a title and its shortcut.
const MENU_WIDTH: f64 = 260.0;

/// The message a status menu item sends to [`MenuTarget`].
fn action(command: Command) -> Sel {
    match command {
        Command::Dictate => sel!(dictate:),
        Command::Prompt(_) => sel!(prompt:),
        Command::Translate => sel!(translate:),
        Command::History => sel!(history:),
        Command::Settings => sel!(settings:),
        Command::About => sel!(about:),
        Command::Quit => sel!(quit:),
    }
}

/// The key that, with Command, does this while Micropop has the keyboard; empty for none.
fn command_key(command: Command) -> &'static str {
    match command {
        Command::Settings => ",",
        // Elsewhere it hides the app, which Micropop does not offer.
        Command::History => "h",
        Command::Quit => "q",
        // Their shortcuts are global and can be changed; see `MenuBar::show_shortcut`.
        Command::Dictate | Command::Translate | Command::Prompt(_) | Command::About => "",
    }
}

/// Title, action and Command-key shortcut; an upper-case key also needs Shift.
fn main_menu_items() -> [(&'static str, Sel, &'static str); 7] {
    [
        ("Undo", sel!(undo:), "z"),
        ("Redo", sel!(redo:), "Z"),
        ("Cut", sel!(cut:), "x"),
        ("Copy", sel!(copy:), "c"),
        ("Paste", sel!(paste:), "v"),
        ("Select All", sel!(selectAll:), "a"),
        // Not editing, but the menu is never seen, so it needs no menu of its own.
        ("Close", sel!(performClose:), "w"),
    ]
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and MenuTarget does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = fn(Command)]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(dictate:))]
        fn dictate(&self, _sender: &NSMenuItem) {
            (self.ivars())(Command::Dictate);
        }

        #[unsafe(method(translate:))]
        fn translate(&self, _sender: &NSMenuItem) {
            (self.ivars())(Command::Translate);
        }

        #[unsafe(method(prompt:))]
        fn prompt(&self, sender: &NSMenuItem) {
            if let Ok(place) = usize::try_from(sender.tag()) {
                (self.ivars())(Command::Prompt(place));
            }
        }

        #[unsafe(method(history:))]
        fn history(&self, _sender: &NSMenuItem) {
            (self.ivars())(Command::History);
        }

        #[unsafe(method(settings:))]
        fn settings(&self, _sender: &NSMenuItem) {
            (self.ivars())(Command::Settings);
        }

        #[unsafe(method(about:))]
        fn about(&self, _sender: &NSMenuItem) {
            (self.ivars())(Command::About);
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &NSMenuItem) {
            (self.ivars())(Command::Quit);
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker, on_command: fn(Command)) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(on_command);
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// Micropop's menus, which last as long as this value.
pub(crate) struct MenuBar {
    _status_item: Retained<NSStatusItem>,
    menu: StatusMenu,
}

impl MenuBar {
    /// Shows the status item and installs the main menu; chosen commands go to `on_command`.
    pub(crate) fn new(mtm: MainThreadMarker, on_command: fn(Command)) -> Self {
        let menu = StatusMenu::new(mtm, on_command);
        install_main_menu(mtm, &menu.target);
        let status_item = status_item(mtm);
        status_item.setMenu(Some(menu.view()));
        Self {
            _status_item: status_item,
            menu,
        }
    }

    /// Offers these prompts, with their shortcuts.
    pub(crate) fn show_prompts(&self, prompts: &[Prompt]) {
        self.menu.show_prompts(prompts);
    }

    /// Shows the shortcut of this name beside what it does.
    pub(crate) fn show_shortcut(&self, name: &str, shortcut: &HotKey) {
        self.menu.show_shortcut(name, shortcut);
    }
}

/// The menu of the status item.
pub struct StatusMenu {
    view: Retained<NSMenu>,
    /// The line and the heading above the prompts, hidden without any.
    above_prompts: [Retained<NSMenuItem>; 2],
    prompts: RefCell<Vec<Retained<NSMenuItem>>>,
    // Menu items hold their target weakly.
    target: Retained<MenuTarget>,
}

impl StatusMenu {
    /// A menu whose chosen commands go to `on_command`.
    #[must_use]
    pub fn new(mtm: MainThreadMarker, on_command: fn(Command)) -> Self {
        let target = MenuTarget::new(mtm, on_command);
        let view = NSMenu::new(mtm);
        view.setMinimumWidth(MENU_WIDTH);
        let above_prompts = [
            NSMenuItem::separatorItem(mtm),
            NSMenuItem::sectionHeaderWithTitle(ns_string!("Prompts"), mtm),
        ];
        for (place, group) in MENU.iter().enumerate() {
            if place > 0 {
                view.addItem(&NSMenuItem::separatorItem(mtm));
            }
            for (title, command) in *group {
                view.addItem(&command_item(mtm, title, *command, &target));
            }
            if place == 0 {
                for item in &above_prompts {
                    item.setHidden(true);
                    view.addItem(item);
                }
            }
        }
        Self {
            view,
            above_prompts,
            prompts: RefCell::default(),
            target,
        }
    }

    /// Offers these prompts, with their shortcuts.
    pub fn show_prompts(&self, prompts: &[Prompt]) {
        for old in self.prompts.take() {
            self.view.removeItem(&old);
        }
        let [_, heading] = &self.above_prompts;
        let mut below = self.view.indexOfItem(heading);
        let mut items = Vec::new();
        for (place, prompt) in prompts.iter().enumerate() {
            let command = Command::Prompt(place);
            let item = command_item(self.view.mtm(), prompt.title(), command, &self.target);
            item.setTag(place.try_into().unwrap_or(-1));
            let shortcut = prompt.shortcut.as_ref();
            if let Some(shortcut) = shortcut.and_then(|text| shortcuts::parse(text).ok()) {
                show_beside(&item, &shortcut);
            }
            below += 1;
            self.view.insertItem_atIndex(&item, below);
            items.push(item);
        }
        self.prompts.replace(items);
        for item in &self.above_prompts {
            item.setHidden(prompts.is_empty());
        }
    }

    /// Shows the shortcut of this name beside what it does.
    pub fn show_shortcut(&self, name: &str, shortcut: &HotKey) {
        let command = match name {
            DICTATION => Command::Dictate,
            TRANSLATION => Command::Translate,
            _ => return,
        };
        // SAFETY: the action is only compared.
        let place = unsafe {
            self.view
                .indexOfItemWithTarget_andAction(Some(&self.target), Some(action(command)))
        };
        if let Some(item) = self.view.itemAtIndex(place) {
            show_beside(&item, shortcut);
        }
    }

    /// The menu itself.
    #[must_use]
    pub fn view(&self) -> &NSMenu {
        &self.view
    }
}

fn show_beside(item: &NSMenuItem, shortcut: &HotKey) {
    let (key, modifiers) =
        key_equivalent(shortcut).unwrap_or((String::new(), NSEventModifierFlags::empty()));
    // Shown as in Settings, which goes by the position on a US keyboard.
    item.setAllowsAutomaticKeyEquivalentLocalization(false);
    item.setKeyEquivalent(&NSString::from_str(&key));
    item.setKeyEquivalentModifierMask(modifiers);
}

/// A shortcut as menus take it; `None` for a key that menus cannot show, such as on the keypad.
fn key_equivalent(shortcut: &HotKey) -> Option<(String, NSEventModifierFlags)> {
    let code = shortcut.key.to_string();
    let name = key_name(&code);
    let mut characters = name.chars();
    let key = match (code.as_str(), characters.next(), characters.next()) {
        ("Enter", ..) => '\r',
        ("Tab", ..) => '\t',
        ("Space", ..) => ' ',
        ("Escape", ..) => '\u{1b}',
        ("Backspace", ..) => '\u{8}',
        // From here on, the function keys that NSEvent.h names.
        ("Delete", ..) => '\u{f728}',
        ("ArrowUp", ..) => '\u{f700}',
        ("ArrowDown", ..) => '\u{f701}',
        ("ArrowLeft", ..) => '\u{f702}',
        ("ArrowRight", ..) => '\u{f703}',
        ("Home", ..) => '\u{f729}',
        ("End", ..) => '\u{f72b}',
        ("PageUp", ..) => '\u{f72c}',
        ("PageDown", ..) => '\u{f72d}',
        ("Help", ..) => '\u{f746}',
        // A capital would add Shift.
        (_, Some(character), None) => character.to_ascii_lowercase(),
        (_, Some('F'), Some(_)) => char::from_u32(0xf703 + name[1..].parse::<u32>().ok()?)?,
        _ => return None,
    };
    let modifiers = [
        (Modifiers::CONTROL, NSEventModifierFlags::Control),
        (Modifiers::ALT, NSEventModifierFlags::Option),
        (Modifiers::SHIFT, NSEventModifierFlags::Shift),
        (Modifiers::META, NSEventModifierFlags::Command),
    ]
    .into_iter()
    .filter(|(modifier, _)| shortcut.mods.contains(*modifier))
    .fold(NSEventModifierFlags::empty(), |all, (_, flag)| all | flag);
    Some((key.to_string(), modifiers))
}

fn status_item(mtm: MainThreadMarker) -> Retained<NSStatusItem> {
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        if let Some(image) = logo::image() {
            button.setImage(Some(&image));
        } else {
            // A title keeps the app reachable without the image.
            button.setTitle(ns_string!("m"));
            button.setAccessibilityLabel(Some(ns_string!("Micropop")));
        }
    }
    item
}

/// The main menu is never visible for a menu bar app, but its shortcuts reach text fields.
fn install_main_menu(mtm: MainThreadMarker, target: &MenuTarget) {
    let edit = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Edit"));
    for (title, action, key) in main_menu_items() {
        // Without a target, the action goes to whichever view has focus.
        edit.addItem(&menu_item(mtm, title, action, key));
    }
    // Never seen either, so these need no menu of their own.
    for (title, command) in MENU.concat() {
        if !command_key(command).is_empty() {
            edit.addItem(&command_item(mtm, title, command, target));
        }
    }

    let edit_entry = NSMenuItem::new(mtm);
    edit_entry.setSubmenu(Some(&edit));
    let main = NSMenu::new(mtm);
    main.addItem(&edit_entry);
    NSApplication::sharedApplication(mtm).setMainMenu(Some(&main));
}

/// An item that sends its command to `target`, which `MenuBar` keeps alive.
fn command_item(
    mtm: MainThreadMarker,
    title: &str,
    command: Command,
    target: &MenuTarget,
) -> Retained<NSMenuItem> {
    let item = menu_item(mtm, title, action(command), command_key(command));
    // SAFETY: `target` implements every selector `action` returns.
    unsafe { item.setTarget(Some(target)) };
    item
}

fn menu_item(mtm: MainThreadMarker, title: &str, action: Sel, key: &str) -> Retained<NSMenuItem> {
    // SAFETY: every action passed here takes one argument, the sender, as menu items send it.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use objc2::ClassType;

    use super::*;
    use crate::shortcuts::parse;

    #[test]
    fn no_command_takes_a_key_that_editing_or_another_command_needs() {
        let editing = main_menu_items().map(|(_, _, key)| key);
        let commands = MENU.concat().into_iter().map(|(_, one)| command_key(one));
        let mut keys: Vec<_> = editing.into_iter().chain(commands).collect();
        keys.retain(|key| !key.is_empty());
        for standard in ["z", "Z", "x", "c", "v", "a", "w", ",", "q"] {
            assert!(keys.contains(&standard), "{standard}");
        }
        let different: BTreeSet<_> = keys.iter().collect();
        assert_eq!(different.len(), keys.len(), "{keys:?}");
    }

    #[test]
    fn the_dictation_shortcut_is_shown_as_menus_write_it() {
        const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
        const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
        let shown = |text| key_equivalent(&parse(text).unwrap());
        for (text, key, modifiers) in [
            ("ctrl+shift+KeyM", "m", CONTROL | SHIFT),
            ("cmd+Digit5", "5", NSEventModifierFlags::Command),
            ("alt+Space", " ", NSEventModifierFlags::Option),
            ("ctrl+Slash", "/", CONTROL),
            ("ctrl+F1", "\u{f704}", CONTROL),
            ("ctrl+F12", "\u{f70f}", CONTROL),
            ("ctrl+ArrowUp", "\u{f700}", CONTROL),
            ("ctrl+KeyF", "f", CONTROL),
        ] {
            assert_eq!(shown(text), Some((key.to_owned(), modifiers)), "{text}");
        }
        assert_eq!(shown("ctrl+Numpad5"), None);
    }

    #[test]
    fn every_status_menu_action_is_handled_by_its_target() {
        for (title, command) in MENU.concat() {
            assert!(MenuTarget::class().responds_to(action(command)), "{title}");
        }
    }
}
