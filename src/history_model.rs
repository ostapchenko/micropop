//! The decisions behind the History window, without any interface code.

use std::borrow::Cow;
use std::fmt;
use std::iter::successors;
use std::mem;

use objc2::rc::Retained;
use objc2_foundation::{
    NSCalendar, NSCalendarIdentifierGregorian, NSCalendarOptions, NSCalendarUnit, NSDate, NSString,
    NSTimeZone,
};

use crate::dictation::Status;
use crate::languages;
use crate::notice::Notice;
use crate::store::{About, Entry, EntryId, Page, Store, StoreError};

/// How many characters of the text a preview shows.
const PREVIEW_LENGTH: usize = 80;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// What History is narrowed down to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    /// Everything, in one list.
    #[default]
    All,
    /// What was dictated.
    Dictations,
    /// What was said to AI.
    Conversations,
    /// What was translated.
    Translations,
}

/// What the owner did in the window. Each names what was on screen at that moment.
#[derive(Clone, PartialEq, Eq)]
pub enum Action {
    /// Narrow History down to this.
    ShowTab(Tab),
    /// Show the whole text of the entry with this ID.
    Select(EntryId),
    /// Go on with the conversation with this ID.
    Open(EntryId),
    /// Show the page with this number.
    ShowPage(usize),
    /// Copy the whole text of the entry with this ID.
    Copy(EntryId),
    /// Copy this part of a text.
    CopyPart(String),
    /// Delete the entry with this ID.
    Delete(EntryId),
    /// Ask whether to delete everything.
    AskToClear,
    /// Delete nothing after all.
    CancelClear,
    /// Delete everything.
    ConfirmClear,
    /// The window was closed.
    Close,
}

/// What to delete from History.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deletion {
    /// The entry with this ID.
    Entry(EntryId),
    /// Every entry of this part except one in progress.
    All(Tab),
}

impl Deletion {
    /// Deletes it.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn carry_out(self, store: &mut Store) -> Result<(), StoreError> {
        match self {
            Self::Entry(EntryId::Dictation(id)) => store.delete_dictation(id),
            Self::Entry(EntryId::Conversation(id)) => store.delete_conversation(id),
            Self::Entry(EntryId::Translation(id)) => store.delete_translation(id),
            Self::All(Tab::Translations) => store.clear_translations(),
            Self::All(Tab::Dictations) => store.clear_dictations(),
            Self::All(Tab::Conversations) => store.clear_conversations(),
            Self::All(Tab::All) => {
                store.clear_dictations()?;
                store.clear_conversations()?;
                store.clear_translations()
            }
        }
    }
}

/// A request for a page. It comes back with the page, so that an outdated answer can be told
/// apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    number: u64,
    /// The part to read.
    pub tab: Tab,
    /// The page to read.
    pub page: usize,
}

impl Load {
    /// Reads the page.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn read(self, store: &Store) -> Result<Page, StoreError> {
        match self.tab {
            Tab::All => store.everything(self.page),
            Tab::Dictations => store.dictations(self.page),
            Tab::Conversations => store.conversations(self.page),
            Tab::Translations => store.translations(self.page),
        }
    }
}

/// What the main part of the window shows.
pub enum Contents {
    /// Nothing has been read yet.
    Loading,
    /// Why History could not be read.
    Unreadable(Notice),
    /// The entries.
    Page {
        /// The page as it was read.
        page: Page,
        /// The entry whose whole text is shown; `None` only if there are no entries.
        selected: Option<EntryId>,
    },
}

/// What an open window shows.
pub struct View {
    /// The main part.
    pub contents: Contents,
    /// What went wrong with the last thing the owner did.
    pub notice: Option<Notice>,
    /// Whether the owner is asked about deleting everything.
    pub asks_to_clear: bool,
    /// The last page asked for, which may still be on its way.
    wanted: Load,
}

impl View {
    /// The part of History that is shown.
    #[must_use]
    pub fn tab(&self) -> Tab {
        self.wanted.tab
    }
}

/// The History window's state. Entries are held only while the window is open.
#[derive(Default)]
pub struct HistoryModel {
    /// `None` while the window is closed.
    view: Option<View>,
    loads: u64,
}

