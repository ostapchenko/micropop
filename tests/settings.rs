//! The Settings window with real `AppKit` objects, on the main thread.
//!
//! The window is never visible and events go straight to it, so nothing reaches the screen, the
//! keyboard or the clipboard. Cut, copy and paste use the clipboard and are left to a check by
//! hand. Nothing here touches the Keychain, the settings database or a service.

#![allow(
    clippy::unwrap_used,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use global_hotkey::hotkey::Modifiers;
use micropop::secrets::ApiKey;
use micropop::services::{Choice, OptionKind, OptionSpec};
use micropop::settings::Settings;
use micropop::settings_model::{Action, Answer, ServiceInfo, SettingsModel};
use micropop::store::StoreError;
use micropop::ui::about_window::AboutWindow;
use micropop::ui::settings_window::SettingsWindow;
use objc2::rc::{Retained, Weak, autoreleasepool};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSButton, NSControlStateValueOn, NSEvent, NSEventModifierFlags,
    NSEventType, NSPopUpButton, NSSecureTextField, NSTextField, NSTextInputClient, NSTextView,
    NSWindow,
};
use objc2_foundation::NSString;
use support::{key_event, run_checks, show_unseen, views, with_window};

const D: u16 = 2;
const W: u16 = 13;
const SPACE: u16 = 49;
const ESCAPE: u16 = 53;

const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;

const SECRET: &str = "sk-secret";

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

/// Options no real service has, so that nothing can depend on one.
const TONE: OptionSpec = OptionSpec {
    id: "tone",
    label: "Tone",
    kind: OptionKind::One,
    choices: &[choice("dry", "Dry"), choice("warm", "Warm")],
    help: "",
};
const TOPICS: OptionSpec = OptionSpec {
    id: "topics",
    label: "Topics",
    kind: OptionKind::UpTo {
        max: 2,
        empty_label: "Anything",
    },
    choices: &[
        choice("a", "Art"),
        choice("b", "Biology"),
        choice("c", "Chess"),
    ],
    help: "Topics help.",
};

/// A window that is not on screen, with the settings behind it.
struct Fixture {
    settings: SettingsWindow,
    window: Retained<NSWindow>,
    model: SettingsModel,
    actions: Rc<RefCell<Vec<Action>>>,
}

impl Fixture {
    fn new(mtm: MainThreadMarker, loaded: Result<Settings, StoreError>, has_key: bool) -> Self {
        let service = |id, name, options| ServiceInfo { id, name, options };
        let mut model = SettingsModel::new(vec![
            service("deepgram", "First", &[TONE, TOPICS]),
            service("second", "Second", &[]),
        ]);
        model.loaded(loaded);
        model.open();
        model.answer(Answer::KeyFound {
            account: "stt.deepgram".into(),
            found: Ok(has_key),
        });

        let actions = Rc::<RefCell<Vec<Action>>>::default();
        let (settings, window) = with_window(mtm, || {
            let actions = Rc::clone(&actions);
            SettingsWindow::new(mtm, move |action| actions.borrow_mut().push(action))
        });
        let fixture = Self {
            settings,
            window,
            model,
            actions,
        };
        fixture.render();
        fixture
    }

    fn ready(mtm: MainThreadMarker, has_key: bool) -> Self {
        Self::new(mtm, Ok(Settings::default()), has_key)
    }

    fn render(&self) {
        self.settings.render(&self.model);
    }

    /// The actions sent since the last call.
    fn sent(&self) -> Vec<Action> {
        self.actions.take()
    }

    /// Carries out what was sent, as the app does.
    fn settle(&mut self) -> Vec<Action> {
        let actions = self.sent();
        for action in &actions {
            self.model.act(action.clone());
        }
        self.render();
        actions
    }

    fn field(&self) -> Retained<NSSecureTextField> {
        views(&self.window).remove(0)
    }

    /// The text view that edits the key field.
    fn editor(&self) -> Retained<NSTextView> {
        let field = self.field();
        if field.currentEditor().is_none() {
            assert!(self.window.makeFirstResponder(Some(&field)));
        }
        field
            .currentEditor()
            .unwrap()
            .downcast::<NSTextView>()
            .unwrap()
    }

    fn type_key(&self, text: &str) {
        let editor = self.editor();
        let range = editor.selectedRange();
        // SAFETY: the text is a string, which this method takes.
        unsafe { editor.insertText_replacementRange(&NSString::from_str(text), range) };
    }

