//! Carries out what the History window asks for.

use std::time::{Duration, Instant, SystemTime};

use super::{Controller, Platform, Session, Timer};
use crate::clipboard::CopyError;
use crate::history_model::{Action, Deletion, Load};
use crate::store::{EntryId, Page, StoreError, epoch_ms};

/// How often old entries of History are looked for. Timers stand still while the Mac sleeps, so once
/// a day could take a week.
pub(super) const PURGE_INTERVAL: Duration = Duration::from_hours(1);

impl<P: Platform> Controller<P> {
    /// Opens the History window, or brings it to the front.
    pub(crate) fn open_history(&mut self, now: Instant) {
        let load = self.history.open();
        self.platform.load_history(load);
        self.close_wordless_popup(now);
        if let Some(view) = self.history.view() {
            self.platform.show_history(view);
        }
    }

    /// Takes in what the owner did in the window.
    pub(crate) fn history_action(&mut self, action: Action) {
        // Doing anything else answers the question about deleting everything with no.
        let asked_to_clear = self.history.take_question();
        match action {
            Action::ShowTab(tab) => {
                if let Some(load) = self.history.show_tab(tab) {
                    self.platform.load_history(load);
                }
            }
            Action::Select(id) => self.history.select(id),
            // Only what is on screen can be gone on with.
            Action::Open(id) => {
                if let EntryId::Conversation(number) = id
                    && self.history.text(id).is_some()
                {
                    self.platform.load_conversation(number);
                }
            }
            Action::ShowPage(page) => {
                if let Some(load) = self.history.show_page(page) {
                    self.platform.load_history(load);
                }
            }
            Action::Copy(id) => {
                let copied = self.history.text(id).map(|text| self.platform.copy(text));
                self.report_copy(copied.unwrap_or(Ok(())));
            }
            Action::CopyPart(text) => {
                let copied = self.platform.copy(&text);
                self.report_copy(copied);
            }
            Action::Delete(id) => {
                if self.history.text(id).is_some() {
                    self.delete(Deletion::Entry(id));
                }
            }
            Action::AskToClear => self.history.ask_to_clear(),
            Action::CancelClear => {}
            Action::ConfirmClear => {
                if asked_to_clear {
                    self.delete(Deletion::All(self.history.tab()));
                }
            }
            Action::Close => {
                self.history.close();
                self.platform.close_history();
                self.window_closed();
            }
        }
        self.render_history();
    }

    /// Takes in a page of History.
    pub(crate) fn history_loaded(&mut self, load: Load, page: Result<Page, StoreError>) {
        self.history.loaded(load, page);
        self.render_history();
    }

    /// Tells the owner that something was not deleted: in the window, or else in a pop-up.
    pub(crate) fn deletion_failed(&mut self, error: &StoreError) {
        self.report_history(&format!("Nothing was deleted: {error}"));
    }

    /// Says what went wrong in the window, or else in a pop-up.
    pub(super) fn report_history(&mut self, reason: &str) {
        if self.history.report(reason) {
            self.render_history();
        } else {
            self.warn(format!("{reason}."));
        }
    }

    /// Reads the page on screen again, if the window is open.
    pub(super) fn refresh_history(&mut self) {
        if let Some(load) = self.history.refresh() {
            self.platform.load_history(load);
        }
    }

    fn delete(&mut self, deletion: Deletion) {
        self.platform.delete(deletion);
        self.refresh_history();
    }

    fn report_copy(&mut self, copied: Result<(), CopyError>) {
        if let Err(error) = copied {
            self.history.report(error);
        }
    }

    fn render_history(&mut self) {
        if let Some(view) = self.history.view() {
            self.platform.render_history(view);
        }
    }

    /// Deletes what has been kept long enough, and comes back later.
    pub(super) fn purge(&mut self) {
        self.delete_old();
        self.platform
            .after(PURGE_INTERVAL, Session(0), Timer::Purge);
    }

    /// Deletes what has been kept long enough, if the owner has set a time.
    pub(super) fn delete_old(&mut self) {
        let settings = self.settings.current();
        let kept = settings
            .and_then(|settings| settings.keep_days)
            .map(|days| Duration::from_hours(24) * days);
        if let Some(before) = kept.and_then(|kept| SystemTime::now().checked_sub(kept)) {
            self.platform.purge_history(epoch_ms(before));
        }
    }

    /// Takes in that old entries were deleted.
    pub(crate) fn history_purged(&mut self) {
        self.refresh_history();
    }
}

#[cfg(test)]
mod tests {

    use crate::dictation::Event;

    use crate::notice::Notice;

    use std::mem;

    use super::super::tests::{Call, Rig};
    use super::super::*;
    use super::*;
    use crate::history_model::Contents;
    use crate::settings_model;

    impl Rig {
        /// With these dictations in History, oldest first.
        fn with_history(texts: &[&str]) -> Self {
            let mut rig = Self::idle();
            for text in texts {
                rig.dictate(text);
            }
            rig.calls();
            rig
        }

        fn dictate(&mut self, text: &str) {
            self.open();
            self.key();
            self.started();
            self.finish_with(text);
            self.popup(Event::Escape);
        }