impl HistoryModel {
    /// Opens the window on the newest entries, or refreshes an open one.
    pub fn open(&mut self) -> Load {
        let (tab, page) = self
            .view
            .as_ref()
            .map_or_default(|view| (view.wanted.tab, view.wanted.page));
        let wanted = self.next_load(tab, page);
        match &mut self.view {
            Some(view) => view.wanted = wanted,
            None => {
                self.view = Some(View {
                    contents: Contents::Loading,
                    notice: None,
                    asks_to_clear: false,
                    wanted,
                });
            }
        }
        wanted
    }

    /// Closes the window and lets go of the entries.
    pub fn close(&mut self) {
        self.view = None;
    }

    /// Whether the window is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.view.is_some()
    }

    /// What the window shows; `None` while it is closed.
    #[must_use]
    pub fn view(&self) -> Option<&View> {
        self.view.as_ref()
    }

    /// Asks for a page, instead of any still on its way. `None` while the window is closed.
    pub fn show_page(&mut self, page: usize) -> Option<Load> {
        let load = self.next_load(self.tab(), page);
        let view = self.view.as_mut()?;
        view.wanted = load;
        Some(load)
    }

    /// Turns to the newest entries of this part. `None` if it is on screen already.
    pub fn show_tab(&mut self, tab: Tab) -> Option<Load> {
        if self.tab() == tab {
            return None;
        }
        let load = self.next_load(tab, 0);
        let view = self.view.as_mut()?;
        view.wanted = load;
        view.contents = Contents::Loading;
        Some(load)
    }

    /// The part on screen.
    #[must_use]
    pub fn tab(&self) -> Tab {
        self.view.as_ref().map_or_default(View::tab)
    }

    /// Asks for the wanted page again, because History has changed.
    pub fn refresh(&mut self) -> Option<Load> {
        self.show_page(self.view.as_ref()?.wanted.page)
    }

    /// Takes in a page, unless it is no longer wanted.
    pub fn loaded(&mut self, load: Load, result: Result<Page, StoreError>) {
        let Some(view) = self.view.as_mut().filter(|view| view.wanted == load) else {
            return;
        };
        view.contents = match result {
            Ok(page) => {
                view.wanted.page = page.page;
                let selected = selection(&view.contents, load.page, &page);
                Contents::Page { page, selected }
            }
            Err(error) => {
                Contents::Unreadable(problem(format_args!("History could not be read: {error}")))
            }
        };
    }

    /// Selects an entry of the page on screen.
    pub fn select(&mut self, id: EntryId) {
        let known = self.text(id).is_some();
        if let Some(View {
            contents: Contents::Page { selected, .. },
            ..
        }) = &mut self.view
            && known
        {
            *selected = Some(id);
        }
    }

    /// The whole text of an entry on screen.
    #[must_use]
    pub fn text(&self, id: EntryId) -> Option<&str> {
        let Contents::Page { page, .. } = &self.view.as_ref()?.contents else {
            return None;
        };
        let entry = page.entries.iter().find(|entry| entry.id == id)?;
        Some(&entry.text)
    }

    /// Asks the owner about deleting everything.
    pub fn ask_to_clear(&mut self) {
        if let Some(view) = &mut self.view {
            view.asks_to_clear = true;
        }
    }

    /// Takes back the question and the last message. Returns whether there was a question.
    pub fn take_question(&mut self) -> bool {
        self.view.as_mut().is_some_and(|view| {
            view.notice = None;
            mem::take(&mut view.asks_to_clear)
        })
    }

    /// Shows what went wrong. Returns whether the window is open to show it.
    pub fn report(&mut self, reason: impl fmt::Display) -> bool {
        let Some(view) = &mut self.view else {
            return false;
        };
        view.notice = Some(problem(reason));
        true
    }

    fn next_load(&mut self, tab: Tab, page: usize) -> Load {
        self.loads += 1;
        Load {
            number: self.loads,
            tab,
            page,
        }
    }
}

