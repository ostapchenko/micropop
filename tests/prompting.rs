//! The prompt pop-up with real `AppKit` objects, on the main thread.
//!
//! The window is never visible and events go straight to it, so nothing reaches the screen, the
//! keyboard or the clipboard. Cut and paste use the clipboard and are left to a check by hand.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use micropop::keyboard::key_code_for;
use micropop::level::Level;
use micropop::notice::Notice;
use micropop::prompting::{Cursor, Event, Prompting, Selected};
use micropop::speech::core::SpeechEvent;
use micropop::text::{Message, Role, TextEvent};
use micropop::ui::prompting_popup::{Listening, PromptingPopup, Scene};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSButton, NSEventModifierFlags, NSEventType, NSScrollView, NSTextField,
    NSTextInputClient, NSTextView, NSView, NSWindow, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRange, NSString};
use support::{key_event, run_checks, show_unseen, views, with_window};

const RETURN: u16 = 36;
const ESCAPE: u16 = 53;
const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();
const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;

fn enter(in_answer: bool) -> Event {
    Event::Enter {
        repeat: false,
        in_answer,
    }
}

fn message(role: Role, text: &str) -> Message {
    Message {
        role,
        text: text.into(),
        complete: true,
    }
}

/// A hidden pop-up with the prompt behind it.
struct Fixture {
    mtm: MainThreadMarker,
    popup: PromptingPopup,
    window: Retained<NSWindow>,
    talk: Prompting,
    listening: Listening,
    events: Rc<RefCell<Vec<Event>>>,
}

impl Fixture {
    fn new(mtm: MainThreadMarker, messages: Vec<Message>, draft: &str) -> Self {
        let events = Rc::<RefCell<Vec<Event>>>::default();
        let (popup, window) = with_window(mtm, || {
            let events = Rc::clone(&events);
            PromptingPopup::new(
                mtm,
                Level::default(),
                move |event| events.borrow_mut().push(event),
                |_| {},
                |_| {},
            )
        });
        let fixture = Self {
            mtm,
            popup,
            window,
            talk: Prompting::new(messages, draft.into()),
            listening: Listening::Off,
            events,
        };
        fixture.render();
        fixture.focus(&fixture.draft());
        fixture
    }

    /// With two questions and their answers.
    fn answered(mtm: MainThreadMarker) -> Self {
        let messages = vec![
            message(Role::User, "one"),
            message(Role::Assistant, "first answer"),
            message(Role::User, "two"),
            message(Role::Assistant, "second answer"),
        ];
        Self::new(mtm, messages, "")
    }

    fn render(&self) {
        let scene = Scene {
            title: "Refine message",
            prompting: &self.talk,
            listening: self.listening,
        };
        self.popup.render(&scene, None);
    }

    /// Carries out an event, as the app does.
    fn on(&mut self, event: Event) {
        self.talk.handle(event, Instant::now());
        self.render();
    }

    /// Takes in a piece of an answer and waits until it is typed out.
    fn piece(&mut self, text: &str) {
        self.on(Event::Text(TextEvent::Piece(text.into())));
        self.wait_for_typing();
    }

    fn wait_for_typing(&self) {
        let whole = &self.talk.messages().last().unwrap().text;
        let answer = self.message(self.talk.messages().len() - 1);
        for _ in 0..100 {
            // A line break at the end of an answer is not shown.
            if string(&answer) == whole.trim_end() {
                return;
            }
            support::settle_notifications();
        }
        panic!("the answer was not typed out");
    }

    fn texts(&self) -> Vec<Retained<NSTextView>> {
        views(&self.window)
    }

    /// The text box, which comes after the messages.
    fn draft(&self) -> Retained<NSTextView> {
        self.texts().pop().unwrap()
    }

    fn message(&self, place: usize) -> Retained<NSTextView> {
        self.texts().remove(place)
    }

