//! The History window with real `AppKit` objects, on the main thread.
//!
//! The window is never visible and events go straight to it, so nothing reaches the screen, the
//! keyboard or the clipboard. No database is opened: the entries are made up here.

#![allow(
    clippy::unwrap_used,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use micropop::dictation::Status;
use micropop::history_model::{Action, HistoryModel, Tab};
use micropop::keyboard::key_code_for;
use micropop::store::{About, Entry, EntryId, Page, StoreError};
use micropop::ui::history_window::HistoryWindow;
use objc2::MainThreadMarker;
use objc2::rc::{Retained, Weak, autoreleasepool};
use objc2_app_kit::{
    NSButton, NSEventModifierFlags, NSEventType, NSSegmentedControl, NSTableView, NSTextField,
    NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSObjectProtocol, NSRange};
use support::{key_event, run_checks, show_unseen, views, with_window};

const RETURN: u16 = 36;
const ESCAPE: u16 = 53;
const DOWN: u16 = 125;

const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;

fn entry(id: i64, status: Status, text: &str) -> Entry {
    Entry {
        id: EntryId::Dictation(id),
        // 1 January 2020, so that no test depends on today.
        created_ms: 1_577_880_000_000,
        about: About::Dictation(status),
        text: text.into(),
    }
}

fn prompting() -> Entry {
    Entry {
        id: EntryId::Prompting(9),
        created_ms: 1_577_880_000_000,
        about: About::Prompting {
            title: "Refine message".into(),
            first: "hey sam".into(),
        },
        text: "You: hey sam\n\nAI: Hi Sam".into(),
    }
}

fn translated() -> Entry {
    Entry {
        id: EntryId::Translation(9),
        created_ms: 1_577_880_000_000,
        about: About::Translation {
            from: Some("en".into()),
            to: "de".into(),
        },
        text: "English: Hi\n\nGerman: Hallo".into(),
    }
}

/// Three entries on the second of three pages.
fn middle_page() -> Page {
    Page {
        entries: vec![
            entry(9, Status::Completed, "first line\nsecond line"),
            entry(8, Status::Canceled, "eight"),
            entry(7, Status::Failed, "seven"),
        ],
        page: 1,
        pages: 3,
    }
}

fn single_page(entries: Vec<Entry>) -> Page {
    Page {
        entries,
        page: 0,
        pages: 1,
    }
}

/// A window that is not on screen, with the state behind it.
struct Fixture {
    mtm: MainThreadMarker,
    history: HistoryWindow,
    window: Retained<NSWindow>,
    model: HistoryModel,
    actions: Rc<RefCell<Vec<Action>>>,
}

impl Fixture {
    fn new(mtm: MainThreadMarker, result: Result<Page, StoreError>) -> Self {
        let mut fixture = Self::loading(mtm);
        fixture.load(result);
        fixture
    }

    /// Open, before anything has been read.
    fn loading(mtm: MainThreadMarker) -> Self {
        let actions = Rc::<RefCell<Vec<Action>>>::default();
        let (history, window) = with_window(mtm, || {
            let actions = Rc::clone(&actions);
            HistoryWindow::new(mtm, move |action| actions.borrow_mut().push(action))
        });
        let mut fixture = Self {
            mtm,
            history,
            window,
            model: HistoryModel::default(),
            actions,
        };
        fixture.model.open();
        fixture.render();
        fixture
    }

    fn render(&self) {
        self.history.render(self.model.view().unwrap());
    }

    fn load(&mut self, result: Result<Page, StoreError>) {
        let page = result.as_ref().map_or(0, |page| page.page);
        let load = self.model.show_page(page).unwrap();
        self.model.loaded(load, result);
        self.render();
    }

    /// Whether exactly these actions were sent since the last call. Actions can hold text, so
    /// they can't be printed.
    fn sent(&self, expected: &[Action]) -> bool {
        self.actions.take() == expected
    }

    fn table(&self) -> Retained<NSTableView> {
        views(&self.window).remove(0)
    }