/// Which entry to select on a page that takes the place of `old`.
fn selection(old: &Contents, asked_for: usize, new: &Page) -> Option<EntryId> {
    let entries = &new.entries;
    let place = match old {
        Contents::Page { page, selected } => {
            if entries.iter().any(|entry| Some(entry.id) == *selected) {
                return *selected;
            }
            // Where a deleted entry was, the next older one is now.
            page.entries
                .iter()
                .position(|entry| Some(entry.id) == *selected)
                .filter(|_| page.page == new.page)
        }
        Contents::Loading | Contents::Unreadable(_) => None,
    };
    let last = entries.last();
    let entry = if new.page < asked_for {
        // The page asked for is gone, and this one ends where it began.
        last
    } else {
        entries.get(place.unwrap_or(0)).or(last)
    };
    entry.map(|entry| entry.id)
}

fn problem(reason: impl fmt::Display) -> Notice {
    Notice::Error {
        text: format!("{reason}."),
        action: None,
    }
}

/// The page numbers that Newer and Older lead to; `None` where there is no such page.
#[must_use]
pub fn neighbors(page: &Page) -> (Option<usize>, Option<usize>) {
    let older = page.page + 1;
    (
        page.page.checked_sub(1),
        (older < page.pages).then_some(older),
    )
}

/// The name an entry goes by on this tab, next to its time, and the text it is recognised by.
#[must_use]
pub fn label(entry: &Entry, tab: Tab) -> (Cow<'_, str>, &str) {
    match &entry.about {
        About::Dictation(status) if tab == Tab::All => (kind(*status).into(), &entry.text),
        About::Dictation(status) => (status_word(*status).into(), &entry.text),
        About::Conversation { title, first } => (title.into(), first),
        About::Translation { from, to } => {
            let from = from.as_deref().map_or("?", languages::name);
            (
                format!("{from} → {}", languages::name(to)).into(),
                // Without the name of its language, which is beside it.
                entry.text.split_once(": ").map_or("", |(_, text)| text),
            )
        }
    }
}

/// What a dictation is called among other entries. How it ended matters only if not as usual.
fn kind(status: Status) -> &'static str {
    match status {
        Status::InProgress | Status::Completed => "Dictation",
        Status::Canceled => "Dictation (canceled)",
        Status::Failed => "Dictation (failed)",
    }
}

/// The word for how a dictation ended.
fn status_word(status: Status) -> &'static str {
    match status {
        Status::InProgress => "In progress",
        Status::Completed => "Completed",
        Status::Canceled => "Canceled",
        Status::Failed => "Failed",
    }
}

/// A moment as the owner would say it on a clock and calendar in `zone`, seen from `now_ms`.
///
/// Both moments are milliseconds since the Unix epoch.
#[must_use]
pub fn format_time(created_ms: i64, now_ms: i64, zone: &NSTimeZone) -> String {
    let calendar = gregorian(zone);
    let (created, now) = (date(created_ms), date(now_ms));
    let part = |unit| calendar.component_fromDate(unit, &created);
    let clock = format!(
        "{:02}:{:02}",
        part(NSCalendarUnit::Hour),
        part(NSCalendarUnit::Minute)
    );
    if calendar.isDate_inSameDayAsDate(&created, &now) {
        return format!("Today {clock}");
    }
    let day_before = calendar.dateByAddingUnit_value_toDate_options(
        NSCalendarUnit::Day,
        -1,
        &now,
        NSCalendarOptions::empty(),
    );
    if day_before.is_some_and(|day| calendar.isDate_inSameDayAsDate(&created, &day)) {
        return format!("Yesterday {clock}");
    }
    let month = usize::try_from(part(NSCalendarUnit::Month) - 1)
        .ok()
        .and_then(|month| MONTHS.get(month))
        // Never missing: the Gregorian calendar has these twelve months.
        .unwrap_or(&"");
    let (day, year) = (part(NSCalendarUnit::Day), part(NSCalendarUnit::Year));
    format!("{day} {month} {year} {clock}")
}

fn gregorian(zone: &NSTimeZone) -> Retained<NSCalendar> {
    // SAFETY: the constant is an immutable string that Foundation provides.
    let identifier = unsafe { NSCalendarIdentifierGregorian };
    let calendar = NSCalendar::calendarWithIdentifier(identifier)
        // Never needed: macOS always has this calendar.
        .unwrap_or_else(NSCalendar::currentCalendar);
    calendar.setTimeZone(zone);
    calendar
}

