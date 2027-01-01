//! The Settings window with real `AppKit` objects, on the main thread.
//!
//! The window is never visible and events go straight to it, so nothing reaches the screen, the
//! keyboard or the clipboard. Cut, copy and paste use the clipboard and are left to a check by
//! hand. Nothing here touches the Keychain, the settings database or a service.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use global_hotkey::hotkey::Modifiers;
use micropop::login::{LoginError, OpenAtLogin};
use micropop::secrets::ApiKey;
use micropop::services::{Choice, ModeText, OptionSpec};
use micropop::settings::{Settings, Theme, Tone};
use micropop::settings_model::{
    Action, Answer, AudioAction, AudioInfo, Feature, GeneralAction, LoginAction, OwnModelAction,
    Pane, Permission, PromptAction, Provider, SettingsModel, TestFailure, TextAction, TextInfo,
    TranslationAction, VoiceAction, VoiceInfo,
};
use micropop::speech::microphone::MicAccess;
use micropop::store::StoreError;
use micropop::ui::settings_window::SettingsWindow;
use micropop::voice::Voices;
use objc2::rc::{Retained, Weak, autoreleasepool};
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSButton, NSComboBox, NSControlStateValueOn, NSEvent,
    NSEventModifierFlags, NSEventType, NSImageView, NSLinkAttributeName, NSPopUpButton,
    NSScrollView, NSSecureTextField, NSSwitch, NSTableView, NSTextField, NSTextInputClient,
    NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSIndexSet, NSPoint, NSString};
use support::{key_event, run_checks, show_unseen, views, with_window};

const D: u16 = 2;
const W: u16 = 13;
const BRACKET: u16 = 33;
const SPACE: u16 = 49;
const UP: u16 = 126;
const ESCAPE: u16 = 53;

const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;

const SECRET: &str = "sk-secret";

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

const fn text(label: &'static str, help: &'static str) -> ModeText {
    ModeText { label, help }
}

/// An option no real service has, so that nothing can depend on one.
const TOPICS: OptionSpec = OptionSpec {
    id: "topics",
    label: "Topics",
    max: 2,
    none: text("Anything", "Topics help."),
    together: Some(text("Mix up to 2", "All of them.")),
    one_at_a_time: text("One at a time", "Only one."),
    choices: &[
        choice("a", "Art"),
        choice("b", "Biology"),
        choice("c", "Chess"),
    ],
    help: "",
};

const VOICES: &[Voices] = &[
    Voices {
        language: "en",
        name: "English",
        choices: &[choice("ann", "Ann")],
    },
    Voices {
        language: "fr",
        name: "French",
        choices: &[choice("eve", "Eve"), choice("luc", "Luc")],
    },
];

const fn text_service(id: &'static str, name: &'static str, needs_key: bool) -> TextInfo {
    TextInfo {
        id,
        name,
        needs_key,
        default_model: Some("best"),
        help: "",
    }
}

/// A window that is not on screen, with the settings behind it.
struct Fixture {
    settings: SettingsWindow,
    window: Retained<NSWindow>,
    model: SettingsModel,
    actions: Rc<RefCell<Vec<Action>>>,
}