    fn table_has_the_keyboard(&self) -> bool {
        let focus = self.window.firstResponder().unwrap();
        focus.isEqual(Some(&self.table()))
    }

    fn text(&self) -> Retained<NSTextView> {
        views(&self.window).remove(0)
    }

    /// The texts in a row of the table.
    fn row(&self, row: isize) -> Vec<String> {
        let table = self.table();
        (0..3)
            .map(|column| {
                let cell = table
                    .viewAtColumn_row_makeIfNecessary(column, row, true)
                    .unwrap();
                let label = cell.subviews().objectAtIndex(0);
                let label = label.downcast::<NSTextField>().unwrap();
                label.stringValue().to_string()
            })
            .collect()
    }

    fn button(&self, title: &str) -> Retained<NSButton> {
        views::<NSButton>(&self.window)
            .into_iter()
            .find(|button| button.title().to_string() == title)
            .unwrap()
    }

    fn click(&self, title: &str) {
        // SAFETY: the sender may be anything, also nothing.
        unsafe { self.button(title).performClick(None) };
    }

    fn press(&self, code: u16, characters: &str) {
        let event = key_event(
            &self.window,
            NSEventType::KeyDown,
            code,
            characters,
            NONE,
            false,
        );
        self.window.sendEvent(&event);
    }

    fn press_command_c(&self) {
        let code = key_code_for(self.mtm, 'c');
        let event = key_event(
            &self.window,
            NSEventType::KeyDown,
            code,
            "c",
            COMMAND,
            false,
        );
        assert!(self.window.performKeyEquivalent(&event));
    }

    fn shows(&self, text: &str) -> bool {
        views::<NSTextField>(&self.window)
            .iter()
            .any(|field| is_visible(field) && field.stringValue().to_string() == text)
    }
}

fn is_visible(view: &NSView) -> bool {
    !view.isHiddenOrHasHiddenAncestor()
}

fn entries_are_listed_and_the_selected_one_is_shown_in_full(mtm: MainThreadMarker) {
    let history = Fixture::new(mtm, Ok(middle_page()));
    assert_eq!(history.table().numberOfRows(), 3);
    let first = history.row(0);
    assert!(first[0].contains("Jan 2020"), "{}", first[0]);
    assert_eq!(first[1..], ["Dictation", "first line second line"]);
    assert_eq!(history.row(1)[1], "Dictation (canceled)");
    assert_eq!(history.row(2)[1], "Dictation (failed)");
    assert_eq!(history.table().selectedRow(), 0);
    assert_eq!(
        history.text().string().to_string(),
        "first line\nsecond line"
    );
    assert!(!history.text().isEditable());
    assert!(history.shows("Page 2 of 3"));
    assert!(history.sent(&[]), "showing entries is not a choice");
}

fn the_arrow_keys_select_another_entry(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    assert!(history.window.makeFirstResponder(Some(&history.table())));
    history.press(DOWN, "\u{f701}");
    assert!(history.sent(&[Action::Select(EntryId::Dictation(8))]));
    history.model.select(EntryId::Dictation(8));
    history.render();
    assert_eq!(history.text().string().to_string(), "eight");
}

fn the_table_gets_the_keyboard_once_there_are_entries(mtm: MainThreadMarker) {
    let mut history = Fixture::loading(mtm);
    history.load(Ok(middle_page()));
    assert!(history.table_has_the_keyboard());
    history.press(DOWN, "\u{f701}");
    assert!(history.sent(&[Action::Select(EntryId::Dictation(8))]));

    // A later page leaves the keyboard where the owner put it.
    assert!(history.window.makeFirstResponder(Some(&history.text())));
    history.load(Ok(middle_page()));
    assert!(!history.table_has_the_keyboard());
}

fn fewer_entries_do_not_count_as_a_choice(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    history.model.select(EntryId::Dictation(7));
    history.render();
    let mut page = middle_page();
    page.entries.truncate(1);
    history.load(Ok(page));
    history.window.layoutIfNeeded();
    assert_eq!(history.table().selectedRow(), 0);
    assert!(history.sent(&[]));
}