    fn focus(&self, view: &NSView) {
        assert!(self.window.makeFirstResponder(Some(view)));
    }

    fn press(&self, code: u16, modifiers: NSEventModifierFlags) {
        let event = key_event(
            &self.window,
            NSEventType::KeyDown,
            code,
            "",
            modifiers,
            false,
        );
        self.window.sendEvent(&event);
    }

    fn copy(&self) {
        self.press(key_code_for(self.mtm, 'c'), COMMAND);
    }

    fn type_text(view: &NSTextView, text: &str) {
        let range = NSTextView::selectedRange(view);
        // SAFETY: the text is a string, which this method takes.
        unsafe { view.insertText_replacementRange(&NSString::from_str(text), range) };
    }

    fn sent(&self) -> Vec<Event> {
        self.events.take()
    }

    fn buttons(&self) -> Vec<Retained<NSButton>> {
        views::<NSButton>(&self.window)
            .into_iter()
            .filter(|button| !button.isHiddenOrHasHiddenAncestor())
            .collect()
    }

    /// A button that is only a symbol.
    fn icon(&self, label: &str) -> Option<Retained<NSButton>> {
        self.buttons().into_iter().find(|button| {
            button
                .accessibilityLabel()
                .is_some_and(|known| known.to_string() == label)
        })
    }

    fn click_icon(&self, label: &str) {
        // SAFETY: a missing sender is allowed.
        unsafe { self.icon(label).unwrap().performClick(None) };
    }

    /// Moves the mouse over a view, or away from it, as `AppKit` tells of it.
    fn hover(&self, view: &NSView, enters: bool) {
        let event = key_event(&self.window, NSEventType::KeyDown, 0, "", NONE, false);
        for area in &view.trackingAreas() {
            let Some(owner) = area.owner() else { continue };
            // AppKit's own areas belong to the views themselves.
            if owner.downcast_ref::<NSView>().is_some() {
                continue;
            }
            if enters {
                // SAFETY: the owner implements it, and does not look at the event it takes.
                let () = unsafe { msg_send![&*owner, mouseEntered: &*event] };
            } else {
                // SAFETY: as above.
                let () = unsafe { msg_send![&*owner, mouseExited: &*event] };
            }
        }
    }

    fn titles(&self) -> Vec<String> {
        let buttons = self.buttons();
        buttons
            .iter()
            .map(|button| button.title().to_string())
            .filter(|title| !title.is_empty())
            .collect()
    }

    fn click(&self, title: &str) {
        let buttons = self.buttons();
        let button = buttons
            .iter()
            .find(|button| button.title().to_string() == title);
        // SAFETY: a missing sender is allowed.
        unsafe { button.unwrap().performClick(None) };
    }

    fn shows(&self, label: &str) -> bool {
        views::<NSTextField>(&self.window).iter().any(|field| {
            field.stringValue().to_string() == label && !field.isHiddenOrHasHiddenAncestor()
        })
    }
}

fn string(view: &NSTextView) -> String {
    view.string().to_string()
}

fn what_is_typed_is_reported_and_enter_sends(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm, Vec::new(), "");
    assert!(popup.shows("Refine message"));
    assert!(popup.shows("Esc close"));
    Fixture::type_text(&popup.draft(), "hello");
    assert_eq!(popup.sent(), [Event::DraftEdited("hello".into())]);
    assert!(popup.shows("Enter send · Esc close"));
    popup.press(RETURN, NONE);
    assert_eq!(popup.sent(), [enter(false)]);
    popup.press(RETURN, SHIFT);
    assert_eq!(popup.sent(), [Event::DraftEdited("hello\n".into())]);
    popup.press(ESCAPE, NONE);
    assert_eq!(popup.sent(), [Event::Escape]);
}