impl Fixture {
    fn new(mtm: MainThreadMarker, loaded: Result<Settings, StoreError>, has_key: bool) -> Self {
        let service = |id, name, options| AudioInfo {
            id,
            name,
            options,
            needs_key: id != "free",
            default_model: (id == "second").then_some("quick"),
            models_help: "Quick is for everyone.",
            help: if id == "free" { "Needs no key." } else { "" },
        };
        let voice = |id, name, help| VoiceInfo {
            id,
            name,
            help,
            account: (id == "echo").then(|| "audio.second".into()),
            voices: if id == "echo" { VOICES } else { &[] },
        };
        let mut model = SettingsModel::new(vec![
            service("macos", "First", &[TOPICS]),
            service("second", "Second", &[]),
            service("free", "Free", &[]),
        ])
        .with_text(vec![
            text_service("claude", "Thinker", true),
            text_service("local", "Local", false),
        ])
        .with_voices(vec![
            voice("macos", "macOS", "Stays here."),
            voice("echo", "Echo", "Goes out."),
        ]);
        model.loaded(loaded);
        model.open();
        model.show_pane(Pane::Audio);
        model.answer(Answer::KeyFound {
            account: "audio.macos".into(),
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

    /// Clicks the button that is only a symbol and that `VoiceOver` calls this.
    fn click_icon(&mut self, name: &str) -> Vec<Action> {
        // SAFETY: the sender may be anything, also nothing.
        unsafe { field_named::<NSButton>(self, name).performClick(None) };
        self.settle()
    }

    /// The menu `VoiceOver` calls this.
    fn menu(&self, name: &str) -> Retained<NSPopUpButton> {
        views::<NSPopUpButton>(&self.window)
            .into_iter()
            .find(|menu| {
                // Other pages may have one of the same name.
                !menu.isHiddenOrHasHiddenAncestor()
                    && menu
                        .accessibilityLabel()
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
        let characters = match code {
            SPACE => " ",
            UP => "\u{f700}",
            _ => "",
        };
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
    Action::Audio(AudioAction::Pick {
        option: "topics",
        value,
    })
}

fn unpick(value: &'static str) -> Action {
    Action::Audio(AudioAction::Unpick {
        option: "topics",
        value,
    })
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
    assert_eq!(
        settings.settle(),
        [Action::Audio(AudioAction::EditKey { empty: false })]
    );
    assert!(settings.shows("Not saved yet"));

    let key = ApiKey::new(SECRET);
    assert_eq!(
        settings.click("Test"),
        [Action::Audio(AudioAction::TestKey(key.clone()))]
    );
    assert_eq!(settings.typed(), SECRET);
    assert_eq!(
        settings.click("Save"),
        [Action::Audio(AudioAction::SaveKey(key))]
    );
}

fn once_saved_the_key_is_gone_from_the_field_and_undo_does_not_bring_it_back(
    mtm: MainThreadMarker,
) {
    let mut settings = Fixture::ready(mtm, false);
    settings.type_key(SECRET);
    settings.settle();
    settings.click("Save");
    settings.model.answer(Answer::KeySaved {
        account: "audio.macos".into(),
        result: Ok(()),
    });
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
    assert_eq!(
        settings.settle(),
        [Action::Audio(AudioAction::EditKey { empty: true })]
    );
    assert!(settings.shows("Not removed yet"));
    assert_eq!(
        settings.click("Save"),
        [Action::Audio(AudioAction::SaveKey(ApiKey::new("")))]
    );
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
    let mut settings = on_page(mtm, DICTATION);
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

    // Some keys come as events only.
    settings.press(D, NSEventModifierFlags::Shift);
    assert_eq!(settings.sent(), [press(D, Modifiers::SHIFT)]);

    settings.press(ESCAPE, NONE);
    settings.settle();
    assert!(settings.shows("⌃⇧M"));
    assert!(settings.find_button("Record").is_some());
}

fn losing_the_keyboard_and_closing_are_reported(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, DICTATION);
    settings.click("Record");
    settings.window.resignKeyWindow();
    assert_eq!(settings.settle(), [Action::StopRecording]);
    assert!(settings.find_button("Record").is_some());

    settings.window.performClose(None);
    assert!(settings.sent().contains(&Action::Close));
}

fn the_voice_is_chosen_below_the_audio_provider(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    assert!(settings.shows("Stays here."));
    assert!(!settings.shows("Each language has a voice"));
    let chosen = Action::Voice(VoiceAction::Choose("echo"));
    assert_eq!(settings.choose("Voice provider", "Echo"), [chosen]);
    assert!(settings.shows("Goes out.") && !settings.shows("Stays here."));

    let french = Action::Voice(VoiceAction::ShowLanguage("fr"));
    assert_eq!(settings.choose("Language of the voice", "French"), [french]);
    let luc = Action::Voice(VoiceAction::Pick("luc"));
    assert_eq!(settings.choose("Voice", "Luc"), [luc]);
    assert_eq!(chosen_in(&settings, "Voice"), "Luc");
    settings.choose("Language of the voice", "English");
    assert_eq!(chosen_in(&settings, "Voice"), "Ann");
}

fn the_key_of_a_voice_has_a_row_unless_it_is_shown_above(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, AUDIO);
    settings.choose("Voice provider", "Echo");
    let field = views::<NSSecureTextField>(&settings.window).remove(1);
    assert!(!field.isHiddenOrHasHiddenAncestor());
    type_into(&settings, &field, SECRET);
    let edited = Action::Voice(VoiceAction::EditKey { empty: false });
    assert_eq!(settings.settle(), [edited]);

    settings.choose("Audio provider", "Second");
    assert!(field.isHiddenOrHasHiddenAncestor());
    assert!(settings.shows("Uses the key saved under Speech to Text."));
}

fn the_models_of_an_audio_provider_can_be_searched(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, true);
    assert!(
        !settings.shows("Waiting for the Keychain…"),
        "First has no models"
    );
    settings.choose("Audio provider", "Second");
    settings.model.answer(Answer::KeyFound {
        account: "audio.second".into(),
        found: Ok(true),
    });
    settings.render();
    let model = field_named::<NSComboBox>(&settings, "Model");
    assert!(settings.shows("Loading the list of models from Second…"));
    assert!(settings.shows("Quick is for everyone."));

    settings.model.answer(Answer::ModelsLoaded {
        provider: Provider::Audio("second"),
        result: Ok(["quick", "quick-medical", "slow"].map(String::from).into()),
    });
    settings.render();
    type_into(&settings, &model, "med");
    assert!(settings.shows("1 of 3 models matches."));
    do_command(&settings, sel!(insertNewline:));
    let medical = Action::Audio(AudioAction::SetModel("quick-medical".into()));
    assert_eq!(settings.settle(), [medical]);
    assert_eq!(model.stringValue().to_string(), "quick-medical");
}

/// What the menu of this name shows as chosen.
fn chosen_in(settings: &Fixture, menu: &str) -> String {
    let title = settings.menu(menu).titleOfSelectedItem();
    title.unwrap().to_string()
}

fn several_choices_are_added_from_a_menu_up_to_the_limit(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    assert_eq!(chosen_in(&settings, "Topics"), "Anything");
    assert!(settings.shows("Topics help."));

    settings.choose("Topics", "Mix up to 2");
    assert!(settings.shows("All of them.") && !settings.shows("Topics help."));
    assert!(settings.shows("Nothing chosen yet, so Anything is used."));
    assert_eq!(settings.choose("Add to Topics", "Biology"), [pick("b")]);
    assert_eq!(settings.choose("Add to Topics", "Art"), [pick("a")]);

    assert_eq!(sorted_rows(&settings), ["Biology", "Art"]);
    assert!(settings.shows("2 of 2"));
    assert!(!settings.menu("Add to Topics").isEnabled());

    let one_at_a_time = Action::Audio(AudioAction::StartPicking {
        option: "topics",
        one_at_a_time: true,
    });
    let sent = settings.choose("Topics", "One at a time");
    assert_eq!(sent, [one_at_a_time]);
    assert!(settings.shows("Only one."));
    let moved = Action::Audio(AudioAction::Move {
        option: "topics",
        value: "a",
        to: 0,
    });
    assert_eq!(drag(&mut settings, "Art", -200.0), [moved]);
    assert_eq!(sorted_rows(&settings), ["Art", "Biology"]);
}

fn a_choice_is_removed_with_a_click_or_the_keyboard(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    settings.model.act(pick("a"));
    settings.model.act(pick("b"));
    settings.render();
    assert_eq!(settings.click_icon("Remove Art"), [unpick("a")]);

    let biology = field_named::<NSButton>(&settings, "Remove Biology");
    assert!(settings.window.makeFirstResponder(Some(&biology)));
    settings.press(SPACE, NONE);
    settings
        .window
        .sendEvent(&settings.event(NSEventType::KeyUp, SPACE, NONE));
    assert_eq!(settings.settle(), [unpick("b")]);
    assert_eq!(chosen_in(&settings, "Topics"), "Anything");
}

fn another_service_brings_its_own_options(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    settings.type_key(SECRET);
    settings.settle();

    let sent = settings.choose("Audio provider", "Second");

    assert_eq!(sent, [Action::Audio(AudioAction::Choose("second"))]);
    assert!(!settings.shows("Topics help."));
    assert_eq!(settings.typed(), "", "the key was for the other service");
}

fn an_audio_provider_without_a_key_has_no_field_for_one(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, false);
    settings.choose("Audio provider", "Free");
    assert!(settings.field().isHiddenOrHasHiddenAncestor());
    assert!(settings.shows("Needs no key."));
    settings.choose("Audio provider", "First");
    assert!(!settings.field().isHiddenOrHasHiddenAncestor());
    assert!(!settings.shows("Needs no key."));
}

fn unreadable_settings_lock_the_window_until_confirmed(mtm: MainThreadMarker) {
    let mut settings = Fixture::new(mtm, Err(StoreError::UnknownVersion), false);
    assert!(settings.shows("left as they are"));
    assert!(!settings.menu("Topics").isEnabled());
    turn_to(&mut settings, DICTATION);
    assert!(!settings.button("Record").isEnabled());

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
        &Fixture::new(mtm, Err(StoreError::UnknownVersion), false).window,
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

fn about_says_what_micropop_is_and_links_to_the_website(mtm: MainThreadMarker) {
    let settings = on_page(mtm, ABOUT);
    let version = env!("CARGO_PKG_VERSION");
    for expected in [
        "Micropop",
        &format!("Version {version}"),
        "A tiny helper that pops up over any app, then gets out of your way.",
        "Speak, write and ask with AI, right where you work.",
    ] {
        assert!(settings.shows(expected), "{expected}");
    }
    let link = views::<NSTextField>(&settings.window)
        .into_iter()
        .find(|label| label.stringValue().to_string() == "ostapchen.com")
        .unwrap();
    assert!(link.isSelectable() && link.allowsEditingTextAttributes());
    // SAFETY: the place is within the text, and no range is asked for.
    let url = unsafe {
        let words = link.attributedStringValue();
        words.attribute_atIndex_effectiveRange(NSLinkAttributeName, 0, std::ptr::null_mut())
    };
    let url = url.unwrap().downcast::<NSString>().unwrap();
    assert_eq!(url.to_string(), "https://ostapchen.com");
    // macOS reads the version from here.
    let plist = include_str!("../packaging/Info.plist");
    assert!(plist.contains(&format!("<string>{version}</string>")));
}

/// The places of the pages in the sidebar.
const GENERAL: usize = 1;
const DICTATION: usize = 3;
const PROMPTS: usize = 4;
const TRANSLATION: usize = 5;
const AUDIO: usize = 7;
const TEXT: usize = 8;
const ABOUT: usize = 10;

/// The window on the page at this place.
fn on_page(mtm: MainThreadMarker, place: usize) -> Fixture {
    let mut settings = Fixture::ready(mtm, true);
    turn_to(&mut settings, place);
    settings
}

/// Selects a page in the sidebar, as a click or an arrow key does.
fn turn_to(settings: &mut Fixture, place: usize) -> Vec<Action> {
    let sidebar = views::<NSTableView>(&settings.window).remove(0);
    let place = NSIndexSet::indexSetWithIndex(place);
    sidebar.selectRowIndexes_byExtendingSelection(&place, false);
    settings.settle()
}

fn field_named<T>(settings: &Fixture, name: &str) -> Retained<T>
where
    T: objc2::ClassType + objc2::Message + objc2::DowncastTarget + AsRef<NSView>,
{
    views::<T>(&settings.window)
        .into_iter()
        .find(|view| {
            let view: &NSView = (**view).as_ref();
            // Other pages may have one of the same name.
            !view.isHiddenOrHasHiddenAncestor()
                && view
                    .accessibilityLabel()
                    .is_some_and(|label| label.to_string() == name)
        })
        .unwrap()
}

/// Types at the end of what has the keyboard in this view.
fn type_into(settings: &Fixture, view: &NSView, text: &str) {
    assert!(settings.window.makeFirstResponder(Some(view)));
    let focus = settings.window.firstResponder().unwrap();
    let editor = focus.downcast::<NSTextView>().unwrap();
    let end = objc2_foundation::NSRange::new(editor.string().length(), 0);
    // SAFETY: the text is a string, which this method takes.
    unsafe { editor.insertText_replacementRange(&NSString::from_str(text), end) };
}

fn the_sidebar_turns_the_pages(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, true);
    let sidebar = views::<NSTableView>(&settings.window).remove(0);
    assert_eq!(sidebar.numberOfRows(), 11);
    assert_eq!(usize::try_from(sidebar.selectedRow()), Ok(AUDIO));
    assert!(settings.shows("Turns what you say into text"));
    assert_eq!(settings.sent(), [], "showing a page is not choosing it");

    for (place, pane, words) in [
        (GENERAL, Pane::General, "Keep history"),
        (DICTATION, Pane::Dictation, "Speak instead of typing"),
        (PROMPTS, Pane::Prompts, "Refine message"),
        (TRANSLATION, Pane::Translation, "Translate while typing"),
        (AUDIO, Pane::Audio, "Turns what you say into text"),
        (TEXT, Pane::Text, "Writes the answers"),
        (ABOUT, Pane::About, "A tiny helper"),
    ] {
        assert_eq!(turn_to(&mut settings, place), [Action::ShowPane(pane)]);
        assert!(settings.shows(words), "{words}");
    }
    assert!(!settings.shows("Refine message"));

    settings.model.show_pane(Pane::General);
    settings.render();
    assert_eq!(usize::try_from(sidebar.selectedRow()), Ok(GENERAL));
    assert_eq!(settings.sent(), []);
}

fn the_translation_page_changes_languages_and_how_to_translate(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, TRANSLATION);
    let page = Action::Translation;
    assert!(settings.shows("2 of 10"));
    let english = field_named::<NSButton>(&settings, "Remove English");
    assert!(!english.isEnabled());
    let add = page(TranslationAction::Add("de"));
    assert_eq!(settings.choose("Add a language", "German"), [add]);
    assert!(settings.shows("3 of 10"));
    let remove = page(TranslationAction::Remove("en"));
    assert_eq!(settings.click_icon("Remove English"), [remove]);
    assert_eq!(sorted_rows(&settings), ["Spanish", "German"]);

    let formal = page(TranslationAction::SetTone(Tone::Formal));
    assert_eq!(settings.choose("Tone", "Formal"), [formal]);
    for (name, action) in [
        (
            "Translate while typing",
            TranslationAction::WhileTyping(false),
        ),
        (
            "Start with selected text",
            TranslationAction::TakeSelection(false),
        ),
    ] {
        // SAFETY: the sender may be anything, also nothing.
        unsafe { field_named::<NSSwitch>(&settings, name).performClick(None) };
        assert_eq!(settings.settle(), [page(action)]);
    }
    let record = page(TranslationAction::Record);
    assert_eq!(settings.click("Record"), [record]);
    assert!(settings.shows("Press the new shortcut"));
}

fn a_feature_can_have_a_model_of_its_own(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, TRANSLATION);
    let own = |action| Action::OwnModel(Feature::Translation, action);
    let model_field = |settings: &Fixture| {
        let fields = views::<NSComboBox>(&settings.window).into_iter();
        fields
            .filter(|field| !field.isHiddenOrHasHiddenAncestor())
            .count()
    };
    assert_eq!(model_field(&settings), 0, "the common one is used");
    let local = own(OwnModelAction::Choose("local"));
    let chosen = settings.choose("Provider and model", "Local");
    assert_eq!(chosen, [local]);
    settings.model.answer(Answer::ModelsLoaded {
        provider: Provider::Text("local"),
        result: Ok(vec!["small".into()]),
    });
    settings.render();
    assert_eq!(model_field(&settings), 1);
    assert!(settings.shows("1 model to pick from. Type to search."));
    let common = own(OwnModelAction::UseCommon);
    let chosen = settings.choose("Provider and model", "Same as in Text");
    assert_eq!(chosen, [common]);
    assert_eq!(model_field(&settings), 0);
}