fn buttons_are_about_what_is_on_screen(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    // Clicked twice before the window shows anything else.
    for _ in 0..2 {
        history.click("Delete");
    }
    assert!(history.sent(&[
        Action::Delete(EntryId::Dictation(9)),
        Action::Delete(EntryId::Dictation(9))
    ]));
    for _ in 0..2 {
        history.click("Older");
    }
    assert!(history.sent(&[Action::ShowPage(2), Action::ShowPage(2)]));
    history.click("Newer");
    assert!(history.sent(&[Action::ShowPage(0)]));
    let back = key_event(
        &history.window,
        NSEventType::KeyDown,
        33,
        "[",
        COMMAND,
        false,
    );
    assert!(history.window.performKeyEquivalent(&back));
    assert!(history.sent(&[Action::ShowPage(0)]), "going back");

    history.model.select(EntryId::Dictation(8));
    history.render();
    history.click("Copy");
    assert!(history.sent(&[Action::Copy(EntryId::Dictation(8))]));
}

fn newer_and_older_are_disabled_where_there_is_no_page(mtm: MainThreadMarker) {
    let page = single_page(vec![entry(1, Status::Completed, "one")]);
    let history = Fixture::new(mtm, Ok(page));
    assert!(!history.button("Newer").isEnabled());
    assert!(!history.button("Older").isEnabled());
    let history = Fixture::new(mtm, Ok(middle_page()));
    assert!(history.button("Newer").isEnabled());
    assert!(history.button("Older").isEnabled());
}

fn command_c_copies_the_selected_text_or_else_the_whole_entry(mtm: MainThreadMarker) {
    let history = Fixture::new(mtm, Ok(middle_page()));
    history.press_command_c();
    assert!(history.sent(&[Action::Copy(EntryId::Dictation(9))]));

    let text = history.text();
    assert!(history.window.makeFirstResponder(Some(&text)));
    history.press_command_c();
    assert!(history.sent(&[Action::Copy(EntryId::Dictation(9))]));

    text.setSelectedRange(NSRange::new(6, 4));
    history.press_command_c();
    assert!(history.sent(&[Action::CopyPart("line".into())]));
}

fn a_refresh_leaves_the_selected_text_alone(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    history.text().setSelectedRange(NSRange::new(6, 4));
    let mut page = middle_page();
    page.entries
        .insert(0, entry(10, Status::Completed, "newest"));
    history.load(Ok(page));
    assert_eq!(history.table().selectedRow(), 1);
    assert_eq!(history.text().selectedRange(), NSRange::new(6, 4));
}

fn another_entry_with_the_same_text_starts_without_a_selection(mtm: MainThreadMarker) {
    let page = single_page(vec![
        entry(2, Status::Completed, "same"),
        entry(1, Status::Completed, "same"),
    ]);
    let mut history = Fixture::new(mtm, Ok(page));
    history.text().setSelectedRange(NSRange::new(0, 2));
    history.model.select(EntryId::Dictation(1));
    history.render();
    assert_eq!(history.text().selectedRange().length, 0);
}

fn deleting_everything_is_asked_about_with_cancel_as_the_default(mtm: MainThreadMarker) {
    const QUESTION: &str =
        "Delete all dictations, prompts and translations in History? This can't be undone.";
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    assert!(!history.shows(QUESTION));
    for cancel in [(RETURN, "\r"), (ESCAPE, "\u{1b}")] {
        history.click("Clear All…");
        assert!(history.sent(&[Action::AskToClear]));
        history.model.ask_to_clear();
        history.render();
        assert!(history.shows(QUESTION));
        let focus = history.window.firstResponder().unwrap();
        assert!(focus.isEqual(Some(&history.button("Cancel"))));

        history.press(cancel.0, cancel.1);
        assert!(history.sent(&[Action::CancelClear]));
        history.model.take_question();
        history.render();
        assert!(!history.shows(QUESTION));
        let focus = history.window.firstResponder().unwrap();
        assert!(focus.isEqual(Some(&history.table())));
    }

    history.model.ask_to_clear();
    history.render();
    history.click("Delete All");
    assert!(history.sent(&[Action::ConfirmClear]));
}

