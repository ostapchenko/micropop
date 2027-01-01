//! The Dictation pop-up with real `AppKit` objects, on the main thread.
//!
//! The window is never visible and events go straight to it, so nothing reaches the screen, the
//! keyboard or the clipboard. Cut and paste use the clipboard and are left to a check by hand.

#![allow(
    clippy::unwrap_used,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use micropop::app::Command;
use micropop::dictation::{Event, Next, State};
use micropop::keyboard::{key_code_for, key_for};
use micropop::level::Level;
use micropop::microphones::{Device, Devices, MenuEvent};
use micropop::services::{Choice, Switcher};
use micropop::services::{Failure, FailureKind};
use micropop::typing::{key_events, single_line};
use micropop::ui::dictation_popup::{DictationPopup, Menu, Stage};
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBox, NSButton, NSEvent, NSEventModifierFlags, NSEventType, NSPopUpButton,
    NSPopUpButtonWillPopUpNotification, NSTextField, NSTextInputClient, NSTextView, NSView,
    NSWindow,
};
use objc2_foundation::{
    NSDate, NSNotFound, NSNotificationCenter, NSPoint, NSRange, NSRunLoop, NSString,
};
use support::{key_event, run_checks, show_unseen, views, with_window};

const A: u16 = 0;
const RETURN: u16 = 36;
const TAB: u16 = 48;
const DELETE: u16 = 51;
const KEYPAD_ENTER: u16 = 76;
const ESCAPE: u16 = 53;

const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();
const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;

const ENTER: Event = Event::Enter { repeat: false };

/// A hidden pop-up, the views found in it and the events it has sent.
struct Fixture {
    mtm: MainThreadMarker,
    popup: DictationPopup,
    window: Retained<NSWindow>,
    text: Retained<NSTextView>,
    events: Rc<RefCell<Vec<Event>>>,
    /// What the menus have sent.
    menu: Rc<RefCell<Vec<Menu>>>,
    level: Level,
    commands: Rc<RefCell<Vec<Command>>>,
}

impl Fixture {
    fn new(mtm: MainThreadMarker) -> Self {
        let events = Rc::<RefCell<Vec<Event>>>::default();
        let menu = Rc::<RefCell<Vec<Menu>>>::default();
        let level = Level::default();
        let commands = Rc::<RefCell<Vec<Command>>>::default();
        let (popup, window) = with_window(mtm, || {
            let events = Rc::clone(&events);
            let menu = Rc::clone(&menu);
            let commands = Rc::clone(&commands);
            DictationPopup::new(
                mtm,
                level.clone(),
                move |event| events.borrow_mut().push(event),
                |_| {},
                move |event| menu.borrow_mut().push(event),
                move |command| commands.borrow_mut().push(command),
            )
        });
        let text = views::<NSTextView>(&window).remove(0);
        window.makeFirstResponder(Some(&text));
        Self {
            mtm,
            popup,
            window,
            text,
            events,
            menu,
            level,
            commands,
        }
    }

    /// The menu `VoiceOver` calls this.
    fn menu_named(&self, name: &str) -> Retained<NSPopUpButton> {
        let menus = views::<NSPopUpButton>(&self.window).into_iter();
        let mut named = menus.filter(|menu| {
            let label = menu.accessibilityLabel();
            label.is_some_and(|label| label.to_string() == name)
        });
        named.next().unwrap()
    }

    /// A pop-up whose dictation has finished with this text.
    fn finished(mtm: MainThreadMarker, text: &str) -> Self {
        let fixture = Self::new(mtm);
        fixture
            .popup
            .render(&Stage::Running(State::Listening), text, None);
        fixture
            .popup
            .render(&Stage::Running(State::Finished), text, None);
        fixture
    }

    fn event(&self, code: u16, modifiers: NSEventModifierFlags, repeat: bool) -> Retained<NSEvent> {
        // What the keys used here type; the others are recognised by their code.
        let characters = match code {
            A => "a",
            TAB => "\t",
            DELETE => "\u{7f}",
            _ => "",
        };
        key_event(
            &self.window,
            NSEventType::KeyDown,
            code,
            characters,
            modifiers,
            repeat,
        )
    }

    /// Delivers a key as `AppKit` delivers plain keys.
    fn press(&self, code: u16, modifiers: NSEventModifierFlags) {
        self.window.sendEvent(&self.event(code, modifiers, false));
    }