fn headings_in_the_sidebar_are_no_pages(mtm: MainThreadMarker) {
    let settings = Fixture::ready(mtm, true);
    let sidebar = views::<NSTableView>(&settings.window).remove(0);
    assert!(settings.shows("Features") && settings.shows("Providers"));
    assert!(settings.window.makeFirstResponder(Some(&sidebar)));
    // The arrow key passes over the heading.
    for place in [TRANSLATION, PROMPTS, DICTATION, GENERAL] {
        settings.press(UP, NONE);
        assert_eq!(usize::try_from(sidebar.selectedRow()), Ok(place));
    }
}

fn opening_micropop_can_start_a_dictation(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, DICTATION);
    let switch = field_named::<NSSwitch>(&settings, "Start when Micropop is opened");
    assert_eq!(switch.state(), NSControlStateValueOn);
    // SAFETY: the sender may be anything, also nothing.
    unsafe { switch.performClick(None) };
    assert_eq!(settings.settle(), [Action::DictateWhenOpened(false)]);
}

fn opening_at_login_is_a_switch(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, GENERAL);
    let switch = field_named::<NSSwitch>(&settings, "Open at login");
    let is_on = || switch.state() == NSControlStateValueOn;
    assert!(!switch.isEnabled(), "macOS has not told yet");
    let told = |settings: &mut Fixture, answer| {
        settings.model.answer(answer);
        settings.render();
    };
    told(&mut settings, Answer::LoginFound(OpenAtLogin::Off));
    assert!(switch.isEnabled() && !is_on());

    // SAFETY: the sender may be anything, also nothing.
    unsafe { switch.performClick(None) };
    let turn = |on| Action::Login(LoginAction::Turn(on));
    assert_eq!(settings.settle(), [turn(true)]);
    assert!(is_on() && !switch.isEnabled());

    let refused = LoginError("Not now".into());
    told(&mut settings, Answer::LoginChanged(Err(refused)));
    assert!(!is_on() && settings.shows("Not now."));
    assert!(settings.find_button("Open Login Items…").is_none());

    told(&mut settings, Answer::LoginFound(OpenAtLogin::Blocked));
    let open = Action::Login(LoginAction::OpenSystemSettings);
    assert_eq!(settings.click("Open Login Items…"), [open]);
}