fn an_empty_history_says_so(mtm: MainThreadMarker) {
    let history = Fixture::new(mtm, Ok(single_page(vec![])));
    assert!(
        history
            .shows("Nothing here yet. Your dictations, prompts and translations will appear here.")
    );
    assert!(!is_visible(&history.table()));
    assert!(!is_visible(&history.button("Clear All…")));
    history.press_command_c();
    assert!(history.sent(&[]));
}

fn deleted_texts_do_not_stay_in_hidden_views(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    history.load(Ok(single_page(vec![])));
    assert_eq!(history.table().numberOfRows(), 0);
    assert_eq!(history.text().string().length(), 0);
    assert!(history.sent(&[]));
}

fn a_history_that_cannot_be_read_shows_the_problem(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    history.load(Err(StoreError::UnknownEntry));
    assert!(history.shows("History could not be read: a history entry could not be understood."));
    assert!(!is_visible(&history.table()));

    history.model.report("It broke");
    history.render();
    assert!(history.shows("It broke."));
    assert!(history.shows("History could not be read: a history entry could not be understood."));

    history.load(Ok(middle_page()));
    assert!(is_visible(&history.table()));
    assert!(history.shows("It broke."));
}

fn everything_fits_at_the_smallest_size(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    history.model.ask_to_clear();
    history
        .model
        .report("The text could not be copied to the clipboard");
    history.render();
    history
        .window
        .setContentSize(history.window.contentMinSize());
    history.window.layoutIfNeeded();
    let content = history.window.contentView().unwrap();
    assert_eq!(content.frame().size, history.window.contentMinSize());

    for button in views::<NSButton>(&history.window) {
        if !is_visible(&button) {
            continue;
        }
        let frame = button.convertRect_toView(button.bounds(), Some(&content));
        let title = button.title();
        assert!(frame.min().x >= 0.0 && frame.min().y >= 0.0, "{title}");
        assert!(frame.max().x <= content.frame().size.width, "{title}");
        assert!(frame.max().y <= content.frame().size.height, "{title}");
        assert!(frame.size.width >= button.fittingSize().width, "{title}");
    }
    let rows = history.table().enclosingScrollView().unwrap().frame();
    assert!(rows.size.height >= 75.0, "{}", rows.size.height);
    let text = history.text().enclosingScrollView().unwrap().frame();
    assert!(text.size.height >= 50.0, "{}", text.size.height);
}

fn macos_keeps_no_picture_of_the_window(mtm: MainThreadMarker) {
    let history = Fixture::new(mtm, Ok(middle_page()));
    assert!(!history.window.isRestorable());
}

fn macos_accepts_the_window_on_a_screen(mtm: MainThreadMarker) {
    for contents in [
        Ok(middle_page()),
        Ok(single_page(vec![])),
        Err(StoreError::UnknownVersion),
    ] {
        let has_entries = matches!(&contents, Ok(page) if !page.entries.is_empty());
        let mut history = Fixture::loading(mtm);
        let window = history.window.clone();
        show_unseen(&window, || history.load(contents));
        if has_entries {
            assert!(history.table_has_the_keyboard());
        }
    }
}

fn a_closed_window_is_freed_and_keeps_no_text(mtm: MainThreadMarker) {
    let (window, preview, text, actions) = autoreleasepool(|_| {
        let history = Fixture::new(mtm, Ok(middle_page()));
        history.row(1);
        let preview = views::<NSTextField>(&history.window)
            .into_iter()
            .find(|field| field.stringValue().to_string() == "eight")
            .unwrap();
        let preview = Weak::from_retained(&preview);
        history.window.performClose(None);
        assert!(history.sent(&[Action::Close]));
        // AppKit keeps text views for later, so the view itself is not freed.
        let text = history.text();
        let Fixture {
            window, actions, ..
        } = history;
        (Weak::from_retained(&window), preview, text, actions)
    });
    assert_eq!(Rc::strong_count(&actions), 1, "no control is left");
    assert!(window.load().is_none());
    assert!(preview.load().is_none());
    assert_eq!(text.string().length(), 0);
}