    fn typed(&self) -> String {
        self.field().stringValue().to_string()
    }

    /// The visible button with this title.
    fn button(&self, title: &str) -> Retained<NSButton> {
        self.find_button(title).unwrap()
    }

    fn find_button(&self, title: &str) -> Option<Retained<NSButton>> {
        views::<NSButton>(&self.window).into_iter().find(|button| {
            !button.isHiddenOrHasHiddenAncestor() && button.title().to_string() == title
        })
    }

    fn click(&mut self, title: &str) -> Vec<Action> {
        // SAFETY: the sender may be anything, also nothing.
        unsafe { self.button(title).performClick(None) };
        self.settle()
    }

    /// The menu `VoiceOver` calls this.
    fn menu(&self, name: &str) -> Retained<NSPopUpButton> {
        views::<NSPopUpButton>(&self.window)
            .into_iter()
            .find(|menu| {
                menu.accessibilityLabel()
                    .is_some_and(|label| label.to_string() == name)
            })
            .unwrap()
    }

    /// Chooses from a menu, without opening it on screen.
    fn choose(&mut self, menu: &str, title: &str) -> Vec<Action> {
        let menu = self.menu(menu);
        menu.selectItemWithTitle(&NSString::from_str(title));
        // SAFETY: the menu's own action is sent to its own target.
        unsafe { menu.sendAction_to(menu.action(), menu.target().as_deref()) };
        self.settle()
    }

    fn event(
        &self,
        kind: NSEventType,
        code: u16,
        modifiers: NSEventModifierFlags,
    ) -> Retained<NSEvent> {
        let characters = if code == SPACE { " " } else { "" };
        key_event(&self.window, kind, code, characters, modifiers, false)
    }

    fn press(&self, code: u16, modifiers: NSEventModifierFlags) {
        self.window
            .sendEvent(&self.event(NSEventType::KeyDown, code, modifiers));
    }

    fn offer(&self, code: u16, modifiers: NSEventModifierFlags) -> bool {
        self.window
            .performKeyEquivalent(&self.event(NSEventType::KeyDown, code, modifiers))
    }

    fn shows(&self, text: &str) -> bool {
        views::<NSTextField>(&self.window).iter().any(|field| {
            !field.isHiddenOrHasHiddenAncestor() && field.stringValue().to_string().contains(text)
        })
    }
}

fn pick(value: &'static str) -> Action {
    Action::Pick {
        option: "topics",
        value,
    }
}

fn unpick(value: &'static str) -> Action {
    Action::Unpick {
        option: "topics",
        value,
    }
}

fn a_saved_key_shows_only_as_a_placeholder(mtm: MainThreadMarker) {
    let settings = Fixture::ready(mtm, true);
    let placeholder = settings.field().placeholderString().unwrap();
    assert_eq!(placeholder.to_string(), "Saved");
    assert_eq!(settings.typed(), "");
    assert!(settings.button("Test").isEnabled());
    assert!(!settings.button("Save").isEnabled());
}

fn typing_reports_an_edit_and_the_buttons_carry_the_key(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    settings.type_key(SECRET);
    assert_eq!(settings.settle(), [Action::EditKey { empty: false }]);
    assert!(settings.shows("Not saved yet"));

    let key = ApiKey::new(SECRET);
    assert_eq!(settings.click("Test"), [Action::TestKey(key.clone())]);
    assert_eq!(settings.typed(), SECRET);
    assert_eq!(settings.click("Save"), [Action::SaveKey(key)]);
}

fn once_saved_the_key_is_gone_from_the_field_and_undo_does_not_bring_it_back(
    mtm: MainThreadMarker,
) {
    let mut settings = Fixture::ready(mtm, false);
    settings.type_key(SECRET);
    settings.settle();
    settings.click("Save");
    settings.model.answer(Answer::KeySaved(Ok(())));
    settings.render();
    assert_eq!(settings.typed(), "");
    assert!(settings.shows("Key saved"));

    assert!(!settings.editor().undoManager().unwrap().canUndo());
}

fn delete_in_an_untouched_field_offers_to_remove_the_key(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, true);
    let editor = settings.editor();
    // SAFETY: the command is one of the text view's own, sent as key bindings send it.
    let () = unsafe { msg_send![&*editor, doCommandBySelector: sel!(deleteBackward:)] };
    assert_eq!(settings.settle(), [Action::EditKey { empty: true }]);
    assert!(settings.shows("Not removed yet"));
    assert_eq!(settings.click("Save"), [Action::SaveKey(ApiKey::new(""))]);
}