    /// Delivers a key as `AppKit` delivers shortcuts, and returns whether it was taken.
    fn offer(&self, code: u16, modifiers: NSEventModifierFlags) -> bool {
        self.window
            .performKeyEquivalent(&self.event(code, modifiers, false))
    }

    /// Command and a letter, wherever the active layout has it.
    fn command(&self, letter: char) -> bool {
        self.offer(key_code_for(self.mtm, letter), COMMAND)
    }

    /// Replaces the selection, as typing does.
    fn type_text(&self, text: &str) {
        let text = NSString::from_str(text);
        // SAFETY: the text is a string, which this method takes.
        unsafe { self.text.insertText_replacementRange(&text, nowhere()) };
    }

    /// Starts a word in an input method, without accepting it.
    fn compose(&self, text: &str) {
        let text = NSString::from_str(text);
        let cursor = NSRange::new(text.length(), 0);
        // SAFETY: the text is a string, which this method takes.
        unsafe {
            self.text
                .setMarkedText_selectedRange_replacementRange(&text, cursor, nowhere());
        }
        assert!(self.composing(), "the text view is composing");
    }

    fn composing(&self) -> bool {
        NSTextInputClient::hasMarkedText(&*self.text)
    }

    /// Hands a key back to the text view, as an input method does.
    fn hand_back(&self, command: Sel) {
        // SAFETY: the command is one of the text view's own, sent as input methods send it.
        let () = unsafe { msg_send![&*self.text, doCommandBySelector: command] };
    }

    fn select(&self, start: usize, length: usize) {
        self.text.setSelectedRange(NSRange::new(start, length));
    }

    fn selected(&self) -> (usize, usize) {
        let range = NSTextInputClient::selectedRange(&*self.text);
        (range.location, range.length)
    }

    fn text(&self) -> String {
        self.text.string().to_string()
    }

    /// The events since the last call.
    fn events(&self) -> Vec<Event> {
        self.events.take()
    }

    /// The titles of the buttons. Listen is only a symbol.
    fn visible_buttons(&self) -> Vec<String> {
        views::<NSButton>(&self.window)
            .iter()
            .filter(|button| !button.isHiddenOrHasHiddenAncestor())
            .map(|button| button.title().to_string())
            .collect()
    }

    fn shows(&self, label: &str) -> bool {
        views::<NSTextField>(&self.window)
            .iter()
            .any(|field| field.stringValue().to_string() == label)
    }
}

/// The range that means "at the cursor".
fn nowhere() -> NSRange {
    NSRange::new(usize::try_from(NSNotFound).unwrap(), 0)
}

fn edited(text: &str) -> Event {
    Event::Edited(text.into())
}

fn copied(selection: Option<&str>) -> Event {
    Event::Copy {
        selection: selection.map(Into::into),
    }
}

fn failed() -> State {
    State::Failed(Failure {
        kind: FailureKind::NoKey,
        message: "No API key".into(),
    })
}

fn a_key_sent_as_an_event_reports_once(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.press(RETURN, NONE);
    assert_eq!(popup.events(), [ENTER]);
    popup.press(KEYPAD_ENTER, NSEventModifierFlags::NumericPad);
    assert_eq!(popup.events(), [ENTER]);
    popup.press(ESCAPE, NONE);
    assert_eq!(popup.events(), [Event::Escape]);
    popup.window.sendEvent(&popup.event(RETURN, NONE, true));
    assert_eq!(popup.events(), [Event::Enter { repeat: true }]);
    assert_eq!(popup.text(), "hello");
}

fn a_key_offered_as_a_shortcut_reports_once_and_is_taken(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    assert!(popup.offer(RETURN, NONE));
    assert_eq!(popup.events(), [ENTER]);
    assert!(popup.offer(ESCAPE, NONE));
    assert_eq!(popup.events(), [Event::Escape]);
    assert!(popup.command('c'));
    assert_eq!(popup.events(), [copied(None)], "nothing is selected");
}

fn enter_on_a_focused_button_does_not_click_it(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    for button in views::<NSButton>(&popup.window)
        .iter()
        .filter(|button| !button.isHiddenOrHasHiddenAncestor())
    {
        assert!(popup.window.makeFirstResponder(Some(button)));
        popup.press(RETURN, NONE);
        assert_eq!(popup.events(), [ENTER]);
        assert!(popup.offer(RETURN, NONE));
        assert_eq!(popup.events(), [ENTER]);
    }
}