fn permissions_say_whether_they_are_given_and_help_to_give_them(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, GENERAL);
    let told = |settings: &mut Fixture, microphone, accessibility| {
        settings.model.answer(Answer::PermissionsFound {
            microphone,
            accessibility,
        });
        settings.render();
    };
    assert!(!settings.shows("Allowed") && !settings.shows("Not allowed"));

    told(&mut settings, MicAccess::NotAsked, true);
    assert!(settings.shows("Allowed") && settings.shows("Not allowed"));
    let allow = Action::Allow(Permission::Microphone);
    assert_eq!(settings.click("Allow…"), [allow]);

    told(&mut settings, MicAccess::Allowed, false);
    let open = Action::Allow(Permission::Accessibility);
    assert_eq!(settings.click("Open System Settings…"), [open]);

    told(&mut settings, MicAccess::Allowed, true);
    assert!(!settings.shows("Not allowed"));
    assert!(settings.find_button("Open System Settings…").is_none());
    assert!(settings.find_button("Allow…").is_none());
}

fn the_general_page_changes_the_theme_sounds_and_history(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, GENERAL);
    let general = Action::General;
    let sounds = field_named::<NSSwitch>(&settings, "Play sounds");
    // SAFETY: the sender may be anything, also nothing.
    unsafe { sounds.performClick(None) };
    let on = general(GeneralAction::PlaySounds(true));
    assert_eq!(settings.settle(), [on]);

    let dark = general(GeneralAction::Theme(Theme::Dark));
    assert_eq!(settings.choose("Theme", "Dark"), [dark]);

    let keep = general(GeneralAction::Keep(Some(30)));
    assert_eq!(settings.choose("Keep history", "30 days"), [keep]);
    assert!(settings.shows("Delete everything in History older than 30 days?"));
    let cancel = general(GeneralAction::CancelKeep);
    assert_eq!(settings.click("Cancel"), [cancel]);
    assert_eq!(chosen_in(&settings, "Keep history"), "Forever");
    assert!(settings.find_button("Delete Older").is_none());

    settings.choose("Keep history", "30 days");
    let confirm = general(GeneralAction::ConfirmKeep);
    assert_eq!(settings.click("Delete Older"), [confirm]);
    assert_eq!(chosen_in(&settings, "Keep history"), "30 days");
}