fn a_late_render_keeps_what_is_typed_and_sending_empties_the_box(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm, Vec::new(), "");
    Fixture::type_text(&popup.draft(), "hello");
    popup.render();
    assert_eq!(string(&popup.draft()), "hello");
    for event in popup.sent() {
        popup.on(event);
    }
    popup.on(enter(false));
    assert_eq!(string(&popup.draft()), "");
    assert_eq!(string(&popup.message(0)), "hello");
    assert!(popup.shows("Esc stop"));
    assert_eq!(popup.sent(), [], "rendering is not an edit");
}

fn an_answer_grows_and_then_can_be_edited(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm, vec![message(Role::User, "one")], "");
    popup.on(Event::Retry);
    popup.piece("Hel");
    let answer = popup.message(1);
    assert!(!answer.isEditable());
    answer.setSelectedRange(NSRange::new(0, 2));
    popup.piece("lo");
    assert_eq!(string(&answer), "Hello");
    let selected = NSTextView::selectedRange(&answer);
    assert_eq!((selected.location, selected.length), (0, 2));
    assert!(popup.icon("Edit this answer").is_none());
    popup.on(Event::Text(TextEvent::Finished));
    assert!(!answer.isEditable());
    popup.click_icon("Edit this answer");
    assert!(answer.isEditable());
    assert_eq!(popup.sent(), []);
    Fixture::type_text(&answer, "!");
    assert_eq!(popup.sent(), [Event::AnswerEdited("Hello!".into())]);
    popup.render();
    assert_eq!(string(&answer), "Hello!", "a late render keeps the edit");
    popup.press(RETURN, NONE);
    assert_eq!(popup.sent(), [enter(true)]);
    popup.press(ESCAPE, NONE);
    assert_eq!(popup.sent(), [], "it ends the editing first");
    assert!(!answer.isEditable() && string(&answer) == "Hello!");
}

fn answers_have_symbols_for_copy_and_the_latest_for_insert(mtm: MainThreadMarker) {
    let popup = Fixture::answered(mtm);
    let editable: Vec<bool> = popup.texts().iter().map(|view| view.isEditable()).collect();
    assert_eq!(editable, [false, false, false, false, true]);
    assert_eq!(popup.titles(), [""; 0], "no button needs words");
    let count = |label: &str| {
        let buttons = popup.buttons();
        let named = buttons.iter().filter(|button| {
            let known = button.accessibilityLabel();
            known.is_some_and(|known| known.to_string() == label)
        });
        named.count()
    };
    assert_eq!(count("Copy this answer"), 2);
    assert_eq!(count("Insert into the app"), 1);
    assert_eq!(count("Edit this answer"), 1);

    popup.click_icon("Copy this answer");
    assert_eq!(popup.sent(), [Event::CopyMessage(1)]);
    assert!(popup.icon("Copied").is_some(), "it says so for a moment");
    for _ in 0..40 {
        support::settle_notifications();
    }
    assert!(popup.icon("Copied").is_none());

    popup.click_icon("Insert into the app");
    assert_eq!(popup.sent(), [enter(true)]);
    popup.focus(&popup.message(1));
    popup.press(RETURN, NONE);
    assert_eq!(popup.sent(), [enter(false)]);
}

const MARKDOWN: &str = "Use **this** in `zsh`:\n\n```bash\ngit remote -v\ngit fetch --all\n```\n\n\
                        ## Then\n\n1. *Look* at it\n2. See [the docs](https://git-scm.com)\n   - a \
                        detail\n\n> Be careful.\n\n| Name | Use |\n|---|---|\n| origin | yours |\n| \
                        upstream | theirs |";