fn the_microphone_menu_offers_every_device_and_reports_the_choice(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let menu = popup.menu_named("Microphone");
    assert!(menu.isHidden());
    // Two of the same name, and one too long for the row.
    let devices = Devices {
        all: ["Same", "Same", &"Long".repeat(40)]
            .iter()
            .zip(1..)
            .map(|(name, id)| Device {
                id: id.to_string(),
                name: (*name).to_owned(),
            })
            .collect(),
        default: Some("Built-in".into()),
    };
    let width = popup.window.frame().size.width;

    popup.popup.set_microphones(&devices, Some(&devices.all[2]));

    assert!(!menu.isHidden());
    // The separator counts as one.
    assert_eq!(menu.numberOfItems(), 5);
    assert_eq!(menu.indexOfSelectedItem(), 4);
    assert!(menu.frame().size.width <= 230.0);
    assert!((popup.window.frame().size.width - width).abs() < 1.0);

    menu.selectItemAtIndex(3);
    // SAFETY: the action is the one the menu sends itself, with the menu as the sender.
    unsafe { menu.sendAction_to(menu.action(), menu.target().as_deref()) };
    menu.selectItemAtIndex(0);
    // SAFETY: as above.
    unsafe { menu.sendAction_to(menu.action(), menu.target().as_deref()) };
    assert_eq!(
        popup.menu.take(),
        [
            Menu::Microphone(MenuEvent::Chosen(Some(devices.all[1].clone()))),
            Menu::Microphone(MenuEvent::Chosen(None)),
        ]
    );
    assert_eq!(popup.events(), []);
}

fn languages_are_offered_only_if_there_are_some_to_switch_between(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let menu = popup.menu_named("Language");
    assert!(menu.isHidden());
    let choice = |value, label| Choice { value, label };
    let choices = vec![
        choice("zh-HK", "Chinese (Cantonese)"),
        choice("uk", "Ukrainian"),
    ];
    let languages = Switcher {
        option: "languages",
        active: choices[0],
        choices,
    };
    let width = popup.window.frame().size.width;
    popup.popup.render(&Stage::WaitingForPermission, "", None);
    let long = Devices {
        all: Vec::new(),
        default: Some("Long".repeat(40)),
    };
    popup.popup.set_microphones(&long, None);
    popup.popup.set_languages(Some(&languages));
    popup.window.layoutIfNeeded();
    assert!(!menu.isHidden());
    assert_eq!(menu.numberOfItems(), 2);
    assert_eq!(menu.indexOfSelectedItem(), 0);
    assert!((popup.window.frame().size.width - width).abs() < 1.0);
    assert!(menu.frame().size.width + 1.0 >= menu.intrinsicContentSize().width);
    let status = views::<NSTextField>(&popup.window).remove(0);
    assert!(status.frame().size.width + 1.0 >= status.intrinsicContentSize().width);

    menu.selectItemAtIndex(1);
    // SAFETY: the action is the one the menu sends itself, with the menu as the sender.
    unsafe { menu.sendAction_to(menu.action(), menu.target().as_deref()) };
    assert_eq!(popup.menu.take(), [Menu::Language("uk")]);

    popup.popup.set_languages(None);
    assert!(menu.isHidden());
}

fn the_menus_are_never_squeezed(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let choice = |value, label| Choice { value, label };
    let choices = vec![
        choice("zh-HK", "Chinese (Cantonese)"),
        choice("uk", "Ukrainian"),
    ];
    popup.popup.set_languages(Some(&Switcher {
        option: "languages",
        active: choices[0],
        choices,
    }));
    let devices = Devices {
        all: Vec::new(),
        default: Some("MacBook Pro Microphone".into()),
    };
    popup.popup.set_microphones(&devices, None);
    let menu = popup.menu_named("Microphone");
    for (stage, is_shown) in [
        (Stage::Starting, true),
        (Stage::WaitingForPermission, false),
        (Stage::Running(State::Listening), true),
        (Stage::Running(State::Finished), false),
        (Stage::Running(failed()), true),
    ] {
        popup.popup.render(&stage, "words", None);
        popup.window.layoutIfNeeded();
        assert_eq!(!menu.isHidden(), is_shown, "{stage:?}");
        assert!(!is_shown || menu.frame().size.width > 150.0, "{stage:?}");
    }
}