fn getting_the_keyboard_is_reported(mtm: MainThreadMarker) {
    let settings = Fixture::ready(mtm, true);
    settings.window.becomeKeyWindow();
    assert!(settings.sent().contains(&Action::GotKeyboard));
}

fn a_prompt_is_edited_in_place(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, PROMPTS);
    settings.click_icon("Edit Refine message");
    let name = field_named::<NSTextField>(&settings, "Prompt name");
    assert_eq!(name.stringValue().to_string(), "Refine message");
    type_into(&settings, &name, "!");
    let renamed = PromptAction::Rename("Refine message!".into());
    assert_eq!(settings.settle(), [Action::Prompt(renamed)]);
    assert!(settings.shows("Refine message!"), "the title follows");

    let instructions = field_named::<NSTextView>(&settings, "Prompt instructions");
    assert!(instructions.string().to_string().starts_with("Improve"));
    type_into(&settings, &instructions, " Thanks.");
    let sent = settings.settle();
    assert!(
        matches!(&*sent, [Action::Prompt(PromptAction::Instruct(text))]
        if text.ends_with("latest version. Thanks."))
    );

    settings.click("Delete…");
    settings.click("Delete This Prompt");
    assert!(!settings.shows("Refine message"));
    assert!(settings.find_button("All Prompts").is_none());
}

fn going_back_leaves_the_prompt_but_not_the_page(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, PROMPTS);
    settings.click_icon("Edit Refine message");
    assert!(settings.offer(BRACKET, COMMAND));
    assert_eq!(settings.settle(), [Action::Back]);
    assert!(settings.find_button("All Prompts").is_none());
    assert_eq!(sorted_rows(&settings).len(), 2);
}

fn another_prompt_brings_its_own_texts_into_the_editor(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, PROMPTS);
    settings.click_icon("Edit Refine message");
    settings.click("All Prompts");
    settings.click("Add Prompt");
    let name = field_named::<NSTextField>(&settings, "Prompt name");
    let instructions = field_named::<NSTextView>(&settings, "Prompt instructions");
    assert_eq!(name.stringValue().to_string(), "New prompt");
    assert_eq!(instructions.string().length(), 0);
    assert_eq!(settings.sent(), [], "filling the fields is not an edit");
}

/// The names in the list on the page from top to bottom, as they are seen.
fn sorted_rows(settings: &Fixture) -> Vec<String> {
    settings.window.layoutIfNeeded();
    let handles = views::<NSImageView>(&settings.window).into_iter();
    let mut named: Vec<_> = handles
        .filter(|handle| !handle.isHiddenOrHasHiddenAncestor())
        .filter_map(|handle| {
            let label = handle.accessibilityLabel()?.to_string();
            let title = label.strip_prefix("Reorder ")?.to_owned();
            let frame = handle.convertRect_toView(handle.bounds(), None);
            Some((frame.min().y, title))
        })
        .collect();
    named.sort_by(|one, other| other.0.total_cmp(&one.0));
    named.into_iter().map(|(_, title)| title).collect()
}

fn mouse(window: &NSWindow, kind: NSEventType, point: NSPoint) -> Retained<NSEvent> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind, point, NONE, 0.0, window.windowNumber(), None, 0, 1, 1.0,
    )
    .unwrap()
}

/// Drags the row with this name so far down. The name is as good to drag by as the symbol.
fn drag(settings: &mut Fixture, name: &str, down: f64) -> Vec<Action> {
    settings.window.layoutIfNeeded();
    let label = views::<NSTextField>(&settings.window)
        .into_iter()
        .find(|label| {
            !label.isHiddenOrHasHiddenAncestor() && label.stringValue().to_string() == name
        })
        .unwrap();
    let from = label.convertRect_toView(label.bounds(), None).min();
    // The view around it is as large as the window.
    let row = settings.window.contentView().unwrap().hitTest(from);
    let row = row.unwrap();
    let to = NSPoint::new(from.x, from.y - down);
    row.mouseDown(&mouse(&settings.window, NSEventType::LeftMouseDown, from));
    row.mouseDragged(&mouse(&settings.window, NSEventType::LeftMouseDragged, to));
    row.mouseUp(&mouse(&settings.window, NSEventType::LeftMouseUp, to));
    settings.settle()
}

fn languages_are_dragged_into_another_order(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, TRANSLATION);
    settings.choose("Add a language", "German");
    assert_eq!(sorted_rows(&settings), ["English", "Spanish", "German"]);
    let moved = Action::Translation(TranslationAction::Move {
        language: "de",
        to: 0,
    });
    assert_eq!(drag(&mut settings, "German", -500.0), [moved]);
    assert_eq!(sorted_rows(&settings), ["German", "English", "Spanish"]);
}

fn prompts_are_dragged_into_another_order(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, PROMPTS);
    settings.window.layoutIfNeeded();
    assert_eq!(sorted_rows(&settings), ["Refine message", "Quick question"]);

    assert_eq!(
        drag(&mut settings, "Refine message", 5.0),
        [],
        "it falls back"
    );
    let id = settings.model.prompts()[0].id.clone();
    let moved = Action::Prompt(PromptAction::Move { id, to: 1 });
    assert_eq!(drag(&mut settings, "Refine message", 500.0), [moved]);
    assert_eq!(sorted_rows(&settings), ["Quick question", "Refine message"]);
}