fn an_answer_looks_as_its_markdown_says(mtm: MainThreadMarker) {
    let popup = Fixture::new(
        mtm,
        vec![
            message(Role::User, "**How?**"),
            message(Role::Assistant, MARKDOWN),
        ],
        "",
    );
    assert_eq!(
        string(&popup.message(0)),
        "**How?**",
        "what was typed stays"
    );
    let answer = popup.message(1);
    let shown = string(&answer);
    assert!(shown.starts_with("Use this in zsh:\ngit remote -v\ngit fetch --all\nThen\n"));
    assert!(!shown.contains(['`', '*', '#', '|', '>']), "{shown}");

    popup.click_icon("Edit this answer");
    assert_eq!(string(&answer), MARKDOWN, "the source is what is edited");
    popup.click_icon("Done editing");
    assert_eq!(string(&answer), shown);
    assert!(popup.window.firstResponder().is_some());
    assert_eq!(popup.sent(), []);

    popup.focus(&answer);
    answer.setSelectedRange(NSRange::new(17, 13));
    popup.copy();
    let code = Selected::Message("git remote -v".into());
    assert_eq!(popup.sent(), [Event::Copy(code)]);
}

fn every_answer_can_be_listened_to_and_stopped(mtm: MainThreadMarker) {
    let popup = Fixture::answered(mtm);
    popup.click_icon("Listen");
    assert_eq!(popup.sent(), [Event::Listen(1)]);
    assert!(popup.icon("Stop").is_none());

    popup.popup.set_reading(Some(3));
    popup.click_icon("Stop");
    assert_eq!(popup.sent(), [Event::Listen(3)]);
    popup.click_icon("Listen");
    assert_eq!(popup.sent(), [Event::Listen(1)]);

    popup.popup.set_reading(None);
    assert!(popup.icon("Stop").is_none());
}

fn the_round_button_sends_and_then_stops(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm, Vec::new(), "");
    assert!(!popup.icon("Send").unwrap().isEnabled(), "nothing to send");
    Fixture::type_text(&popup.draft(), "hello");
    assert!(popup.icon("Send").unwrap().isEnabled());
    popup.sent();
    popup.click_icon("Send");
    assert_eq!(popup.sent(), [enter(false)]);

    popup.on(Event::DraftEdited("hello".into()));
    popup.on(enter(false));
    popup.click_icon("Stop");
    assert_eq!(popup.sent(), [Event::Escape]);
}

fn the_owner_s_messages_are_on_the_right_and_answers_on_the_left(mtm: MainThreadMarker) {
    let popup = Fixture::answered(mtm);
    let content = popup.window.contentView().unwrap();
    let place = |index: usize| {
        let view = popup.message(index);
        view.convertRect_toView(view.bounds(), Some(&content))
    };
    let (mine, answer) = (place(0), place(1));
    let middle = content.frame().size.width / 2.0;
    assert!(mine.min().x > middle, "a short message is a small bubble");
    assert!(answer.min().x < middle / 2.0);
}

fn a_long_message_of_the_owner_wraps_in_its_bubble(mtm: MainThreadMarker) {
    let long = "a few words ".repeat(40);
    let popup = Fixture::new(mtm, vec![message(Role::User, &long)], "");
    let size = popup.message(0).frame().size;
    assert!(size.width > 300.0 && size.width < 400.0, "{}", size.width);
    assert!(size.height > 60.0, "{}", size.height);
}

fn dots_move_from_sending_until_the_answer_is_complete(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm, vec![message(Role::User, "one")], "");
    let waits = |popup: &Fixture| {
        views::<NSView>(&popup.window).iter().any(|view| {
            let label = view.accessibilityLabel();
            label.is_some_and(|label| label.to_string() == "Waiting for the answer")
                && !view.isHiddenOrHasHiddenAncestor()
        })
    };
    assert!(!waits(&popup));
    popup.on(Event::Retry);
    assert!(waits(&popup));
    popup.piece("Hello");
    assert!(waits(&popup));
    popup.on(Event::Text(TextEvent::Finished));
    assert!(!waits(&popup));
}