fn a_late_answer_does_not_disturb_typing(mtm: MainThreadMarker) {
    let settings = Fixture::ready(mtm, false);
    settings.type_key("abc");
    // The edit is still queued when something else renders.
    settings.render();
    assert_eq!(settings.typed(), "abc");
}

fn command_a_and_z_work_in_the_key_field(mtm: MainThreadMarker) {
    let settings = Fixture::ready(mtm, false);
    settings.type_key("abc");
    let app = NSApplication::sharedApplication(mtm);
    // The menu sends these to the first responder.
    let editor = settings.editor();
    // SAFETY: both actions take a sender, which may be nothing.
    unsafe {
        assert!(app.sendAction_to_from(sel!(selectAll:), Some(&editor), None));
    }
    assert_eq!(editor.selectedRange().length, 3);
    let undo = editor.undoManager().unwrap();
    assert!(undo.canUndo());
    undo.undo();
    assert_eq!(settings.typed(), "");
}

fn keys_are_recorded_only_while_recording(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    // Offered, not sent: nothing uses it, and macOS beeps for unused keys here.
    assert!(!settings.offer(D, CONTROL));
    assert_eq!(settings.sent(), []);

    assert_eq!(settings.click("Record"), [Action::Record]);
    assert!(settings.shows("Press the new shortcut"));
    let press = |code, modifiers| Action::Press { code, modifiers };
    assert!(settings.offer(D, CONTROL | NSEventModifierFlags::CapsLock));
    assert_eq!(settings.sent(), [press(D, Modifiers::CONTROL)]);
    let all = COMMAND | CONTROL | NSEventModifierFlags::Option | NSEventModifierFlags::Shift;
    assert!(settings.offer(W, all));
    let all = Modifiers::META | Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT;
    assert_eq!(settings.sent(), [press(W, all)]);

    // Even with the cursor in the key field, nothing is typed there.
    settings.editor();
    settings.press(D, NSEventModifierFlags::Shift);
    assert_eq!(settings.sent(), [press(D, Modifiers::SHIFT)]);

    settings.press(ESCAPE, NONE);
    settings.settle();
    assert!(settings.shows("⌃⇧M"));
    assert!(settings.find_button("Record").is_some());
}

fn losing_the_keyboard_and_closing_are_reported(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    settings.click("Record");
    settings.window.resignKeyWindow();
    assert_eq!(settings.settle(), [Action::StopRecording]);
    assert!(settings.find_button("Record").is_some());

    settings.window.performClose(None);
    assert!(settings.sent().contains(&Action::Close));
}

fn an_option_with_one_choice_is_a_menu(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    assert_eq!(
        settings
            .menu("Tone")
            .titleOfSelectedItem()
            .unwrap()
            .to_string(),
        "Dry"
    );
    let expected = Action::Pick {
        option: "tone",
        value: "warm",
    };
    assert_eq!(settings.choose("Tone", "Warm"), [expected]);
    assert_eq!(
        settings
            .menu("Tone")
            .titleOfSelectedItem()
            .unwrap()
            .to_string(),
        "Warm"
    );
}

fn several_choices_are_added_from_a_menu_up_to_the_limit(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    assert_eq!(settings.button("Anything").state(), NSControlStateValueOn);
    assert!(settings.shows("Topics help."));

    settings.click("Choose up to 2");
    assert!(settings.shows("Nothing chosen yet, so Anything is used."));
    assert_eq!(settings.choose("Add to Topics", "Biology"), [pick("b")]);
    assert_eq!(settings.choose("Add to Topics", "Art"), [pick("a")]);

    assert!(settings.find_button("Biology").is_some());
    assert!(settings.shows("2 of 2 chosen"));
    assert!(!settings.menu("Add to Topics").isEnabled());
}

fn a_choice_is_removed_with_a_click_or_the_keyboard(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    settings.model.act(pick("a"));
    settings.model.act(pick("b"));
    settings.render();
    let art = settings.button("Art");
    assert_eq!(art.accessibilityLabel().unwrap().to_string(), "Remove Art");

    assert_eq!(settings.click("Art"), [unpick("a")]);

    assert!(
        settings
            .window
            .makeFirstResponder(Some(&settings.button("Biology")))
    );
    settings.press(SPACE, NONE);
    settings
        .window
        .sendEvent(&settings.event(NSEventType::KeyUp, SPACE, NONE));
    assert_eq!(settings.settle(), [unpick("b")]);
    assert_eq!(settings.button("Anything").state(), NSControlStateValueOn);
}