fn a_prompt_is_deleted_from_the_list_after_a_question(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, PROMPTS);
    settings.click_icon("Delete Refine message");
    settings.click("Keep It");
    assert_eq!(sorted_rows(&settings).len(), 2);
    settings.click_icon("Delete Refine message");
    settings.click("Delete This Prompt");
    assert!(settings.shows("Quick question") && !settings.shows("Refine message"));
}

fn recording_a_prompt_s_shortcut_takes_the_keys(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, PROMPTS);
    settings.click_icon("Edit Refine message");
    let recording = settings.click("Record");
    assert_eq!(recording, [Action::Prompt(PromptAction::Record)]);
    assert!(settings.shows("Press the new shortcut"));
    settings.press(D, CONTROL);
    let press = Action::Press {
        code: D,
        modifiers: Modifiers::CONTROL,
    };
    assert_eq!(settings.sent(), [press]);
}

/// The Text page with these models loaded, and their menu.
fn with_models(mtm: MainThreadMarker) -> (Fixture, Retained<NSComboBox>) {
    let mut settings = on_page(mtm, TEXT);
    settings.model.answer(Answer::KeyFound {
        account: "text.claude".into(),
        found: Ok(true),
    });
    settings.model.answer(Answer::ModelsLoaded {
        provider: Provider::Text("claude"),
        result: Ok(["opus-5", "sonnet-5", "sonnet-4"].map(String::from).into()),
    });
    settings.render();
    let menu = field_named::<NSComboBox>(&settings, "Model");
    (settings, menu)
}

fn set_model(model: &str) -> Action {
    Action::Text(TextAction::SetModel(model.into()))
}

/// Sends a command to the field being edited, as key bindings do.
fn do_command(settings: &Fixture, command: Sel) {
    let editor = settings.window.firstResponder().unwrap();
    let editor = editor.downcast::<NSTextView>().unwrap();
    // SAFETY: the command is one of the text view's own, which takes a sender.
    let () = unsafe { msg_send![&*editor, doCommandBySelector: command] };
}

/// The list below the model field, which is in a window of its own.
fn suggestions(mtm: MainThreadMarker) -> Vec<Retained<NSTableView>> {
    let windows = NSApplication::sharedApplication(mtm).windows();
    let tables = windows
        .iter()
        .flat_map(|window| views::<NSTableView>(&window));
    tables
        .filter(|table| {
            let label = table.accessibilityLabel();
            label.is_some_and(|label| label.to_string() == "Suggestions")
                && table.numberOfRows() > 0
        })
        .collect()
}

/// What is in the list, and the place of the highlighted item; nothing while it is closed.
fn suggested(mtm: MainThreadMarker) -> (Vec<String>, isize) {
    let Some(table) = suggestions(mtm).pop() else {
        return (Vec::new(), -1);
    };
    let texts = (0..table.numberOfRows()).map(|row| {
        let cell = table.viewAtColumn_row_makeIfNecessary(0, row, true);
        let label = cell.unwrap().subviews().objectAtIndex(0);
        let label = label.downcast::<NSTextField>().unwrap();
        label.stringValue().to_string()
    });
    (texts.collect(), table.selectedRow())
}

fn listed(texts: &[&str], highlighted: isize) -> (Vec<String>, isize) {
    let texts = texts.iter().map(ToString::to_string).collect();
    (texts, highlighted)
}

fn typing_searches_the_models_and_return_takes_the_highlighted_one(mtm: MainThreadMarker) {
    let (mut settings, field) = with_models(mtm);
    type_into(&settings, &field, "SON");
    assert_eq!(settings.settle(), [], "a search is no model");
    assert_eq!(suggested(mtm), listed(&["sonnet-5", "sonnet-4"], 0));
    assert_eq!(field.stringValue().to_string(), "SON");
    assert!(settings.shows("2 of 3 models match"));

    do_command(&settings, sel!(moveDown:));
    do_command(&settings, sel!(moveDown:));
    assert_eq!(suggested(mtm).1, 1, "the end stays where it is");
    do_command(&settings, sel!(moveUp:));
    do_command(&settings, sel!(moveDown:));
    do_command(&settings, sel!(insertNewline:));
    assert_eq!(settings.settle(), [set_model("sonnet-4")]);
    assert_eq!(field.stringValue().to_string(), "sonnet-4");
    assert!(settings.shows("3 models to pick from"));
    assert_eq!(suggested(mtm), listed(&[], -1));
}

fn leaving_a_search_keeps_the_model_unless_the_name_is_whole_or_new(mtm: MainThreadMarker) {
    for (typed, model) in [("son", ""), ("Opus-5", "opus-5"), ("other", "other")] {
        let (mut settings, field) = with_models(mtm);
        type_into(&settings, &field, typed);
        if typed == "other" {
            assert!(settings.shows("No model matches"));
            assert_eq!(suggested(mtm), listed(&[], -1));
        }
        settings.window.makeFirstResponder(None);
        assert_eq!(settings.settle(), [set_model(model)]);
        assert_eq!(field.stringValue().to_string(), model);
        assert_eq!(suggested(mtm), listed(&[], -1));
    }
}

fn escape_brings_the_model_back_and_closing_the_window_does_not_lose_a_name(mtm: MainThreadMarker) {
    let (mut settings, field) = with_models(mtm);
    settings.model.act(set_model("opus-5"));
    settings.render();
    // All models are listed, whatever is in the field.
    assert!(settings.window.makeFirstResponder(Some(&field)));
    do_command(&settings, sel!(moveDown:));
    assert_eq!(
        suggested(mtm),
        listed(&["opus-5", "sonnet-5", "sonnet-4"], 0)
    );
    type_into(&settings, &field, "x");
    do_command(&settings, sel!(cancelOperation:));
    assert_eq!(settings.settle(), [set_model("opus-5")]);
    assert_eq!(field.stringValue().to_string(), "opus-5");

    type_into(&settings, &field, "-new");
    settings.window.performClose(None);
    let sent = settings.sent();
    assert_eq!(sent[0], set_model("opus-5-new"));
    assert!(sent.contains(&Action::Close));
}