fn opening_the_microphone_menu_is_reported(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let menu = popup.menu_named("Microphone");
    // SAFETY: the constant is an immutable string that AppKit provides.
    let name = unsafe { NSPopUpButtonWillPopUpNotification };
    // SAFETY: the menu posts this itself when it opens, with itself as the object.
    unsafe {
        NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(&menu));
    }
    assert_eq!(popup.menu.take(), [Menu::Microphone(MenuEvent::Opened)]);
}

fn copy_carries_the_selection_or_none(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello world");
    popup.select(0, 5);
    popup.command('c');
    assert_eq!(popup.events(), [copied(Some("hello"))]);
    popup.select(5, 0);
    popup.command('c');
    assert_eq!(popup.events(), [copied(None)]);
}

fn command_a_selects_everything(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(2, 0);
    assert!(popup.command('a'));
    assert_eq!(popup.selected(), (0, 5));
}

fn shift_enter_adds_a_line_once_finished(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello world");
    popup.select(5, 0);
    popup.press(RETURN, SHIFT);
    assert_eq!(popup.text(), "hello\n world");
    assert_eq!(popup.events(), [edited("hello\n world")]);
}

fn live_text_cannot_be_changed(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(5, 0);
    popup.type_text("!");
    popup.events();

    // The same text again, so there is still an edit that could be undone.
    popup
        .popup
        .render(&Stage::Running(State::Listening), "hello!", None);
    assert!(popup.text.undoManager().unwrap().canUndo());
    popup.press(RETURN, SHIFT);
    popup.command('z');

    assert_eq!(popup.text(), "hello!");
    assert_eq!(popup.events(), []);
}

/// That no key made `AppKit` beep is checked for every check, in `support::run`.
fn typing_while_listening_is_ignored_silently(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup
        .popup
        .render(&Stage::Running(State::Listening), "hello", None);
    for modifiers in [NONE, SHIFT, NSEventModifierFlags::Control] {
        for key in [A, TAB, DELETE] {
            popup.press(key, modifiers);
        }
    }
    assert_eq!(popup.text(), "hello");
    assert_eq!(popup.events(), []);
}

fn command_z_undoes_an_edit_once_finished(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(5, 0);
    popup.type_text("!");
    assert_eq!(popup.events(), [edited("hello!")]);
    assert!(popup.command('z'));
    assert_eq!(popup.text(), "hello");
    assert_eq!(popup.events(), [edited("hello")]);

    assert!(popup.command('y'));
    assert_eq!(popup.text(), "hello!");
    assert_eq!(popup.events(), [edited("hello!")]);
    assert!(popup.command('y'), "with nothing to redo it does nothing");
    assert_eq!(popup.text(), "hello!");
    assert_eq!(popup.commands.take(), [], "History stays closed");
}

fn only_text_that_can_be_edited_is_in_a_field(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let has_field = || {
        let boxes = views::<NSBox>(&popup.window);
        // The logo has one too, but a small one.
        let mut fields = boxes.iter().filter(|one| one.frame().size.width > 100.0);
        fields.any(|one| !one.isHiddenOrHasHiddenAncestor())
    };
    let render = |state| popup.popup.render(&Stage::Running(state), "hello", None);
    render(State::Listening);
    assert!(!has_field());
    let height = popup.window.frame().size.height;
    render(State::Finished);
    assert!(has_field() && popup.shows("Ready to edit or insert"));
    assert!((popup.window.frame().size.height - height).abs() < 12.0);
    render(State::Listening);
    assert!(!has_field());
}

fn finished_text_has_the_cursor_at_its_end_and_nothing_selected(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    assert_eq!(popup.selected(), (5, 0));
    popup.type_text("!");
    assert_eq!(popup.text(), "hello!", "a key adds and replaces nothing");
    popup.select(2, 1);
    popup
        .popup
        .render(&Stage::Running(State::Finished), "hello", None);
    assert_eq!(popup.selected(), (2, 1));
}