fn an_answer_is_typed_out_and_can_be_used_once_all_of_it_is_there(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm, vec![message(Role::User, "one")], "");
    popup.on(Event::Retry);
    let whole = "An answer that arrives in one big piece.";
    popup.on(Event::Text(TextEvent::Piece(whole.into())));
    popup.on(Event::Text(TextEvent::Finished));
    let answer = popup.message(1);
    if !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        assert!(string(&answer).len() < whole.len());
        assert!(!answer.isEditable());
    }
    popup.wait_for_typing();
    assert!(popup.icon("Edit this answer").is_some());
    assert!(popup.icon("Copy this answer").is_some());
    assert_eq!(popup.sent(), [], "typing it out is not an edit");
}

fn copy_says_where_the_selection_is(mtm: MainThreadMarker) {
    let mut popup = Fixture::answered(mtm);
    popup.copy();
    assert_eq!(popup.sent(), [Event::Copy(Selected::Nothing)]);

    let early = popup.message(1);
    popup.focus(&early);
    early.setSelectedRange(NSRange::new(0, 5));
    popup.copy();
    let part = Selected::Message("first".into());
    assert_eq!(popup.sent(), [Event::Copy(part)]);

    popup.popup.hide();
    popup.talk = Prompting::new(Vec::new(), "draft".into());
    popup.render();
    let draft = popup.draft();
    popup.focus(&draft);
    draft.setSelectedRange(NSRange::new(0, 2));
    popup.copy();
    assert_eq!(popup.sent(), [Event::Copy(Selected::Draft("dr".into()))]);
}

fn spoken_words_appear_at_the_cursor_and_typing_waits(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm, Vec::new(), "Hi 👋 you");
    popup.draft().setSelectedRange(NSRange::new(5, 0));
    let cursor = popup.popup.cursor();
    let expected = Cursor {
        before: "Hi 👋".into(),
        selected: String::new(),
        after: " you".into(),
    };
    assert_eq!(cursor, expected);
    popup.click_icon("Dictate");
    assert_eq!(popup.sent(), [Event::Microphone(expected.clone())]);

    popup.listening = Listening::On;
    popup.on(Event::Microphone(expected));
    popup.on(Event::Speech(SpeechEvent::Text("to all of".into())));

    let draft = popup.draft();
    assert_eq!(string(&draft), "Hi 👋 to all of you");
    assert_eq!(NSTextView::selectedRange(&draft).location, 15);
    assert!(!draft.isEditable());
    assert!(popup.shows("Listening"));
    popup.listening = Listening::Off;
    popup.on(Event::Speech(SpeechEvent::Finished));
    assert!(draft.isEditable());
    assert_eq!(popup.sent(), []);
}

fn the_voice_bar_fits_beside_the_hint(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm, vec![], "");
    for (listening, words) in [
        (
            Listening::WaitingForPermission,
            "Waiting for microphone permission",
        ),
        (Listening::On, "Listening"),
    ] {
        let scene = Scene {
            title: "Refine message",
            prompting: &popup.talk,
            listening,
        };
        popup.popup.render(&scene, None);
        let label = |text: &str| {
            let mut labels = views::<NSTextField>(&popup.window).into_iter();
            let label = labels.find(|label| label.stringValue().to_string() == text);
            label.unwrap()
        };
        let (words, hint) = (label(words), label("Enter stop · Esc stop"));
        for label in [&words, &hint] {
            assert!(label.frame().size.width >= label.intrinsicContentSize().width);
        }
        let end = words.convertRect_toView(words.bounds(), None).max().x;
        assert!(end <= hint.convertRect_toView(hint.bounds(), None).origin.x);
    }
}

fn an_incomplete_answer_is_marked_and_offers_another_try(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm, vec![message(Role::User, "one")], "");
    assert_eq!(popup.titles(), ["Try Again"]);
    popup.on(Event::Retry);
    assert_eq!(popup.titles(), [""; 0]);
    popup.piece("half");
    assert!(!popup.shows("Incomplete"));
    popup.on(Event::Escape);
    assert!(popup.shows("Incomplete"));
    assert!(popup.titles().contains(&"Try Again".to_owned()));
    popup.click("Try Again");
    assert_eq!(popup.sent(), [Event::Retry]);
    popup.on(Event::Retry);
    assert_eq!(popup.texts().len(), 2, "the old answer is gone");
}

