//! The translation pop-up with real `AppKit` objects, on the main thread.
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

use micropop::draft::Cursor;
use micropop::keyboard::key_code_for;
use micropop::level::Level;
use micropop::notice::Notice;
use micropop::text::TextEvent;
use micropop::translation::{Event, Selected, Side, Translation};
use micropop::ui::conversation_popup::Listening;
use micropop::ui::translation_popup::{Scene, TranslationPopup};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSButton, NSEventModifierFlags, NSEventType, NSPopUpButton, NSTextField,
    NSTextInputClient, NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSPoint, NSRange, NSString};
use support::{key_event, run_checks, show_unseen, views, with_window};

const RETURN: u16 = 36;
const ESCAPE: u16 = 53;
const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();
const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
const ENTER: Event = Event::Enter { repeat: false };
const HELLO: &str = "Where is the nearest station?";

/// A hidden pop-up with the translation behind it.
struct Fixture {
    mtm: MainThreadMarker,
    popup: TranslationPopup,
    window: Retained<NSWindow>,
    it: Translation,
    listening: Listening,
    events: Rc<RefCell<Vec<Event>>>,
}

impl Fixture {
    fn new(mtm: MainThreadMarker) -> Self {
        let events = Rc::<RefCell<Vec<Event>>>::default();
        let (popup, window) = with_window(mtm, || {
            let events = Rc::clone(&events);
            TranslationPopup::new(
                mtm,
                Level::default(),
                move |event| events.borrow_mut().push(event),
                |_| {},
                |_| {},
            )
        });
        let languages = ["en", "uk", "de"].map(str::to_owned).to_vec();
        let fixture = Self {
            mtm,
            popup,
            window,
            it: Translation::new(String::new(), None, "uk".into(), languages, true),
            listening: Listening::Off,
            events,
        };
        fixture.render();
        fixture.focus(Side::Source);
        fixture
    }

    /// With a text whose translation is complete.
    fn translated(mtm: MainThreadMarker) -> Self {
        let mut popup = Self::new(mtm);
        popup.write(HELLO);
        popup.on(ENTER);
        popup.on(Event::Text(TextEvent::Piece("Де станція?".into())));
        popup.on(Event::Text(TextEvent::Finished));
        popup.wait_for("Де станція?");
        popup
    }

    fn render(&self) {
        let scene = Scene {
            translation: &self.it,
            listening: self.listening,
        };
        self.popup.render(&scene, None);
    }

    /// Carries out an event, as the app does.
    fn on(&mut self, event: Event) {
        self.it.handle(event, Instant::now());
        self.render();
    }

    /// Types into the left side, and lets the app know.
    fn write(&mut self, text: &str) {
        let view = self.text(Side::Source);
        let range = NSTextView::selectedRange(&view);
        // SAFETY: the text is a string, which this method takes.
        unsafe { view.insertText_replacementRange(&NSString::from_str(text), range) };
        for event in self.sent() {
            self.on(event);
        }
    }

    fn wait_for(&self, text: &str) {
        for _ in 0..100 {
            if self.string(Side::Result) == text {
                return;
            }
            support::settle_notifications();
        }
        panic!("the translation was not typed out");
    }

    fn text(&self, side: Side) -> Retained<NSTextView> {
        let place = usize::from(side == Side::Result);
        views::<NSTextView>(&self.window).remove(place)
    }

    fn string(&self, side: Side) -> String {
        self.text(side).string().to_string()
    }

    fn focus(&self, side: Side) {
        assert!(self.window.makeFirstResponder(Some(&self.text(side))));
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

    fn command(&self, letter: char) {
        self.press(key_code_for(self.mtm, letter), COMMAND);
    }

    fn sent(&self) -> Vec<Event> {
        self.events.take()
    }

    /// A button that is only a symbol, and can be seen.
    fn icons(&self, label: &str) -> Vec<Retained<NSButton>> {
        let named = |button: &Retained<NSButton>| {
            let known = button.accessibilityLabel();
            known.is_some_and(|known| known.to_string() == label)
        };
        views::<NSButton>(&self.window)
            .into_iter()
            .filter(|button| !button.isHiddenOrHasHiddenAncestor() && named(button))
            .collect()
    }

    fn click(&self, label: &str) -> Vec<Event> {
        // SAFETY: a missing sender is allowed.
        unsafe { self.icons(label).last().unwrap().performClick(None) };
        self.sent()
    }

    fn menu(&self, label: &str) -> Retained<NSPopUpButton> {
        let menus = views::<NSPopUpButton>(&self.window).into_iter();
        let mut named = menus.filter(|menu| {
            let known = menu.accessibilityLabel();
            known.is_some_and(|known| known.to_string() == label)
        });
        named.next().unwrap()
    }

    fn chosen(&self, label: &str) -> String {
        let title = self.menu(label).titleOfSelectedItem();
        title.unwrap().to_string()
    }

    fn choose(&self, label: &str, title: &str) -> Vec<Event> {
        let menu = self.menu(label);
        menu.selectItemWithTitle(&NSString::from_str(title));
        // SAFETY: the action is the menu's own and takes its sender.
        unsafe { menu.sendAction_to(menu.action(), menu.target().as_deref()) };
        self.sent()
    }

    fn shows(&self, label: &str) -> bool {
        views::<NSTextField>(&self.window).iter().any(|field| {
            field.stringValue().to_string() == label && !field.isHiddenOrHasHiddenAncestor()
        })
    }
}

fn what_is_typed_is_reported_and_enter_translates(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm);
    assert!(popup.shows("Esc close"));
    popup.write(HELLO);
    assert_eq!(popup.it.source(), HELLO);
    assert!(popup.shows("Enter translate · Esc close"));
    popup.press(RETURN, NONE);
    assert_eq!(popup.sent(), [ENTER]);
    popup.press(RETURN, SHIFT);
    assert_eq!(popup.sent(), [Event::Edited(format!("{HELLO}\n"))]);
    popup.press(ESCAPE, NONE);
    assert_eq!(popup.sent(), [Event::Escape]);
}