fn the_buttons_below_a_finished_text_are_in_line(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.window.layoutIfNeeded();
    let frame = |name: &str| {
        let mut buttons = views::<NSButton>(&popup.window).into_iter();
        let named = |button: &Retained<NSButton>| {
            let label = button.accessibilityLabel();
            button.title().to_string() == name
                || label.is_some_and(|label| label.to_string() == name)
        };
        let button = buttons.find(named).unwrap();
        button.convertRect_toView(button.bounds(), None)
    };
    let copy = frame("Copy");
    let listen = frame("Listen");
    assert_eq!(
        (listen.min().y, listen.max().y),
        (copy.min().y, copy.max().y)
    );
}

fn a_late_render_keeps_edits_and_cursor(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(5, 0);
    popup.type_text(" you");
    popup.select(3, 0);
    popup
        .popup
        .render(&Stage::Running(State::Finished), "hello", None);
    assert_eq!(popup.text(), "hello you");
    assert_eq!(popup.selected(), (3, 0));
}

fn rendering_reports_no_edits(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup
        .popup
        .render(&Stage::Running(State::Listening), "", None);
    popup
        .popup
        .render(&Stage::Running(State::Listening), "one", None);
    popup
        .popup
        .render(&Stage::Running(failed()), "one two", None);
    assert_eq!(popup.events(), []);
}

fn enter_and_escape_belong_to_an_input_method(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(5, 0);
    popup.compose("ni");
    popup.events();
    assert!(!popup.offer(RETURN, NONE));
    assert!(!popup.offer(ESCAPE, NONE));
    assert_eq!(popup.events(), []);

    popup.type_text("你");
    popup.hand_back(sel!(insertNewline:));
    popup.hand_back(sel!(cancelOperation:));
    assert_eq!(popup.text(), "hello你");
    assert_eq!(popup.events(), [edited("hello你")]);
}

fn a_word_left_unfinished_is_not_an_edit_of_the_next_dictation(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(5, 0);
    popup.compose("ni");
    popup.command('c');
    popup.events();

    popup.popup.hide();
    assert!(!popup.composing(), "hiding ends the word");
    popup
        .popup
        .render(&Stage::Running(State::Listening), "", None);

    assert_eq!(popup.events(), []);
    assert_eq!(popup.text(), "");
}

fn hiding_empties_the_text_without_reporting_an_edit(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(5, 0);
    popup.type_text(" you");
    popup.events();

    popup.popup.hide();

    assert_eq!(popup.text(), "");
    assert!(!popup.text.undoManager().unwrap().canUndo());
    assert_eq!(popup.events(), []);
}

/// As after an insert that failed.
fn a_pop_up_brought_back_shows_its_text_again(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.popup.hide();
    popup
        .popup
        .render(&Stage::Running(State::Finished), "hello, edited", None);
    assert_eq!(popup.text(), "hello, edited");
    assert_eq!(popup.selected(), (13, 0));
    assert_eq!(popup.visible_buttons(), ["Insert", "Copy", ""]);
    assert_eq!(popup.events(), []);
}

fn listening_again_without_hiding_reports_no_edit(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.select(5, 0);
    popup.compose("ni");
    popup.events();
    popup
        .popup
        .render(&Stage::Running(State::Listening), "", None);
    assert_eq!(popup.events(), []);
    assert_eq!(popup.text(), "");
}

fn undo_does_not_bring_back_an_earlier_dictation(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "secret");
    popup.select(0, 6);
    popup.type_text("");
    assert_eq!(popup.text(), "");
    popup.events();

    popup.popup.hide();
    popup.popup.render(&Stage::Running(failed()), "", None);
    popup.command('z');

    assert_eq!(popup.text(), "");
    assert_eq!(popup.events(), []);
}

fn a_failure_without_text_offers_only_closing(mtm: MainThreadMarker) {
    const FULL_HINT: &str = "Enter insert · ⌘C copy · Esc close";
    let popup = Fixture::new(mtm);
    popup.popup.render(&Stage::Running(failed()), "", None);
    assert_eq!(popup.visible_buttons(), [""; 0]);
    assert!(popup.shows("Esc close"));

    popup.type_text("a");
    assert_eq!(popup.visible_buttons(), ["Insert", "Copy", ""]);
    assert!(popup.shows(FULL_HINT));

    popup.select(0, 1);
    popup.type_text("");
    assert_eq!(popup.visible_buttons(), [""; 0]);
    assert!(popup.shows("Esc close"));

    popup.popup.hide();
    popup.popup.render(&Stage::Running(failed()), "words", None);
    assert_eq!(popup.visible_buttons(), ["Insert", "Copy", ""]);
    assert!(popup.shows(FULL_HINT));
}