fn another_service_brings_its_own_options(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    settings.type_key(SECRET);
    settings.settle();

    let sent = settings.choose("Speech to text service", "Second");

    assert_eq!(sent, [Action::ChooseService("second")]);
    assert!(!settings.shows("Topics help."));
    assert_eq!(settings.typed(), "", "the key was for the other service");
}

fn unreadable_settings_lock_the_window_until_confirmed(mtm: MainThreadMarker) {
    let mut settings = Fixture::new(mtm, Err(StoreError::Settings), false);
    assert!(settings.shows("left as they are"));
    for title in ["Record", "Anything", "Choose up to 2"] {
        assert!(!settings.button(title).isEnabled(), "{title}");
    }
    assert!(!settings.menu("Tone").isEnabled());

    settings.click("Start Over…");
    assert!(settings.shows("cannot be brought back"));
    settings.click("Cancel");
    settings.click("Start Over…");
    assert_eq!(
        settings.click("Replace Settings"),
        [Action::ConfirmStartOver]
    );

    settings.model.answer(Answer::Stored(Ok(())));
    settings.render();
    assert!(settings.button("Record").isEnabled());
    assert!(settings.find_button("Replace Settings").is_none());
}

fn macos_keeps_no_picture_of_the_window(mtm: MainThreadMarker) {
    assert!(!Fixture::ready(mtm, true).window.isRestorable());
}

fn macos_accepts_the_window_on_a_screen(mtm: MainThreadMarker) {
    show_unseen(&Fixture::ready(mtm, true).window, || {});
    show_unseen(
        &Fixture::new(mtm, Err(StoreError::Settings), false).window,
        || {},
    );
}

fn a_closed_window_is_freed_with_what_it_held(mtm: MainThreadMarker) {
    let (window, actions) = autoreleasepool(|_| {
        let mut settings = Fixture::ready(mtm, false);
        settings.type_key(SECRET);
        settings.settle();
        settings.window.performClose(None);
        let Fixture {
            window, actions, ..
        } = settings;
        (Weak::from_retained(&window), actions)
    });
    assert_eq!(Rc::strong_count(&actions), 1, "no control is left");
    assert!(window.load().is_none());
}

fn about_names_the_app_its_version_and_its_author(mtm: MainThreadMarker) {
    let closed = Rc::new(Cell::new(false));
    let (_about, window) = with_window(mtm, || {
        let closed = Rc::clone(&closed);
        AboutWindow::new(mtm, move || closed.set(true))
    });
    let words: Vec<_> = views::<NSTextField>(&window)
        .iter()
        .map(|label| label.stringValue().to_string())
        .collect();
    let version = env!("CARGO_PKG_VERSION");
    for expected in [
        "Micropop",
        &format!("Version {version}"),
        env!("CARGO_PKG_DESCRIPTION"),
        concat!("Made by ", env!("CARGO_PKG_AUTHORS")),
    ] {
        assert!(words.iter().any(|text| text == expected), "{expected}");
    }
    // macOS reads the version from here.
    let plist = include_str!("../packaging/Info.plist");
    assert!(plist.contains(&format!("<string>{version}</string>")));

    show_unseen(&window, || {});
    window.close();
    assert!(closed.get());
}

run_checks![
    about_names_the_app_its_version_and_its_author,
    a_saved_key_shows_only_as_a_placeholder,
    typing_reports_an_edit_and_the_buttons_carry_the_key,
    once_saved_the_key_is_gone_from_the_field_and_undo_does_not_bring_it_back,
    delete_in_an_untouched_field_offers_to_remove_the_key,
    a_late_answer_does_not_disturb_typing,
    command_a_and_z_work_in_the_key_field,
    keys_are_recorded_only_while_recording,
    losing_the_keyboard_and_closing_are_reported,
    an_option_with_one_choice_is_a_menu,
    several_choices_are_added_from_a_menu_up_to_the_limit,
    a_choice_is_removed_with_a_click_or_the_keyboard,
    another_service_brings_its_own_options,
    unreadable_settings_lock_the_window_until_confirmed,
    macos_keeps_no_picture_of_the_window,
    macos_accepts_the_window_on_a_screen,
    a_closed_window_is_freed_with_what_it_held,
];