fn a_late_render_keeps_what_is_typed(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm);
    popup.write("Hello");
    popup
        .text(Side::Source)
        .setSelectedRange(NSRange::new(2, 0));
    popup.render();
    assert_eq!(popup.string(Side::Source), "Hello");
    let cursor = NSTextView::selectedRange(&popup.text(Side::Source));
    assert_eq!(cursor.location, 2);
    assert_eq!(popup.sent(), [], "rendering is not an edit");
}

fn the_translation_appears_and_can_be_used_once_complete(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm);
    popup.write(HELLO);
    popup.on(ENTER);
    popup.on(Event::Text(TextEvent::Piece("Де ".into())));
    assert_eq!(popup.icons("Copy the translation").len(), 0);
    assert_eq!(popup.icons("Listen").len(), 1, "only the text on the left");
    popup.on(Event::Text(TextEvent::Piece("станція?".into())));
    popup.on(Event::Text(TextEvent::Finished));
    popup.wait_for("Де станція?");
    assert!(!popup.text(Side::Result).isEditable());
    assert!(popup.shows("Enter insert · ⌘C copy · Esc close"));
    assert_eq!(
        popup.click("Copy the translation"),
        [Event::Copy(Selected::Nothing)]
    );
    assert_eq!(popup.click("Insert into the app"), [Event::InsertButton]);
}

fn an_outdated_translation_fades_until_the_new_one_arrives(mtm: MainThreadMarker) {
    let mut popup = Fixture::translated(mtm);
    let strength = |popup: &Fixture| popup.text(Side::Result).alphaValue();
    assert!(strength(&popup) > 0.99);
    popup.write(" Now?");
    assert!(strength(&popup) < 0.9);
    assert!(popup.shows("Enter translate · Esc close"));
    popup.on(ENTER);
    popup.on(Event::Text(TextEvent::Piece("Зараз?".into())));
    assert!(strength(&popup) > 0.99);
    popup.wait_for("Зараз?");
}

fn the_languages_are_chosen_above_each_side(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm);
    assert_eq!(popup.chosen("Translate from"), "Detect Language");
    assert_eq!(popup.chosen("Translate to"), "Ukrainian");
    assert_eq!(popup.menu("Translate to").numberOfItems(), 3);
    popup.write(HELLO);
    assert_eq!(popup.chosen("Translate from"), "English (detected)");

    let german = Event::To("de".into());
    assert_eq!(popup.choose("Translate to", "German"), [german]);
    let events = popup.choose("Translate from", "Ukrainian");
    assert_eq!(events, [Event::From(Some("uk".into()))]);
    popup.on(Event::From(Some("uk".into())));
    assert_eq!(popup.chosen("Translate from"), "Ukrainian");
    assert_eq!(popup.chosen("Translate to"), "English");
    let events = popup.choose("Translate from", "Detect Language");
    assert_eq!(events, [Event::From(None)]);
}

fn the_round_button_and_command_s_swap(mtm: MainThreadMarker) {
    let mut popup = Fixture::translated(mtm);
    assert_eq!(popup.click("Swap"), [Event::Swap]);
    popup.command('s');
    assert_eq!(popup.sent(), [Event::Swap]);
    popup.on(Event::Swap);
    assert_eq!(popup.string(Side::Source), "Де станція?");
    assert_eq!(popup.string(Side::Result), HELLO);
}