fn macos_accepts_the_window_on_a_screen(mtm: MainThreadMarker) {
    show_unseen(&Fixture::finished(mtm, "hello").window, || {});
}

/// "Hide Others" in another app must not take the pop-up away while the microphone is on.
fn hiding_the_app_leaves_the_pop_up(mtm: MainThreadMarker) {
    assert!(!Fixture::new(mtm).window.canHide());
}

fn starting_is_not_shown_as_listening(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);

    popup.popup.render(&Stage::Starting, "", None);
    assert!(popup.shows("Starting…"));
    assert!(popup.shows("Enter finish · ⌘C copy · Esc cancel"));

    popup.popup.render(&Stage::WaitingForPermission, "", None);
    assert!(popup.shows("Waiting for microphone permission"));

    popup
        .popup
        .render(&Stage::Running(State::Listening), "", None);
    assert!(popup.shows("Listening"));
}

/// Whether the wave takes in the sound, which it does only while its timer runs.
fn wave_moves(popup: &Fixture) -> bool {
    popup.level.hear(&[0.5; 10]);
    let soon = NSDate::dateWithTimeIntervalSinceNow(0.15);
    NSRunLoop::mainRunLoop().runUntilDate(&soon);
    popup.level.take() <= 0.0
}

fn every_hint_fits_beside_the_wave(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let finishing = |next| State::Finishing { next };
    for state in [
        State::Listening,
        finishing(Next::Review),
        finishing(Next::Insert),
        finishing(Next::Copy),
    ] {
        popup.popup.render(&Stage::Running(state), "", None);
        let hint = views::<NSTextField>(&popup.window)
            .into_iter()
            .find(|field| field.stringValue().to_string().contains("Esc cancel"))
            .unwrap();
        // SAFETY: the superview is alive as long as the window, which the fixture holds.
        let row = unsafe { hint.superview() }.unwrap();
        assert!(hint.frame().size.width >= hint.intrinsicContentSize().width);
        // A label reaches 2 points past its text on each side.
        let (left, right) = (hint.frame().origin.x, hint.frame().max().x);
        let bar = row.subviews().objectAtIndex(0).frame().max().x;
        assert!(bar > 0.0 && left >= bar && right <= row.frame().size.width + 2.0);
    }
}

fn the_microphone_beside_the_wave_finishes_the_dictation(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let microphone = || {
        let mut buttons = views::<NSButton>(&popup.window).into_iter();
        buttons.find(|button| {
            let label = button.accessibilityLabel().map(|label| label.to_string());
            label.as_deref() == Some("Stop dictating") && !button.isHiddenOrHasHiddenAncestor()
        })
    };
    let render = |state| popup.popup.render(&Stage::Running(state), "hello", None);
    render(State::Listening);
    // SAFETY: the sender may be anything, also nothing.
    unsafe { microphone().unwrap().performClick(None) };
    assert_eq!(popup.events(), [Event::Enter { repeat: false }]);
    render(State::Finished);
    assert!(microphone().is_none());
}

fn the_pop_up_can_be_dragged_everywhere_but_on_what_takes_clicks(mtm: MainThreadMarker) {
    let popup = Fixture::finished(mtm, "hello");
    popup.popup.set_microphones(&Devices::default(), None);
    let middle = |view: &NSView| {
        let bounds = view.convertRect_toView(view.bounds(), None);
        NSPoint::new(
            bounds.origin.x + bounds.size.width / 2.0,
            bounds.origin.y + bounds.size.height / 2.0,
        )
    };
    let status = views::<NSTextField>(&popup.window).remove(0);
    let edge = NSPoint::new(5.0, popup.window.frame().size.height / 2.0);

    assert!(popup.popup.is_handle(edge));
    assert!(popup.popup.is_handle(middle(&status)));
    let mut buttons = views::<NSButton>(&popup.window);
    buttons.retain(|button| !button.isHiddenOrHasHiddenAncestor());
    // Insert, Copy and Listen.
    assert_eq!(buttons.len(), 3);
    for button in &buttons {
        assert!(!popup.popup.is_handle(middle(button)));
    }
    // Finished text is for selecting and editing, live text is not.
    assert!(!popup.popup.is_handle(middle(&popup.text)));
    popup
        .popup
        .render(&Stage::Running(State::Listening), "hello", None);
    assert!(popup.popup.is_handle(middle(&popup.text)));
    let microphones = popup.menu_named("Microphone");
    assert!(!popup.popup.is_handle(middle(&microphones)));
}

