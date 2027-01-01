//! The status item with its menu, and the hidden main menu.

use global_hotkey::hotkey::{HotKey, Modifiers};
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSEventModifierFlags, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSData, NSObject, NSString, ns_string};

use crate::prompts::Prompt;
use crate::shortcuts::{self, DICTATION, TRANSLATION, key_name};

/// What the owner can ask Micropop to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Start dictating.
    Dictate,
    /// Start a conversation with the prompt at this place.
    Converse(usize),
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

fn menu_items() -> [(&'static str, Command); 6] {
    [
        ("Dictate", Command::Dictate),
        ("Translate", Command::Translate),
        ("History", Command::History),
        ("Settings", Command::Settings),
        ("About Micropop", Command::About),
        ("Quit", Command::Quit),
    ]
}

/// The message a status menu item sends to [`MenuTarget`].
fn action(command: Command) -> Sel {
    match command {
        Command::Dictate => sel!(dictate:),
        Command::Converse(_) => sel!(converse:),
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
        Command::Dictate | Command::Translate | Command::Converse(_) | Command::About => "",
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

        #[unsafe(method(converse:))]
        fn converse(&self, sender: &NSMenuItem) {
            if let Ok(place) = usize::try_from(sender.tag()) {
                (self.ivars())(Command::Converse(place));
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
    dictate: Option<Retained<NSMenuItem>>,
    translate: Option<Retained<NSMenuItem>>,
    /// The menu of prompts, and the item it hangs from.
    prompts: (Retained<NSMenuItem>, Retained<NSMenu>),
    // Menu items hold their target weakly.
    target: Retained<MenuTarget>,
}

impl MenuBar {
    /// Shows the status item and installs the main menu; chosen commands go to `on_command`.
    pub(crate) fn new(mtm: MainThreadMarker, on_command: fn(Command)) -> Self {
        let target = MenuTarget::new(mtm, on_command);
        install_main_menu(mtm, &target);
        let status_item = status_item(mtm, &target);
        let [dictate, translate] = [Command::Dictate, Command::Translate].map(|wanted| {
            let menu = status_item.menu(mtm)?;
            let place = menu_items()
                .iter()
                .position(|(_, command)| *command == wanted)?;
            menu.itemAtIndex(place.try_into().ok()?)
        });
        let conversation = NSMenuItem::new(mtm);
        conversation.setTitle(ns_string!("New Conversation"));
        let prompts = NSMenu::new(mtm);
        conversation.setSubmenu(Some(&prompts));
        if let Some(menu) = status_item.menu(mtm) {
            // Right below Dictate.
            menu.insertItem_atIndex(&conversation, 1);
        }
        Self {
            _status_item: status_item,
            dictate,
            translate,
            prompts: (conversation, prompts),
            target,
        }
    }

    /// Offers these prompts under New Conversation, with their shortcuts.
    pub(crate) fn show_prompts(&self, prompts: &[Prompt]) {
        let (conversation, menu) = &self.prompts;
        menu.removeAllItems();
        for (place, prompt) in prompts.iter().enumerate() {
            let command = Command::Converse(place);
            let item = command_item(menu.mtm(), prompt.title(), command, &self.target);
            item.setTag(place.try_into().unwrap_or(-1));
            let shortcut = prompt.shortcut.as_ref();
            if let Some(shortcut) = shortcut.and_then(|text| shortcuts::parse(text).ok()) {
                show_beside(&item, &shortcut);
            }
            menu.addItem(&item);
        }
        conversation.setHidden(prompts.is_empty());
    }

    /// Shows the shortcut of this name beside what it does.
    pub(crate) fn show_shortcut(&self, name: &str, shortcut: &HotKey) {
        let item = match name {
            DICTATION => &self.dictate,
            TRANSLATION => &self.translate,
            _ => return,
        };
        if let Some(item) = item {
            show_beside(item, shortcut);
        }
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

fn status_item(mtm: MainThreadMarker, target: &MenuTarget) -> Retained<NSStatusItem> {
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        if let Some(image) = menu_bar_image() {
            button.setImage(Some(&image));
        } else {
            // A title keeps the app reachable without the image.
            button.setTitle(ns_string!("m"));
            button.setAccessibilityLabel(Some(ns_string!("Micropop")));
        }
    }

    let menu = NSMenu::new(mtm);
    for (title, command) in menu_items() {
        menu.addItem(&command_item(mtm, title, command, target));
    }
    item.setMenu(Some(&menu));
    item
}

/// The "m" with a sparkle that `packaging/icon.swift` draws, in the menu bar's text color.
fn menu_bar_image() -> Option<Retained<NSImage>> {
    let pdf = NSData::with_bytes(include_bytes!("../../packaging/menu-bar-icon.pdf"));
    let image = NSImage::initWithData(NSImage::alloc(), &pdf)?;
    image.setTemplate(true);
    image.setAccessibilityDescription(Some(ns_string!("Micropop")));
    Some(image)
}

/// The main menu is never visible for a menu bar app, but its shortcuts reach text fields.
fn install_main_menu(mtm: MainThreadMarker, target: &MenuTarget) {
    let edit = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Edit"));
    for (title, action, key) in main_menu_items() {
        // Without a target, the action goes to whichever view has focus.
        edit.addItem(&menu_item(mtm, title, action, key));
    }
    // Never seen either, so these need no menu of their own.
    for (title, command) in menu_items() {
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
    use objc2::ClassType;

    use super::*;
    use crate::shortcuts::parse;

    #[test]
    fn status_menu_offers_every_command_in_order() {
        assert_eq!(
            menu_items(),
            [
                ("Dictate", Command::Dictate),
                ("Translate", Command::Translate),
                ("History", Command::History),
                ("Settings", Command::Settings),
                ("About Micropop", Command::About),
                ("Quit", Command::Quit),
            ]
        );
    }

    #[test]
    fn settings_history_and_quit_have_keys_that_editing_does_not_use() {
        assert_eq!(command_key(Command::Settings), ",");
        assert_eq!(command_key(Command::History), "h");
        assert_eq!(command_key(Command::Quit), "q");
        for (_, _, key) in main_menu_items() {
            assert!(![",", "h", "q"].contains(&key));
        }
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
    fn main_menu_has_the_standard_editing_shortcuts_and_close() {
        let shortcuts = main_menu_items().map(|(_, action, key)| (action, key.to_string()));

        assert_eq!(
            shortcuts,
            [
                (sel!(undo:), "z".to_owned()),
                (sel!(redo:), "Z".to_owned()),
                (sel!(cut:), "x".to_owned()),
                (sel!(copy:), "c".to_owned()),
                (sel!(paste:), "v".to_owned()),
                (sel!(selectAll:), "a".to_owned()),
                (sel!(performClose:), "w".to_owned()),
            ]
        );
    }

    #[test]
    fn menu_bar_image_is_the_apps_own_18_point_template_named_micropop() {
        let image = menu_bar_image().expect("the embedded image loads");

        let size = image.size();
        assert_eq!((size.width, size.height), (18.0, 18.0));
        assert!(image.isTemplate());
        let description = image
            .accessibilityDescription()
            .map(|text| text.to_string());
        assert_eq!(description.as_deref(), Some("Micropop"));
    }

    #[test]
    fn every_status_menu_action_is_handled_by_its_target() {
        for (title, command) in menu_items() {
            assert!(MenuTarget::class().responds_to(action(command)), "{title}");
        }
    }
}