fn a_model_is_picked_with_the_mouse(mtm: MainThreadMarker) {
    let (mut settings, field) = with_models(mtm);
    let window = settings.window.clone();
    show_unseen(&window, || {
        let click = |window: &NSWindow, view: &NSView, x: f64, y: f64| {
            let point = view.convertPoint_toView(NSPoint::new(x, y), None);
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                NSEventType::LeftMouseDown, point, NONE, 0.0, window.windowNumber(), None, 0, 1, 1.0,
            );
            view.mouseDown(&event.unwrap());
        };
        let button = field.bounds().size.width - 8.0;
        click(&window, &field, button, 10.0);
        assert_eq!(suggested(mtm).0.len(), 3);
        let table = suggestions(mtm).remove(0);
        let list = table.window().unwrap();
        assert!(list.isVisible() && !list.canBecomeKeyWindow());
        // Below the field and as wide.
        let edge = window.convertRectToScreen(field.convertRect_toView(field.bounds(), None));
        assert!(list.frame().max().y <= edge.min().y || list.frame().min().y >= edge.max().y);
        assert!((list.frame().size.width - edge.size.width).abs() < 1.0);

        let third = table.rectOfRow(2);
        click(&list, &table, 20.0, third.min().y + 5.0);
        assert_eq!(settings.settle(), [set_model("sonnet-4")]);
        assert!(!list.isVisible());

        click(&window, &field, button, 10.0);
        assert_eq!(suggested(mtm).1, 2, "the one in use is highlighted");
        click(&window, &field, button, 10.0);
        assert!(!list.isVisible());
        window.makeFirstResponder(None);
    });
}

fn the_model_row_says_what_is_going_on(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, TEXT);
    let found = |found| Answer::KeyFound {
        account: "text.claude".into(),
        found: Ok(found),
    };
    let fields = |settings: &Fixture| {
        let fields = views::<NSTextField>(&settings.window);
        let named = fields.into_iter().filter(|field| {
            let label = field.accessibilityLabel();
            !field.isHiddenOrHasHiddenAncestor()
                && label.is_some_and(|label| label.to_string() == "Model")
        });
        named.collect::<Vec<_>>()
    };
    settings.model.answer(found(false));
    settings.render();
    assert!(settings.shows("Save your Thinker key above"));
    assert!(!fields(&settings)[0].isEnabled());

    settings.model.answer(found(true));
    settings.render();
    assert!(settings.shows("Loading the list of models from Thinker…"));
    assert!(!fields(&settings)[0].isEnabled());

    let failure = micropop::services::Failure {
        kind: micropop::services::FailureKind::Connection,
        message: "The connection to Thinker failed.".into(),
    };
    settings.model.answer(Answer::ModelsLoaded {
        provider: Provider::Text("claude"),
        result: Err(TestFailure::Service(failure)),
    });
    settings.render();
    assert!(settings.shows("could not be loaded. The connection to Thinker failed."));
    let [field] = &*fields(&settings) else {
        panic!("expected one field");
    };
    settings.window.layoutIfNeeded();
    for label in views::<NSTextField>(&settings.window) {
        let fits = label.frame().size.width + 1.0 >= label.fittingSize().width;
        let is_model = label.stringValue().to_string() == "Model";
        assert!(!is_model || fits, "squeezed by the button");
    }
    assert!(field.isEnabled());
    assert!(
        field.downcast_ref::<NSComboBox>().is_none(),
        "no empty menu"
    );
    type_into(&settings, field, "x");
    settings.window.makeFirstResponder(None);
    let typed = Action::Text(TextAction::SetModel("x".into()));
    assert_eq!(settings.settle(), [typed]);

    let again = Action::Text(TextAction::ReloadModels);
    assert_eq!(settings.click("Try Again"), [again]);
    assert!(settings.shows("Loading the list"));
    settings.model.answer(Answer::ModelsLoaded {
        provider: Provider::Text("claude"),
        result: Ok(vec!["one".into(), "two".into()]),
    });
    settings.render();
    assert!(settings.shows("2 models to pick from"));
    assert!(fields(&settings)[0].downcast_ref::<NSComboBox>().is_some());
    assert!(settings.find_button("Try Again").is_none());
}

fn each_service_has_a_key_field_of_its_own(mtm: MainThreadMarker) {
    let mut settings = on_page(mtm, TEXT);
    let fields = views::<NSSecureTextField>(&settings.window);
    let [dictation, voice, text] = &*fields else {
        panic!("expected three key fields");
    };
    assert!(dictation.isHiddenOrHasHiddenAncestor());
    assert!(voice.isHiddenOrHasHiddenAncestor());
    type_into(&settings, text, SECRET);
    let edited = Action::Text(TextAction::EditKey { empty: false });
    assert_eq!(settings.settle(), [edited]);
    let saved = Action::Text(TextAction::SaveKey(ApiKey::new(SECRET)));
    assert_eq!(settings.click("Save"), [saved]);

    settings.model.answer(Answer::KeySaved {
        account: "text.claude".into(),
        result: Ok(()),
    });
    settings
        .model
        .act(Action::Text(TextAction::Choose("local")));
    settings.render();
    assert!(text.isHiddenOrHasHiddenAncestor(), "it needs no key");
}

fn names_and_text_fields_are_in_line(mtm: MainThreadMarker) {
    let left = |view: &NSView| view.convertRect_toView(view.bounds(), None).origin.x;
    let mut settings = on_page(mtm, TEXT);
    settings.window.layoutIfNeeded();
    let key = left(&field_named::<NSSecureTextField>(&settings, "API key"));
    let model = left(&field_named::<NSTextField>(&settings, "Model"));
    assert!((key - model).abs() < 0.5, "{key} and {model}");

    let sidebar = views::<NSTableView>(&settings.window).remove(0);
    let names = |place: usize| {
        let cell = sidebar.viewAtColumn_row_makeIfNecessary(0, place.cast_signed(), true);
        let mut labels = cell.unwrap().subviews().into_iter();
        left(
            &labels
                .find_map(|view| view.downcast::<NSTextField>().ok())
                .unwrap(),
        )
    };
    assert!((names(0) - names(GENERAL)).abs() < 0.5, "the logo's name");

    turn_to(&mut settings, PROMPTS);
    settings.click_icon("Edit Refine message");
    settings.window.layoutIfNeeded();
    let name = left(&field_named::<NSTextField>(&settings, "Prompt name"));
    assert!((key - name).abs() < 0.5, "{key} and {name}");
}