fn command_comma_h_and_q_run_commands(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    for state in [State::Listening, State::Finished] {
        popup.popup.render(&Stage::Running(state), "hello", None);
        assert!(popup.command(','));
        assert!(popup.command('h'));
        assert!(popup.command('q'));
        assert_eq!(
            popup.commands.take(),
            [Command::Settings, Command::History, Command::Quit]
        );
    }
    assert_eq!(popup.events(), []);
}

fn the_wave_moves_only_while_listening(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    let render = |stage: &Stage| popup.popup.render(stage, "", None);
    render(&Stage::Starting);
    assert!(!wave_moves(&popup));
    render(&Stage::Running(State::Listening));
    assert!(wave_moves(&popup));
    let height = popup.window.frame().size.height;
    render(&Stage::Running(State::Finished));
    assert!((popup.window.frame().size.height - height).abs() < 1.0);
    assert!(!wave_moves(&popup));
    render(&Stage::Running(State::Listening));
    assert!(wave_moves(&popup));
    popup.popup.hide();
    assert!(!wave_moves(&popup));
}

/// What a text view holds after Micropop typed this into it.
fn typed(mtm: MainThreadMarker, text: &str) -> String {
    let popup = Fixture::finished(mtm, "");
    for character in single_line(text).chars() {
        for event in key_events(character, key_for(mtm, character)).unwrap() {
            // Straight to the window rather than posted, so no other app gets it.
            let event = NSEvent::eventWithCGEvent(&event).unwrap();
            popup.window.sendEvent(&event);
        }
    }
    popup.text.string().to_string()
}

fn every_typed_character_arrives_whatever_the_layout(mtm: MainThreadMarker) {
    for text in [
        "Hello, World! It's 5:30 (50%) - \"yes\" @#$&*+=/\\?",
        "Привіт, Світе! Її ґанок",
        "naïve café, größer, ¿qué?",
        "☕ 👍 €",
    ] {
        assert_eq!(typed(mtm, text), text);
    }
}

fn typed_line_breaks_arrive_as_spaces(mtm: MainThreadMarker) {
    assert_eq!(typed(mtm, "one\ntwo\r\n\tthree"), "one two three");
}

run_checks![
    command_comma_h_and_q_run_commands,
    the_pop_up_can_be_dragged_everywhere_but_on_what_takes_clicks,
    every_hint_fits_beside_the_wave,
    the_microphone_beside_the_wave_finishes_the_dictation,
    the_wave_moves_only_while_listening,
    every_typed_character_arrives_whatever_the_layout,
    typed_line_breaks_arrive_as_spaces,
    a_key_sent_as_an_event_reports_once,
    a_key_offered_as_a_shortcut_reports_once_and_is_taken,
    enter_on_a_focused_button_does_not_click_it,
    the_microphone_menu_offers_every_device_and_reports_the_choice,
    the_menus_are_never_squeezed,
    opening_the_microphone_menu_is_reported,
    languages_are_offered_only_if_there_are_some_to_switch_between,
    copy_carries_the_selection_or_none,
    command_a_selects_everything,
    shift_enter_adds_a_line_once_finished,
    live_text_cannot_be_changed,
    typing_while_listening_is_ignored_silently,
    command_z_undoes_an_edit_once_finished,
    finished_text_has_the_cursor_at_its_end_and_nothing_selected,
    the_buttons_below_a_finished_text_are_in_line,
    only_text_that_can_be_edited_is_in_a_field,
    a_late_render_keeps_edits_and_cursor,
    rendering_reports_no_edits,
    enter_and_escape_belong_to_an_input_method,
    a_word_left_unfinished_is_not_an_edit_of_the_next_dictation,
    hiding_empties_the_text_without_reporting_an_edit,
    a_pop_up_brought_back_shows_its_text_again,
    listening_again_without_hiding_reports_no_edit,
    undo_does_not_bring_back_an_earlier_dictation,
    a_failure_without_text_offers_only_closing,
    macos_accepts_the_window_on_a_screen,
    hiding_the_app_leaves_the_pop_up,
    starting_is_not_shown_as_listening,
];