        fn open_history(&mut self) {
            self.controller.open_history(self.now);
            self.answer_history();
        }

        /// Reads the pages asked for, as the storage thread does.
        fn answer_history(&mut self) {
            for load in mem::take(&mut self.controller.platform.loads) {
                let store = &self.controller.platform.store;
                let page = load.read(store);
                self.controller.history_loaded(load, page);
            }
        }

        fn act(&mut self, action: Action) {
            self.controller.history_action(action);
            self.answer_history();
        }

        /// The IDs and texts in the window, newest first.
        fn listed(&self) -> Vec<(EntryId, String)> {
            let Some(Contents::Page { page, .. }) =
                self.controller.history.view().map(|view| &view.contents)
            else {
                panic!("no page is shown");
            };
            let entries = page.entries.iter();
            entries
                .map(|entry| (entry.id, entry.text.clone()))
                .collect()
        }

        fn listed_texts(&self) -> Vec<String> {
            self.listed().into_iter().map(|(_, text)| text).collect()
        }

        fn selected(&self) -> Option<EntryId> {
            match self.controller.history.view().map(|view| &view.contents) {
                Some(Contents::Page { selected, .. }) => *selected,
                _ => None,
            }
        }

        /// What the window says went wrong.
        fn problem(&self) -> String {
            match self.controller.history.view().unwrap().notice.clone() {
                Some(Notice::Error { text, .. }) => text,
                _ => String::new(),
            }
        }
    }

    /// The calls other than drawing the window and reading pages.
    fn deeds(rig: &mut Rig) -> Vec<Call> {
        let mut calls = rig.calls();
        calls.retain(|call| !matches!(call, Call::RenderHistory | Call::LoadHistory(_)));
        calls
    }

    #[test]
    fn opening_shows_the_window_before_the_page_is_read() {
        let mut rig = Rig::with_history(&["one", "two"]);
        rig.controller.open_history(rig.now);
        assert_eq!(rig.calls(), [Call::LoadHistory(0), Call::ShowHistory]);
        rig.answer_history();
        assert_eq!(rig.calls(), [Call::RenderHistory]);
        assert_eq!(rig.listed_texts(), ["two", "one"]);
    }

    #[test]
    fn opening_again_brings_the_window_to_the_front_and_refreshes_it() {
        let mut rig = Rig::with_history(&["one"]);
        rig.open_history();
        rig.calls();
        rig.controller.open_history(rig.now);
        assert_eq!(rig.calls(), [Call::LoadHistory(0), Call::ShowHistory]);
        assert_eq!(rig.listed_texts(), ["one"]);
    }

    #[test]
    fn copying_takes_the_whole_text_and_leaves_the_window_open() {
        let long = "word ".repeat(100) + "\nlast line";
        let mut rig = Rig::with_history(&[&long]);
        rig.open_history();
        rig.calls();

        rig.act(Action::Copy(rig.selected().unwrap()));
        rig.act(Action::CopyPart("part".into()));

        assert_eq!(
            deeds(&mut rig),
            [Call::Copy(long), Call::Copy("part".into())]
        );
        assert!(rig.controller.history.is_open());
        assert_eq!(rig.problem(), "");
    }

    #[test]
    fn a_copy_that_fails_is_explained_in_the_window() {
        let mut rig = Rig::with_history(&["one"]);
        rig.open_history();
        rig.controller.platform.copy_result = Err(CopyError);
        rig.act(Action::Copy(rig.selected().unwrap()));
        assert_eq!(
            rig.problem(),
            "The text could not be copied to the clipboard."
        );
    }

    #[test]
    fn deleting_removes_the_named_entry_however_often_it_is_asked_for() {
        let mut rig = Rig::with_history(&["one", "two", "three"]);
        rig.open_history();
        let two = rig.listed()[1].0;
        rig.act(Action::Select(two));

        // Clicked twice before the window could show the next entry.
        rig.controller.history_action(Action::Delete(two));
        rig.controller.history_action(Action::Delete(two));
        rig.answer_history();

        assert_eq!(rig.listed_texts(), ["three", "one"]);
        assert_eq!(rig.selected(), Some(rig.listed()[1].0));
    }

    #[test]
    fn a_repeated_click_on_older_goes_one_page_further_only() {
        let texts: Vec<String> = (0..45).map(|n| n.to_string()).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let mut rig = Rig::with_history(&texts);
        rig.open_history();

        rig.controller.history_action(Action::ShowPage(1));
        rig.controller.history_action(Action::ShowPage(1));
        rig.answer_history();

        assert_eq!(rig.listed_texts()[0], "24");
    }

    #[test]
    fn a_failed_deletion_is_explained_in_the_window_or_else_in_the_next_pop_up() {
        let mut rig = Rig::with_history(&["one"]);
        rig.open_history();
        rig.controller
            .history_action(Action::Delete(EntryId::Dictation(1)));
        rig.controller.deletion_failed(&StoreError::UnknownVersion);
        rig.answer_history();
        assert!(rig.problem().contains("Nothing was deleted"));

        rig.act(Action::Close);
        rig.controller.deletion_failed(&StoreError::UnknownVersion);
        rig.open();
        assert!(rig.notice_text().contains("Nothing was deleted"));
    }