fn a_long_exchange_scrolls_to_its_end_within_the_screen(mtm: MainThreadMarker) {
    let long = "A line of an answer.\n".repeat(200);
    let mut popup = Fixture::new(mtm, vec![message(Role::User, "one")], "");
    popup.on(Event::Retry);
    popup.piece(&long);
    let screen = popup
        .window
        .screen()
        .or_else(|| objc2_app_kit::NSScreen::mainScreen(mtm));
    let Some(screen) = screen else { return };
    let limit = screen.visibleFrame().size.height * 0.6;
    assert!(popup.window.frame().size.height <= limit + 1.0);

    let scroll = views::<NSScrollView>(&popup.window).remove(0);
    let bottom = |scroll: &NSScrollView| {
        let page = scroll.documentView().unwrap().frame().size.height;
        page - scroll.documentVisibleRect().max().y
    };
    assert!(bottom(&scroll) < 2.0, "{}", bottom(&scroll));

    // The owner reads further up, and is left in peace.
    scroll.contentView().scrollToPoint(NSPoint::new(0.0, 100.0));
    popup.piece("More.\n");
    let place = scroll.documentVisibleRect().origin.y;
    assert!((place - 100.0).abs() < 1.0, "{place}");
}

fn the_messages_get_all_the_height_they_need(mtm: MainThreadMarker) {
    let popup = Fixture::answered(mtm);
    let scroll = views::<NSScrollView>(&popup.window).remove(0);
    let page = scroll.documentView().unwrap().frame().size;
    assert!(page.height > 100.0, "{}", page.height);
    assert!((scroll.frame().size.height - page.height).abs() < 2.0);
    for text in popup.texts() {
        assert!(text.frame().size.height > 10.0);
    }
}

fn hiding_forgets_everything(mtm: MainThreadMarker) {
    let mut popup = Fixture::answered(mtm);
    let old = popup.message(1);
    popup.popup.hide();
    assert_eq!(popup.texts().len(), 1);
    assert_eq!(string(&old), "");
    assert_eq!(popup.sent(), []);

    popup.render();
    assert_eq!(popup.texts().len(), 5, "brought back after an insert");
    popup.popup.hide();
    popup.talk = Prompting::new(Vec::new(), "kept".into());
    popup.render();
    assert_eq!(string(&popup.draft()), "kept");
}

fn a_notice_is_shown(mtm: MainThreadMarker) {
    let popup = Fixture::answered(mtm);
    let scene = Scene {
        title: "Refine message",
        prompting: &popup.talk,
        listening: Listening::Off,
    };
    let notice = Notice::Warning("Look out".into());
    popup.popup.render(&scene, Some(&notice));
    assert!(popup.shows("Look out"));
}

fn the_pop_up_is_not_dragged_by_text_that_can_be_selected(mtm: MainThreadMarker) {
    let popup = Fixture::answered(mtm);
    let center = |view: &NSView| {
        let bounds = view.bounds();
        view.convertPoint_toView(NSPoint::new(20.0, bounds.size.height / 2.0), None)
    };
    assert!(!popup.popup.is_handle(center(&popup.message(0))));
    assert!(!popup.popup.is_handle(center(&popup.draft())));
    assert!(popup.popup.is_handle(NSPoint::new(4.0, 4.0)));
}

fn macos_accepts_the_window_on_a_screen(mtm: MainThreadMarker) {
    let mut popup = Fixture::answered(mtm);
    let window = popup.window.clone();
    show_unseen(&window, || {
        popup.on(Event::DraftEdited("more".into()));
        popup.on(enter(false));
        popup.piece("third answer");
    });
}