fn every_page_is_accepted_on_a_screen_and_fits_its_width(mtm: MainThreadMarker) {
    for place in [GENERAL, DICTATION, PROMPTS, AUDIO, TEXT, ABOUT] {
        let mut settings = on_page(mtm, place);
        let window = settings.window.clone();
        show_unseen(&window, || {
            if place == PROMPTS {
                settings.click_icon("Edit Refine message");
                settings.click("Delete…");
            }
        });
        let content = window.contentView().unwrap();
        for button in views::<NSButton>(&window) {
            if button.isHiddenOrHasHiddenAncestor() {
                continue;
            }
            let frame = button.convertRect_toView(button.bounds(), Some(&content));
            let title = button.title();
            assert!(frame.min().x >= 190.0, "{title} is not under the sidebar");
            assert!(frame.max().x <= content.frame().size.width, "{title}");
            assert!(
                frame.size.width + 1.0 >= button.fittingSize().width,
                "{title}"
            );
        }
    }
}

fn a_page_starts_at_its_top(mtm: MainThreadMarker) {
    let mut settings = Fixture::ready(mtm, true);
    let window = settings.window.clone();
    window.layoutIfNeeded();
    let scroll = page_of(&window);
    let top = scroll.documentVisibleRect().origin.y;
    let clip = scroll.contentView();
    clip.scrollToPoint(NSPoint::new(0.0, top + 40.0));
    settings.render();
    assert!((scroll.documentVisibleRect().origin.y - top - 40.0).abs() < 1.0);
    turn_to(&mut settings, PROMPTS);
    assert!((scroll.documentVisibleRect().origin.y - top).abs() < 1.0);
}

fn audio_fits_with_every_language_chosen(mtm: MainThreadMarker) {
    let speech = micropop::audio::all();
    let services = speech.iter().map(|one| AudioInfo::from(&**one));
    let voices = micropop::voice::all();
    let voices = voices.iter().map(|one| VoiceInfo::from(&**one));
    let mut model = SettingsModel::new(services.collect()).with_voices(voices.collect());
    model.loaded(Ok(Settings::default()));
    model.open();
    model.act(Action::Voice(VoiceAction::Choose("deepgram")));
    model.show_pane(Pane::Audio);
    model.answer(Answer::KeyFound {
        account: "audio.macos".into(),
        found: Ok(true),
    });
    for value in ["en", "uk", "de"] {
        let option = "languages";
        model.act(Action::Audio(AudioAction::Pick { option, value }));
    }
    let (settings, window) = with_window(mtm, || SettingsWindow::new(mtm, |_| {}));
    settings.render(&model);
    window.layoutIfNeeded();
    let scroll = page_of(&window);
    let page = scroll.documentView().unwrap().frame().size.height;
    let room = scroll.frame().size.height - scroll.contentInsets().top;
    assert!(page <= room, "{page} in {room}");
}

/// The view that scrolls the page; the sidebar has one too.
fn page_of(window: &NSWindow) -> Retained<NSScrollView> {
    views::<NSScrollView>(window)
        .into_iter()
        .find(|scroll| {
            let page = scroll.documentView();
            page.is_some_and(|page| page.downcast::<NSTableView>().is_err())
        })
        .unwrap()
}

run_checks![
    headings_in_the_sidebar_are_no_pages,
    opening_micropop_can_start_a_dictation,
    the_general_page_changes_the_theme_sounds_and_history,
    opening_at_login_is_a_switch,
    permissions_say_whether_they_are_given_and_help_to_give_them,
    getting_the_keyboard_is_reported,
    audio_fits_with_every_language_chosen,
    the_sidebar_turns_the_pages,
    the_translation_page_changes_languages_and_how_to_translate,
    a_feature_can_have_a_model_of_its_own,
    a_prompt_is_edited_in_place,
    another_prompt_brings_its_own_texts_into_the_editor,
    going_back_leaves_the_prompt_but_not_the_page,
    recording_a_prompt_s_shortcut_takes_the_keys,
    prompts_are_dragged_into_another_order,
    languages_are_dragged_into_another_order,
    a_prompt_is_deleted_from_the_list_after_a_question,
    typing_searches_the_models_and_return_takes_the_highlighted_one,
    leaving_a_search_keeps_the_model_unless_the_name_is_whole_or_new,
    escape_brings_the_model_back_and_closing_the_window_does_not_lose_a_name,
    a_model_is_picked_with_the_mouse,
    the_model_row_says_what_is_going_on,
    each_service_has_a_key_field_of_its_own,
    names_and_text_fields_are_in_line,
    every_page_is_accepted_on_a_screen_and_fits_its_width,
    a_page_starts_at_its_top,
    about_says_what_micropop_is_and_links_to_the_website,
    a_saved_key_shows_only_as_a_placeholder,
    typing_reports_an_edit_and_the_buttons_carry_the_key,
    once_saved_the_key_is_gone_from_the_field_and_undo_does_not_bring_it_back,
    delete_in_an_untouched_field_offers_to_remove_the_key,
    a_late_answer_does_not_disturb_typing,
    command_a_and_z_work_in_the_key_field,
    keys_are_recorded_only_while_recording,
    losing_the_keyboard_and_closing_are_reported,
    the_voice_is_chosen_below_the_audio_provider,
    the_key_of_a_voice_has_a_row_unless_it_is_shown_above,
    the_models_of_an_audio_provider_can_be_searched,
    several_choices_are_added_from_a_menu_up_to_the_limit,
    a_choice_is_removed_with_a_click_or_the_keyboard,
    another_service_brings_its_own_options,
    an_audio_provider_without_a_key_has_no_field_for_one,
    unreadable_settings_lock_the_window_until_confirmed,
    macos_keeps_no_picture_of_the_window,
    macos_accepts_the_window_on_a_screen,
    a_closed_window_is_freed_with_what_it_held,
];