fn copy_says_on_which_side_something_is_selected(mtm: MainThreadMarker) {
    let popup = Fixture::translated(mtm);
    popup.command('c');
    assert_eq!(popup.sent(), [Event::Copy(Selected::Nothing)]);
    for (side, part) in [(Side::Source, "Wh"), (Side::Result, "Де")] {
        popup.focus(side);
        popup.text(side).setSelectedRange(NSRange::new(0, 2));
        popup.command('c');
        let expected = Selected::Part(side, part.into());
        assert_eq!(popup.sent(), [Event::Copy(expected)]);
    }
}

fn each_side_can_be_listened_to(mtm: MainThreadMarker) {
    let popup = Fixture::translated(mtm);
    assert_eq!(popup.icons("Listen").len(), 2);
    popup.popup.set_reading(Some(Side::Source));
    assert_eq!(popup.click("Stop"), [Event::Listen(Side::Source)]);
    assert_eq!(popup.click("Listen"), [Event::Listen(Side::Result)]);
}

fn dictating_belongs_to_the_left_side(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm);
    popup.write("one two");
    popup
        .text(Side::Source)
        .setSelectedRange(NSRange::new(4, 3));
    let cursor = Cursor {
        before: "one ".into(),
        selected: "two".into(),
        after: String::new(),
    };
    assert_eq!(popup.click("Dictate"), [Event::Microphone(cursor.clone())]);
    popup.listening = Listening::On;
    popup.on(Event::Microphone(cursor));
    assert!(popup.shows("Listening") && popup.shows("Enter stop · Esc stop"));
    assert!(!popup.text(Side::Source).isEditable());
    assert!(!popup.icons("Swap")[0].isEnabled());
}

fn both_sides_grow_together_and_stay_inside(mtm: MainThreadMarker) {
    let mut popup = Fixture::new(mtm);
    let window = popup.window.clone();
    show_unseen(&window, || popup.write("line"));
    let height = |popup: &Fixture, side| {
        let scroll = popup.text(side).enclosingScrollView().unwrap();
        scroll.frame().size.height
    };
    let before = popup.window.frame().size.height;
    popup.write(&"line\n".repeat(12));
    assert!(popup.window.frame().size.height > before);
    let both = [Side::Source, Side::Result].map(|side| height(&popup, side));
    assert!((both[0] - both[1]).abs() < 0.5, "{both:?}");
    popup.write(&"line\n".repeat(100));
    assert!(popup.window.frame().size.height < 480.0);
    let content = popup.window.contentView().unwrap();
    for view in views::<NSView>(&popup.window) {
        if view.isHiddenOrHasHiddenAncestor() || view.enclosingScrollView().is_some() {
            continue;
        }
        let frame = view.convertRect_toView(view.bounds(), Some(&content));
        let inside = frame.min().x >= -0.5 && frame.max().x <= content.bounds().size.width + 0.5;
        assert!(inside, "{view:?} {frame:?}");
    }
}

fn the_empty_part_of_a_side_is_for_typing_and_the_rest_for_dragging(mtm: MainThreadMarker) {
    let popup = Fixture::new(mtm);
    show_unseen(&popup.window, || popup.render());
    let content = popup.window.contentView().unwrap();
    let text = popup.text(Side::Source).enclosingScrollView().unwrap();
    let frame = text.convertRect_toView(text.bounds(), Some(&content));
    let low = NSPoint::new(frame.mid().x, frame.min().y + 4.0);
    let high = NSPoint::new(frame.mid().x, frame.max().y - 4.0);
    assert!(!popup.popup.is_handle(low) && !popup.popup.is_handle(high));
    assert!(popup.popup.is_handle(NSPoint::new(3.0, 3.0)));
}

fn hiding_empties_it_and_a_notice_is_shown(mtm: MainThreadMarker) {
    let popup = Fixture::translated(mtm);
    let scene = Scene {
        translation: &popup.it,
        listening: Listening::Off,
    };
    let notice = Notice::Warning("Something.".into());
    popup.popup.render(&scene, Some(&notice));
    assert!(popup.shows("Something."));
    popup.popup.hide();
    for side in [Side::Source, Side::Result] {
        assert_eq!(popup.string(side), "");
    }
    popup.render();
    assert_eq!(popup.string(Side::Source), HELLO);
}

run_checks![
    what_is_typed_is_reported_and_enter_translates,
    a_late_render_keeps_what_is_typed,
    the_translation_appears_and_can_be_used_once_complete,
    an_outdated_translation_fades_until_the_new_one_arrives,
    the_languages_are_chosen_above_each_side,
    the_round_button_and_command_s_swap,
    copy_says_on_which_side_something_is_selected,
    each_side_can_be_listened_to,
    dictating_belongs_to_the_left_side,
    both_sides_grow_together_and_stay_inside,
    the_empty_part_of_a_side_is_for_typing_and_the_rest_for_dragging,
    hiding_empties_it_and_a_notice_is_shown,
];