fn a_symbol_says_what_it_is_for_under_the_mouse(mtm: MainThreadMarker) {
    let popup = Fixture::answered(mtm);
    let wait = || {
        for _ in 0..10 {
            support::settle_notifications();
        }
    };
    let insert = popup.icon("Insert into the app").unwrap();
    popup.hover(&insert, true);
    assert!(!popup.shows("Insert into the app"), "not at once");
    wait();
    assert!(popup.shows("Insert into the app") && popup.shows("↩"));
    let middle = |view: &NSView| {
        let frame = view.convertRect_toView(view.bounds(), None);
        (frame.mid().x, frame.mid().y)
    };
    let label = views::<NSTextField>(&popup.window)
        .into_iter()
        .find(|field| field.stringValue().to_string() == "Insert into the app")
        .and_then(|field| {
            // SAFETY: the label belongs to the window, which is alive.
            unsafe { field.superview() }
        })
        .unwrap();
    let (at, icon) = (middle(&label), middle(&insert));
    assert!((at.1 - icon.1).abs() < 3.0, "level with the symbol");
    let start = at.0 - label.frame().size.width / 2.0;
    assert!(
        start > icon.0 && start < icon.0 + 40.0,
        "and right beside it"
    );
    popup.hover(&insert, false);
    assert!(!popup.shows("Insert into the app"));

    popup.hover(&insert, true);
    popup.hover(&insert, false);
    wait();
    assert!(!popup.shows("Insert into the app"), "the mouse only passed");

    let copy = popup.icon("Copy this answer").unwrap();
    popup.hover(&copy, true);
    wait();
    popup.click_icon("Copy this answer");
    assert!(popup.shows("Copied") && !popup.shows("Copy this answer"));
}

fn no_label_stays_behind(mtm: MainThreadMarker) {
    let mut popup = Fixture::answered(mtm);
    let wait = || {
        for _ in 0..10 {
            support::settle_notifications();
        }
    };
    let copy = popup.icon("Copy this answer").unwrap();
    popup.hover(&copy, true);
    wait();
    assert!(popup.shows("Copy this answer"));
    popup.on(Event::DraftEdited("more".into()));
    popup.on(enter(false));
    assert!(!popup.shows("Copy this answer"), "the messages moved");

    let stop = popup.icon("Stop").unwrap();
    popup.hover(&stop, true);
    wait();
    assert!(popup.shows("Stop") && popup.shows("esc"));
    popup.popup.hide();
    assert!(!popup.shows("Stop"));
}

run_checks![
    a_symbol_says_what_it_is_for_under_the_mouse,
    no_label_stays_behind,
    macos_accepts_the_window_on_a_screen,
    what_is_typed_is_reported_and_enter_sends,
    a_late_render_keeps_what_is_typed_and_sending_empties_the_box,
    an_answer_grows_and_then_can_be_edited,
    answers_have_symbols_for_copy_and_the_latest_for_insert,
    an_answer_looks_as_its_markdown_says,
    every_answer_can_be_listened_to_and_stopped,
    the_round_button_sends_and_then_stops,
    the_owner_s_messages_are_on_the_right_and_answers_on_the_left,
    a_long_message_of_the_owner_wraps_in_its_bubble,
    dots_move_from_sending_until_the_answer_is_complete,
    an_answer_is_typed_out_and_can_be_used_once_all_of_it_is_there,
    copy_says_where_the_selection_is,
    spoken_words_appear_at_the_cursor_and_typing_waits,
    the_voice_bar_fits_beside_the_hint,
    an_incomplete_answer_is_marked_and_offers_another_try,
    a_long_exchange_scrolls_to_its_end_within_the_screen,
    the_messages_get_all_the_height_they_need,
    hiding_forgets_everything,
    a_notice_is_shown,
    the_pop_up_is_not_dragged_by_text_that_can_be_selected,
];