/// Chooses this tab as a click does, and lets its page arrive.
fn turn_to(history: &mut Fixture, place: isize, tab: Tab, entry: Entry) {
    let tabs = views::<NSSegmentedControl>(&history.window).remove(0);
    tabs.setSelectedSegment(place);
    // SAFETY: the action is the one the control sends itself, with itself as the sender.
    unsafe { tabs.sendAction_to(tabs.action(), tabs.target().as_deref()) };
    assert!(history.sent(&[Action::ShowTab(tab)]));
    let load = history.model.show_tab(tab).unwrap();
    history.render();
    assert!(!is_visible(&history.table()), "nothing of the other tab");
    history.model.loaded(load, Ok(single_page(vec![entry])));
    history.render();
}

fn everything_is_in_one_list_and_only_a_prompt_can_be_opened(mtm: MainThreadMarker) {
    let page = vec![
        prompting(),
        entry(9, Status::Completed, "nine"),
        translated(),
    ];
    let mut history = Fixture::new(mtm, Ok(single_page(page)));
    let expected = [
        (EntryId::Prompting(9), ["Refine message", "hey sam"], true),
        (EntryId::Dictation(9), ["Dictation", "nine"], false),
        (
            EntryId::Translation(9),
            ["English → German", "Hi German: Hallo"],
            false,
        ),
    ];
    for (row, (id, shown, opens)) in (0..).zip(expected) {
        history.model.select(id);
        history.render();
        assert_eq!(history.row(row)[1..], shown);
        assert_eq!(history.table().selectedRow(), row);
        assert_eq!(is_visible(&history.button("Open")), opens);
    }
    history.model.select(EntryId::Prompting(9));
    history.render();
    history.click("Open");
    assert!(history.sent(&[Action::Open(EntryId::Prompting(9))]));
}

fn each_kind_has_a_tab_that_shows_and_deletes_only_it(mtm: MainThreadMarker) {
    let mut history = Fixture::new(mtm, Ok(middle_page()));
    let dictation = entry(9, Status::Completed, "nine");
    for (place, tab, entry, text, kind) in [
        (
            2,
            Tab::Prompts,
            prompting(),
            "You: hey sam\n\nAI: Hi Sam",
            "prompts in History",
        ),
        (
            3,
            Tab::Translations,
            translated(),
            "English: Hi\n\nGerman: Hallo",
            "translations",
        ),
        (1, Tab::Dictations, dictation, "nine", "dictations"),
    ] {
        turn_to(&mut history, place, tab, entry);
        assert_eq!(history.text().string().to_string(), text);
        history.model.ask_to_clear();
        history.render();
        let question = format!("Delete all {kind}? This can't be undone.");
        assert!(history.shows(&question), "{question}");
    }
}

run_checks![
    everything_is_in_one_list_and_only_a_prompt_can_be_opened,
    each_kind_has_a_tab_that_shows_and_deletes_only_it,
    entries_are_listed_and_the_selected_one_is_shown_in_full,
    the_arrow_keys_select_another_entry,
    the_table_gets_the_keyboard_once_there_are_entries,
    fewer_entries_do_not_count_as_a_choice,
    buttons_are_about_what_is_on_screen,
    newer_and_older_are_disabled_where_there_is_no_page,
    command_c_copies_the_selected_text_or_else_the_whole_entry,
    a_refresh_leaves_the_selected_text_alone,
    another_entry_with_the_same_text_starts_without_a_selection,
    deleting_everything_is_asked_about_with_cancel_as_the_default,
    an_empty_history_says_so,
    deleted_texts_do_not_stay_in_hidden_views,
    a_history_that_cannot_be_read_shows_the_problem,
    everything_fits_at_the_smallest_size,
    macos_keeps_no_picture_of_the_window,
    macos_accepts_the_window_on_a_screen,
    a_closed_window_is_freed_and_keeps_no_text,
];