#[expect(
    clippy::cast_precision_loss,
    reason = "exact for some 285,000 years around the epoch"
)]
fn date(ms: i64) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSince1970(ms as f64 / 1000.0)
}

/// The start of a text on one line, with `…` if there is more.
#[must_use]
pub fn preview(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = NSString::from_str(&line);
    let length = line.length();
    // A character on screen can be made of many code points, and only Foundation knows which.
    let ends: Vec<usize> = successors(Some(0), |&start| {
        (start < length).then(|| line.rangeOfComposedCharacterSequenceAtIndex(start).end())
    })
    .skip(1)
    .take(PREVIEW_LENGTH + 1)
    .collect();
    match ends.get(PREVIEW_LENGTH - 2) {
        Some(&end) if ends.len() > PREVIEW_LENGTH => {
            format!("{}…", line.substringToIndex(end))
        }
        _ => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use objc2_foundation::NSString;

    use super::*;

    fn entry(id: i64) -> Entry {
        Entry {
            id: EntryId::Dictation(id),
            created_ms: id,
            about: About::Dictation(Status::Completed),
            text: format!("text {id}"),
        }
    }

    fn page(page: usize, pages: usize, ids: &[i64]) -> Page {
        Page {
            entries: ids.iter().copied().map(entry).collect(),
            page,
            pages,
        }
    }

    /// An open window that shows this page.
    fn showing(shown: Page) -> HistoryModel {
        let mut history = HistoryModel::default();
        history.open();
        let load = history.show_page(shown.page).unwrap();
        history.loaded(load, Ok(shown));
        history
    }

    fn contents(history: &HistoryModel) -> &Contents {
        &history.view().unwrap().contents
    }

    /// The number and entries of the page on screen, and the selected entry.
    fn shown(history: &HistoryModel) -> (usize, Vec<i64>, Option<i64>) {
        let number = |id| match id {
            EntryId::Dictation(id) | EntryId::Conversation(id) | EntryId::Translation(id) => id,
        };
        let Contents::Page { page, selected } = contents(history) else {
            panic!("no page is shown");
        };
        let ids = page.entries.iter().map(|entry| number(entry.id)).collect();
        (page.page, ids, selected.map(number))
    }

    // Time

    fn time(zone: &str, created_ms: i64, now_ms: i64) -> String {
        let zone = NSTimeZone::timeZoneWithName(&NSString::from_str(zone)).unwrap();
        format_time(created_ms, now_ms, &zone)
    }

    #[test]
    fn today_and_yesterday_are_named_and_other_days_have_a_date() {
        // 30 December 2026, 18:00 and 14:02.
        const NOW: i64 = 1_798_646_400_000;
        const CREATED: i64 = 1_798_632_120_000;
        const DAY: i64 = 86_400_000;
        let time = |days| time("Europe/Kyiv", CREATED - days * DAY, NOW);
        assert_eq!(time(0), "Today 14:02");
        assert_eq!(time(1), "Yesterday 14:02");
        assert_eq!(time(2), "28 Dec 2026 14:02");
        assert_eq!(time(27), "3 Dec 2026 14:02");
        assert_eq!(time(-1), "31 Dec 2026 14:02");
    }

    #[test]
    fn the_time_is_that_of_the_time_zone() {
        const CREATED: i64 = 1_798_632_120_000;
        assert_eq!(time("UTC", CREATED, CREATED), "Today 12:02");
        assert_eq!(
            time("Asia/Tokyo", CREATED, CREATED + 6 * 3_600_000),
            "Yesterday 21:02"
        );
    }

    #[test]
    fn days_that_are_not_24_hours_long_still_count_as_one() {
        let time = |created, now| time("America/New_York", created, now);
        // The clocks went forward on 8 March: that day had 23 hours.
        assert_eq!(
            time(1_772_945_940_000, 1_773_029_700_000),
            "7 Mar 2026 23:59"
        );
        assert_eq!(
            time(1_772_947_800_000, 1_773_029_700_000),
            "Yesterday 00:30"
        );
        // They went back on 1 November: that day had 25.
        assert_eq!(time(1_793_505_900_000, 1_793_593_800_000), "Today 00:05");
        assert_eq!(
            time(1_793_505_900_000, 1_793_596_200_000),
            "Yesterday 00:05"
        );
        assert_eq!(
            time(1_793_505_000_000, 1_793_593_800_000),
            "Yesterday 23:50"
        );
    }

    // Preview

    #[test]
    fn a_preview_is_one_line() {
        assert_eq!(
            preview("one\ntwo\r\nthree\u{2028}four"),
            "one two three four"
        );
        assert_eq!(preview("\n  one\n\n two \n"), "one two");
        assert_eq!(preview(""), "");
    }

    #[test]
    fn a_preview_has_at_most_80_characters() {
        let fits = "x".repeat(80);
        assert_eq!(preview(&fits), fits);
        assert_eq!(preview(&"x".repeat(81)), "x".repeat(79) + "…");
    }

    #[test]
    fn a_preview_never_splits_a_character() {
        for character in ["👨‍👩‍👧‍👦", "🇺🇦", "👍🏽", "e\u{301}"] {
            let shown = preview(&character.repeat(100));
            assert_eq!(shown, character.repeat(79) + "…");
        }
    }

    // Pages

    #[test]
    fn newer_ends_at_the_first_page_and_older_at_the_last() {
        assert_eq!(neighbors(&page(0, 3, &[1])), (None, Some(1)));
        assert_eq!(neighbors(&page(1, 3, &[1])), (Some(0), Some(2)));
        assert_eq!(neighbors(&page(2, 3, &[1])), (Some(1), None));
        assert_eq!(neighbors(&page(0, 1, &[])), (None, None));
    }

    #[test]
    fn a_page_opens_with_its_newest_entry_selected() {
        let mut history = showing(page(0, 2, &[9, 8]));
        assert_eq!(shown(&history), (0, vec![9, 8], Some(9)));
        history.select(EntryId::Dictation(8));

        let load = history.show_page(1).unwrap();
        history.loaded(load, Ok(page(1, 2, &[7, 6])));

        assert_eq!(shown(&history), (1, vec![7, 6], Some(7)));
    }

    #[test]
    fn only_an_entry_on_screen_can_be_selected_or_copied() {
        let mut history = showing(page(0, 1, &[9, 8]));
        history.select(EntryId::Dictation(5));
        assert_eq!(shown(&history).2, Some(9));
        assert_eq!(history.text(EntryId::Dictation(8)), Some("text 8"));
        assert_eq!(history.text(EntryId::Dictation(5)), None);
    }

    #[test]
    fn deleting_selects_the_entry_that_takes_the_place() {
        let mut history = showing(page(0, 1, &[9, 8, 7]));
        history.select(EntryId::Dictation(8));
        let load = history.refresh().unwrap();
        history.loaded(load, Ok(page(0, 1, &[9, 7])));
        assert_eq!(shown(&history).2, Some(7));

        let load = history.refresh().unwrap();
        history.loaded(load, Ok(page(0, 1, &[9])));
        assert_eq!(shown(&history).2, Some(9));
    }

    #[test]
    fn deleting_the_only_entry_on_the_last_page_shows_the_end_of_the_previous_page() {
        let mut history = showing(page(1, 2, &[1]));
        let load = history.refresh().unwrap();
        assert_eq!(load.page, 1);
        // The store answers with the last page there is.
        history.loaded(load, Ok(page(0, 1, &[3, 2])));
        assert_eq!(shown(&history), (0, vec![3, 2], Some(2)));
        assert_eq!(history.refresh().unwrap().page, 0);
    }

    #[test]
    fn a_refresh_keeps_the_page_and_the_selection() {
        let mut history = showing(page(1, 2, &[5, 4, 3]));
        history.select(EntryId::Dictation(4));
        let load = history.refresh().unwrap();
        history.loaded(load, Ok(page(1, 2, &[6, 5, 4])));
        assert_eq!(shown(&history), (1, vec![6, 5, 4], Some(4)));
    }

    #[test]
    fn deleting_the_last_entry_leaves_nothing_selected() {
        let mut history = showing(page(0, 1, &[1]));
        let load = history.refresh().unwrap();
        history.loaded(load, Ok(page(0, 1, &[])));
        assert_eq!(shown(&history), (0, vec![], None));
    }

    #[test]
    fn a_conversation_is_not_taken_for_the_dictation_with_its_number() {
        let mut both = page(0, 1, &[1]);
        both.entries.push(Entry {
            id: EntryId::Conversation(1),
            text: "chat".into(),
            ..entry(1)
        });
        let mut history = showing(both);
        history.select(EntryId::Conversation(1));
        assert_eq!(history.text(EntryId::Conversation(1)), Some("chat"));
        assert_eq!(history.text(EntryId::Dictation(1)), Some("text 1"));
        let load = history.refresh().unwrap();
        history.loaded(load, Ok(page(0, 1, &[1])));
        assert_eq!(shown(&history).2, Some(1));
    }

    // Answers

    #[test]
    fn an_answer_for_a_page_no_longer_wanted_is_ignored() {
        let mut history = showing(page(0, 3, &[9]));
        let outdated = history.show_page(1).unwrap();
        let wanted = history.show_page(2).unwrap();
        history.loaded(outdated, Ok(page(1, 3, &[8])));
        assert_eq!(shown(&history).0, 0);
        history.loaded(wanted, Ok(page(2, 3, &[7])));
        history.loaded(outdated, Err(StoreError::UnknownStatus));
        assert_eq!(shown(&history).0, 2);
    }

    #[test]
    fn an_answer_after_closing_is_ignored_even_if_the_window_is_open_again() {
        let mut history = HistoryModel::default();
        let load = history.open();
        history.close();
        history.loaded(load, Ok(page(0, 1, &[1])));
        assert!(!history.is_open());
        assert!(history.refresh().is_none() && history.show_page(1).is_none());

        history.open();
        history.loaded(load, Ok(page(0, 1, &[1])));
        assert!(matches!(contents(&history), Contents::Loading));
    }

    #[test]
    fn closing_lets_go_of_the_entries_and_opening_starts_at_the_newest() {
        let mut history = showing(page(1, 2, &[1]));
        history.close();
        assert!(history.view().is_none());
        assert_eq!(history.text(EntryId::Dictation(1)), None);
        assert_eq!(history.open().page, 0);
        assert!(matches!(contents(&history), Contents::Loading));
    }

    #[test]
    fn opening_an_open_window_keeps_its_page() {
        let mut history = showing(page(1, 2, &[1]));
        assert_eq!(history.open().page, 1);
        assert_eq!(shown(&history).0, 1);
    }

    #[test]
    fn unreadable_history_shows_the_problem_until_it_can_be_read() {
        let mut history = showing(page(0, 1, &[1]));
        let load = history.refresh().unwrap();
        history.loaded(load, Err(StoreError::UnknownVersion));
        let Contents::Unreadable(Notice::Error { text, .. }) = contents(&history) else {
            panic!("no problem is shown");
        };
        assert_eq!(
            text,
            "History could not be read: the history database is from a different version of \
             Micropop."
        );

        let load = history.refresh().unwrap();
        history.loaded(load, Ok(page(0, 1, &[1])));
        assert_eq!(shown(&history), (0, vec![1], Some(1)));
    }

    // Messages

    #[test]
    fn a_problem_stays_until_the_owner_does_something_else() {
        let mut history = showing(page(0, 1, &[1]));
        assert!(history.report("It broke"));
        let load = history.refresh().unwrap();
        history.loaded(load, Ok(page(0, 1, &[1])));
        let problem = Notice::Error {
            text: "It broke.".into(),
            action: None,
        };
        assert_eq!(history.view().unwrap().notice, Some(problem));

        history.take_question();
        assert_eq!(history.view().unwrap().notice, None);

        history.close();
        assert!(!history.report("It broke"));
    }

    #[test]
    fn the_question_about_deleting_everything_is_answered_once() {
        let mut history = showing(page(0, 1, &[1]));
        assert!(!history.take_question());
        history.ask_to_clear();
        assert!(history.view().unwrap().asks_to_clear);
        assert!(history.take_question());
        assert!(!history.view().unwrap().asks_to_clear);
        assert!(!history.take_question());
    }
}