    #[test]
    fn everything_is_deleted_only_after_the_question() {
        let mut rig = Rig::with_history(&["one", "two"]);
        rig.open_history();

        rig.act(Action::ConfirmClear);
        rig.act(Action::AskToClear);
        rig.act(Action::CancelClear);
        rig.act(Action::ConfirmClear);
        rig.act(Action::AskToClear);
        assert_eq!(rig.listed_texts(), ["two", "one"]);

        rig.act(Action::ConfirmClear);
        assert_eq!(rig.listed_texts(), [""; 0]);
    }

    #[test]
    fn a_dictation_in_progress_is_not_listed_and_survives_clearing() {
        let mut rig = Rig::with_history(&["one"]);
        rig.open();
        rig.key();
        rig.started();
        rig.say("live");
        rig.pass(Duration::from_secs(1));
        rig.timer(Timer::Tick);

        rig.open_history();
        assert_eq!(rig.listed_texts(), ["one"]);
        rig.act(Action::AskToClear);
        rig.act(Action::ConfirmClear);
        rig.popup(Event::Escape);
        rig.answer_history();

        assert_eq!(rig.listed_texts(), ["live"]);
    }

    #[test]
    fn a_dictation_that_closes_appears_and_the_selection_stays() {
        let mut rig = Rig::with_history(&["one"]);
        rig.open_history();
        let one = rig.selected();
        rig.dictate("two");
        rig.answer_history();
        assert_eq!(rig.listed_texts(), ["two", "one"]);
        assert_eq!(rig.selected(), one);
    }

    #[test]
    fn a_dictation_deleted_while_its_pop_up_is_open_stays_deleted() {
        for edited_before in [false, true] {
            let mut rig = Rig::finished("private");
            if edited_before {
                rig.popup(Event::Edited("private, edited".into()));
            }
            rig.open_history();
            rig.act(Action::Delete(rig.selected().unwrap()));

            rig.popup(Event::Escape);
            rig.answer_history();

            assert_eq!(rig.listed_texts(), [""; 0]);
        }
    }

    #[test]
    fn text_edited_after_the_deletion_is_saved() {
        let mut rig = Rig::finished("private");
        rig.open_history();
        rig.act(Action::Delete(rig.selected().unwrap()));

        rig.popup(Event::Edited("new words".into()));
        rig.popup(Event::Escape);
        rig.answer_history();

        assert_eq!(rig.listed_texts(), ["new words"]);
    }

    #[test]
    fn a_page_that_arrives_after_closing_is_not_shown() {
        let mut rig = Rig::with_history(&["one"]);
        rig.controller.open_history(rig.now);
        rig.controller.history_action(Action::Close);
        rig.calls();
        rig.answer_history();
        assert_eq!(rig.calls(), []);
        assert!(!rig.controller.history.is_open());
    }

    #[test]
    fn closing_returns_to_the_previous_app_unless_something_else_is_open() {
        let mut rig = Rig::with_history(&["one"]);
        rig.controller.platform.active = true;
        rig.open_history();
        rig.calls();
        rig.act(Action::Close);
        assert_eq!(rig.calls(), [Call::CloseHistory, Call::HideApp]);

        rig.open_history();
        rig.open();
        rig.calls();
        rig.act(Action::Close);
        assert_eq!(rig.calls(), [Call::CloseHistory]);
        rig.popup(Event::Escape);

        rig.controller.open_settings(rig.now);
        rig.open_history();
        rig.calls();
        rig.act(Action::Close);
        assert_eq!(rig.calls(), [Call::CloseHistory, Call::FocusWindow]);
        rig.open_history();
        rig.calls();
        rig.controller
            .settings_action(settings_model::Action::Close);
        assert_eq!(rig.calls(), [Call::CloseSettings, Call::FocusWindow]);
    }

    #[test]
    fn closing_the_pop_up_leaves_an_open_history_window_in_front() {
        let mut rig = Rig::with_history(&["one"]);
        rig.controller.platform.active = true;
        rig.open_history();
        rig.open();
        rig.calls();
        rig.popup(Event::Escape);
        assert_eq!(deeds(&mut rig), [Call::Hide, Call::FocusWindow]);
    }

    #[test]
    fn inserting_when_started_from_history_explains_and_leaves_the_clipboard_alone() {
        let mut rig = Rig::finished("hello");
        rig.controller.platform.active = true;
        rig.open_history();
        rig.calls();
        rig.popup(Event::InsertButton);
        let calls = deeds(&mut rig);
        assert_eq!(calls, [Call::Render]);
        assert!(rig.notice_text().contains("Micropop is in front"));
    }

    #[test]
    fn opening_history_closes_a_pop_up_only_if_it_ended_without_words() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key_result(Ok(None));
        rig.open_history();
        assert!(!rig.is_open());

        let mut rig = Rig::finished("hello");
        rig.open_history();
        assert!(rig.is_open());
    }
}
