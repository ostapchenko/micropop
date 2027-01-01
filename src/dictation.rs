//! The states of one dictation, from listening to closing.

use std::time::{Duration, Instant};

use crate::services::Failure;
use crate::speech::core::SpeechEvent;

/// The shortest time between two saves of live text.
const SAVE_INTERVAL: Duration = Duration::from_secs(1);

/// How a dictation is recorded in History.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Still listening or finishing.
    InProgress,
    /// Finished with all its words.
    Completed,
    /// Stopped by the user or by quitting.
    Canceled,
    /// Ended by an error.
    Failed,
}

/// What follows once the last words have arrived. The latest key press decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// The user looks at the text, and can edit it.
    Review,
    /// It is inserted.
    Insert,
    /// All of it is copied.
    Copy,
}

/// Where a dictation is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Words are taken in as they come. The microphone may still be on its way.
    Listening,
    /// The microphone is off and the last words are awaited.
    Finishing {
        /// What happens once the text is complete.
        next: Next,
    },
    /// The text is complete and can be edited.
    Finished,
    /// An error ended the dictation; the text can still be edited.
    Failed(Failure),
    /// The pop-up is gone; nothing more happens.
    Closed,
}

/// Something that happened to a dictation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The speech session reported something.
    Speech(SpeechEvent),
    /// Enter was pressed.
    Enter {
        /// Whether this comes from holding the key down.
        repeat: bool,
    },
    /// The dictation shortcut was pressed again: finish if need be, and insert.
    Submit,
    /// The Insert button was clicked.
    InsertButton,
    /// Command+C was pressed or Copy clicked.
    Copy {
        /// The selected text, if any.
        selection: Option<String>,
    },
    /// The Listen button was clicked.
    Listen,
    /// Escape was pressed.
    Escape,
    /// Micropop is quitting.
    Quit,
    /// Nobody is at the Mac: it was locked, goes to sleep or shows another user.
    Away,
    /// The user changed the text.
    Edited(String),
    /// The text has been typed.
    Inserted,
    /// Time has passed.
    Tick,
}

/// What the controller has to do, in the order given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Show the new state and text.
    Render,
    /// Stop recording and collect the last words.
    FinishSpeech,
    /// Stop the speech session and discard what is still coming.
    CancelSpeech,
    /// Write the dictation to History.
    Save {
        /// The dictated text, with any edits.
        text: String,
        /// How the dictation stands.
        status: Status,
    },
    /// Remove the saved entry; nothing was said after all.
    Discard,
    /// Put this text on the clipboard.
    CopyText(String),
    /// Read the text aloud, or stop reading it.
    Listen,
    /// Type this text into the previous app.
    Insert(String),
    /// Close the pop-up.
    Close,
}

/// One dictation.
pub struct Dictation {
    state: State,
    text: String,
    /// Whether words have arrived since the last save.
    unsaved: bool,
    /// The earliest time for the next live save; `None` means at once.
    save_from: Option<Instant>,
    /// Whether History has been given an entry for this dictation.
    stored: bool,
}

impl Dictation {
    /// A dictation that starts listening.
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            state: State::Listening,
            text: String::new(),
            unsaved: false,
            save_from: Some(now),
            stored: false,
        }
    }

    /// Where the dictation is.
    #[must_use]
    pub fn state(&self) -> &State {
        &self.state
    }

    /// The dictated text, with any edits.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Takes in an event and returns what has to be done.
    pub fn handle(&mut self, event: Event, now: Instant) -> Vec<Effect> {
        match event {
            Event::Speech(speech) => self.speech(speech, now),
            Event::Enter { repeat: false } => self.enter(now),
            Event::Submit => self.end_with(Next::Insert, now),
            Event::InsertButton => self.insert(),
            // The words are still changing, so all of them are copied once they are complete.
            Event::Copy { .. } if self.is_live() => self.end_with(Next::Copy, now),
            Event::Copy { selection } => self.copy(selection),
            Event::Listen if self.ended_status().is_some() && !self.text.is_empty() => {
                vec![Effect::Listen]
            }
            Event::Escape | Event::Quit => self.dismiss(),
            Event::Away => self.leave(now),
            Event::Edited(text) => {
                if self.ended_status().is_some() {
                    self.text = text;
                }
                Vec::new()
            }
            Event::Inserted => match self.ended_status() {
                Some(status) => self.close(status),
                None => Vec::new(),
            },
            Event::Tick if self.is_live() => self.save_if_due(now).into_iter().collect(),
            Event::Enter { repeat: true } | Event::Tick | Event::Listen => Vec::new(),
        }
    }

    fn speech(&mut self, event: SpeechEvent, now: Instant) -> Vec<Effect> {
        if !self.is_live() {
            return Vec::new();
        }
        match event {
            SpeechEvent::Text(text) => {
                self.text = text;
                self.unsaved = true;
                let mut effects = vec![Effect::Render];
                effects.extend(self.save_if_due(now));
                effects
            }
            // While finishing, a repeated finish would read as a request to insert.
            SpeechEvent::Idle if self.state == State::Listening => self.finish(Next::Review, now),
            SpeechEvent::Idle => Vec::new(),
            SpeechEvent::Finished => self.complete(),
            SpeechEvent::Failed(failure) => {
                self.state = State::Failed(failure);
                let mut effects = vec![Effect::CancelSpeech];
                effects.extend(self.save_or_discard(Status::Failed));
                effects.push(Effect::Render);
                effects
            }
        }
    }

    fn enter(&mut self, now: Instant) -> Vec<Effect> {
        let next = if self.state == State::Listening {
            Next::Review
        } else {
            Next::Insert
        };
        self.end_with(next, now)
    }

    fn leave(&mut self, now: Instant) -> Vec<Effect> {
        if self.is_live() {
            self.end_with(Next::Review, now)
        } else {
            Vec::new()
        }
    }

    /// Finishes unless that is done, and then goes on with `next`.
    fn end_with(&mut self, next: Next, now: Instant) -> Vec<Effect> {
        match self.state {
            State::Listening => self.finish(next, now),
            State::Finishing { next: before } if before == next => Vec::new(),
            State::Finishing { .. } => {
                self.state = State::Finishing { next };
                vec![Effect::Render]
            }
            State::Finished | State::Failed(_) | State::Closed => self.go_on_with(next),
        }
    }

    fn go_on_with(&mut self, next: Next) -> Vec<Effect> {
        match next {
            Next::Review => Vec::new(),
            Next::Insert => self.insert(),
            Next::Copy => self.copy(None),
        }
    }

    fn finish(&mut self, next: Next, now: Instant) -> Vec<Effect> {
        self.state = State::Finishing { next };
        let mut effects = vec![Effect::FinishSpeech];
        // A change of state is saved without waiting for the throttle.
        if self.unsaved {
            effects.extend(self.save_live(now));
        }
        effects.push(Effect::Render);
        effects
    }

    fn complete(&mut self) -> Vec<Effect> {
        let next = match self.state {
            State::Finishing { next } => next,
            State::Listening | State::Finished | State::Failed(_) | State::Closed => Next::Review,
        };
        if self.text.is_empty() {
            self.state = State::Closed;
            let ending = self.save_or_discard(Status::Completed);
            return ending.into_iter().chain([Effect::Close]).collect();
        }
        self.state = State::Finished;
        let mut effects: Vec<Effect> = self.save(Status::Completed).into_iter().collect();
        effects.push(Effect::Render);
        effects.extend(self.go_on_with(next));
        effects
    }

    fn insert(&self) -> Vec<Effect> {
        if self.ended_status().is_none() || self.text.is_empty() {
            return Vec::new();
        }
        vec![Effect::Insert(self.text.clone())]
    }

    fn copy(&mut self, selection: Option<String>) -> Vec<Effect> {
        let Some(status) = self.ended_status() else {
            return Vec::new();
        };
        let copied = selection
            .filter(|selected| !selected.is_empty())
            .unwrap_or_else(|| self.text.clone());
        // Copying nothing would only wipe the clipboard.
        if copied.is_empty() {
            return Vec::new();
        }
        let mut effects = vec![Effect::CopyText(copied)];
        effects.extend(self.close(status));
        effects
    }

    fn dismiss(&mut self) -> Vec<Effect> {
        match self.state {
            State::Listening | State::Finishing { .. } => {
                self.state = State::Closed;
                let mut effects = vec![Effect::CancelSpeech];
                effects.extend(self.save_or_discard(Status::Canceled));
                effects.push(Effect::Close);
                effects
            }
            State::Finished => self.close(Status::Completed),
            State::Failed(_) => self.close(Status::Failed),
            State::Closed => Vec::new(),
        }
    }

    fn close(&mut self, status: Status) -> Vec<Effect> {
        self.state = State::Closed;
        self.save(status)
            .into_iter()
            .chain([Effect::Close])
            .collect()
    }

    /// Whether speech is still being taken in.
    #[must_use]
    pub fn is_live(&self) -> bool {
        matches!(self.state, State::Listening | State::Finishing { .. })
    }

    /// The History status of a dictation whose text is now the user's to use.
    fn ended_status(&self) -> Option<Status> {
        match self.state {
            State::Finished => Some(Status::Completed),
            State::Failed(_) => Some(Status::Failed),
            State::Listening | State::Finishing { .. } | State::Closed => None,
        }
    }

    fn save_if_due(&mut self, now: Instant) -> Option<Effect> {
        let due = self.save_from.is_none_or(|from| now >= from);
        if self.unsaved && due {
            self.save_live(now)
        } else {
            None
        }
    }

    fn save_live(&mut self, now: Instant) -> Option<Effect> {
        let save = self.save(Status::InProgress)?;
        self.unsaved = false;
        self.stored = true;
        self.save_from = Some(now + SAVE_INTERVAL);
        Some(save)
    }

    /// How a dictation ends in History if it ends before it has finished: one with no
    /// words left takes back the entry made while they were there. Once finished, an
    /// empty text is the user's own doing and the entry stays, so plain `save` is used.
    fn save_or_discard(&self, status: Status) -> Option<Effect> {
        self.save(status)
            .or_else(|| self.stored.then_some(Effect::Discard))
    }

    /// Nothing is written while there is no text.
    fn save(&self, status: Status) -> Option<Effect> {
        (!self.text.is_empty()).then(|| Effect::Save {
            text: self.text.clone(),
            status,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::services::FailureKind;

    const ENTER: Event = Event::Enter { repeat: false };

    fn ms(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    fn words(text: &str) -> Event {
        Event::Speech(SpeechEvent::Text(text.into()))
    }

    fn finished() -> Event {
        Event::Speech(SpeechEvent::Finished)
    }

    fn failure() -> Failure {
        Failure {
            kind: FailureKind::Connection,
            message: "Connection lost".into(),
        }
    }

    fn failed() -> Event {
        Event::Speech(SpeechEvent::Failed(failure()))
    }

    fn save(text: &str, status: Status) -> Effect {
        Effect::Save {
            text: text.into(),
            status,
        }
    }

    fn insert(text: &str) -> Effect {
        Effect::Insert(text.into())
    }

    fn copy(selection: Option<&str>) -> Event {
        Event::Copy {
            selection: selection.map(Into::into),
        }
    }

    /// A dictation that has been given these events, all at `start`.
    fn after(start: Instant, events: &[Event]) -> Dictation {
        let mut dictation = Dictation::new(start);
        for event in events {
            dictation.handle(event.clone(), start);
        }
        dictation
    }

    #[test]
    fn enter_finishes() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello")]);

        assert_eq!(
            dictation.handle(ENTER, start),
            [Effect::FinishSpeech, Effect::Render]
        );
        assert_eq!(dictation.state(), &State::Finishing { next: Next::Review });
    }

    #[test]
    fn idle_finishes() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello")]);

        assert_eq!(
            dictation.handle(Event::Speech(SpeechEvent::Idle), start),
            [Effect::FinishSpeech, Effect::Render]
        );
        assert_eq!(dictation.state(), &State::Finishing { next: Next::Review });
    }

    #[test]
    fn leaving_the_mac_finishes_without_inserting() {
        let start = Instant::now();
        let mut listening = after(start, &[words("hello")]);
        assert_eq!(
            listening.handle(Event::Away, start),
            [Effect::FinishSpeech, Effect::Render]
        );
        assert_eq!(listening.state(), &State::Finishing { next: Next::Review });

        // A second Enter had asked to insert.
        let mut finishing = after(start, &[words("hello"), ENTER, ENTER]);
        assert_eq!(finishing.handle(Event::Away, start), [Effect::Render]);
        assert_eq!(
            finishing.handle(finished(), start),
            [save("hello", Status::Completed), Effect::Render]
        );

        for ending in [finished(), failed(), Event::Escape] {
            let mut over = after(start, &[words("hello"), ending]);
            let state = over.state().clone();
            assert_eq!(over.handle(Event::Away, start), []);
            assert_eq!(over.state(), &state);
        }
    }

    #[test]
    fn idle_while_finishing_does_not_ask_to_insert() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello"), ENTER]);

        assert_eq!(
            dictation.handle(Event::Speech(SpeechEvent::Idle), start),
            []
        );
        assert_eq!(dictation.state(), &State::Finishing { next: Next::Review });
    }

    #[test]
    fn finish_completes() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello"), ENTER]);

        assert_eq!(
            dictation.handle(finished(), start),
            [save("hello", Status::Completed), Effect::Render]
        );
        assert_eq!(dictation.state(), &State::Finished);
        assert_eq!(dictation.text(), "hello");
    }

    #[test]
    fn a_session_that_ends_by_itself_completes() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello")]);

        assert_eq!(
            dictation.handle(finished(), start),
            [save("hello", Status::Completed), Effect::Render]
        );
        assert_eq!(dictation.state(), &State::Finished);
    }

    #[test]
    fn second_enter_inserts() {
        let start = Instant::now();
        for trigger in [ENTER, Event::InsertButton] {
            let mut dictation = after(start, &[words("hello"), ENTER, finished()]);
            dictation.handle(Event::Edited("Hello".into()), start);

            assert_eq!(dictation.handle(trigger, start), [insert("Hello")]);
            assert_eq!(dictation.state(), &State::Finished);
            assert_eq!(
                dictation.handle(Event::Inserted, start),
                [save("Hello", Status::Completed), Effect::Close]
            );
            assert_eq!(dictation.state(), &State::Closed);
        }
    }

    #[test]
    fn quick_double_enter() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello"), ENTER]);

        assert_eq!(dictation.handle(ENTER, start), [Effect::Render]);
        assert_eq!(dictation.state(), &State::Finishing { next: Next::Insert });
        assert_eq!(
            dictation.handle(finished(), start),
            [
                save("hello", Status::Completed),
                Effect::Render,
                insert("hello")
            ]
        );
        assert_eq!(dictation.state(), &State::Finished);
    }

    #[test]
    fn held_enter_ignored() {
        let start = Instant::now();
        let held = Event::Enter { repeat: true };
        for events in [
            vec![words("hello")],
            vec![words("hello"), ENTER],
            vec![words("hello"), ENTER, finished()],
            vec![words("hello"), failed()],
            vec![words("hello"), Event::Escape],
        ] {
            let mut dictation = after(start, &events);
            let state = dictation.state().clone();

            assert_eq!(dictation.handle(held.clone(), start), []);
            assert_eq!(dictation.state(), &state);
        }
    }

    #[test]
    fn failure_after_double_enter() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello"), ENTER, ENTER]);

        assert_eq!(
            dictation.handle(failed(), start),
            [
                Effect::CancelSpeech,
                save("hello", Status::Failed),
                Effect::Render
            ]
        );
        assert_eq!(dictation.state(), &State::Failed(failure()));
        assert_eq!(dictation.handle(ENTER, start), [insert("hello")]);
    }

    #[test]
    fn failed_empty_enter() {
        let start = Instant::now();
        let mut dictation = after(start, &[failed()]);

        assert_eq!(dictation.state(), &State::Failed(failure()));
        assert_eq!(dictation.handle(ENTER, start), []);
        assert_eq!(dictation.handle(Event::InsertButton, start), []);
        assert_eq!(dictation.handle(copy(None), start), []);
        assert_eq!(dictation.handle(Event::Escape, start), [Effect::Close]);
    }

    #[test]
    fn escape_cancels() {
        let start = Instant::now();
        for events in [vec![words("hello")], vec![words("hello"), ENTER]] {
            let mut dictation = after(start, &events);

            assert_eq!(
                dictation.handle(Event::Escape, start),
                [
                    Effect::CancelSpeech,
                    save("hello", Status::Canceled),
                    Effect::Close
                ]
            );
            assert_eq!(dictation.state(), &State::Closed);
        }
    }

    #[test]
    fn escape_after_finish() {
        let start = Instant::now();
        for (ending, status) in [(finished(), Status::Completed), (failed(), Status::Failed)] {
            let mut dictation = after(start, &[words("hello"), ending]);

            assert_eq!(
                dictation.handle(Event::Escape, start),
                [save("hello", status), Effect::Close]
            );
            assert_eq!(dictation.state(), &State::Closed);
        }
    }

    #[test]
    fn copy_selection() {
        let start = Instant::now();
        for (ending, status) in [(finished(), Status::Completed), (failed(), Status::Failed)] {
            for (selection, copied) in [(Some("ell"), "ell"), (Some(""), "hello"), (None, "hello")]
            {
                let mut dictation = after(start, &[words("hello"), ending.clone()]);

                assert_eq!(
                    dictation.handle(copy(selection), start),
                    [
                        Effect::CopyText(copied.into()),
                        save("hello", status),
                        Effect::Close
                    ]
                );
                assert_eq!(dictation.state(), &State::Closed);
            }
        }
    }

    #[test]
    fn copying_while_live_finishes_and_copies_every_word() {
        let start = Instant::now();
        for before in [vec![], vec![ENTER], vec![Event::Submit]] {
            let mut dictation = after(start, &[words("hello")]);
            for event in before {
                dictation.handle(event, start);
            }

            dictation.handle(copy(Some("ell")), start);
            assert_eq!(dictation.state(), &State::Finishing { next: Next::Copy });
            // Holding the keys changes nothing.
            assert_eq!(dictation.handle(copy(None), start), []);

            dictation.handle(words("hello world"), start);
            assert_eq!(
                dictation.handle(finished(), start),
                [
                    save("hello world", Status::Completed),
                    Effect::Render,
                    Effect::CopyText("hello world".into()),
                    save("hello world", Status::Completed),
                    Effect::Close
                ]
            );
        }
    }

    #[test]
    fn submitting_while_live_finishes_and_inserts() {
        let start = Instant::now();
        for before in [vec![], vec![ENTER], vec![copy(None)]] {
            let mut dictation = after(start, &[words("hello")]);
            for event in before {
                dictation.handle(event, start);
            }

            dictation.handle(Event::Submit, start);
            assert_eq!(dictation.state(), &State::Finishing { next: Next::Insert });
            assert_eq!(
                dictation.handle(finished(), start),
                [
                    save("hello", Status::Completed),
                    Effect::Render,
                    insert("hello")
                ]
            );
        }
    }

    #[test]
    fn submitting_once_finished_inserts() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello"), finished()]);
        assert_eq!(dictation.handle(Event::Submit, start), [insert("hello")]);
    }

    #[test]
    fn after_a_failure_nothing_is_inserted_or_copied_by_itself() {
        let start = Instant::now();
        for event in [Event::Submit, copy(None)] {
            let mut dictation = after(start, &[words("hello"), event]);
            assert_eq!(
                dictation.handle(failed(), start),
                [
                    Effect::CancelSpeech,
                    save("hello", Status::Failed),
                    Effect::Render
                ]
            );
        }
    }

    #[test]
    fn leaving_the_mac_takes_back_what_was_to_follow() {
        let start = Instant::now();
        for event in [Event::Submit, copy(None)] {
            let mut dictation = after(start, &[words("hello"), event, Event::Away]);
            assert_eq!(
                dictation.handle(finished(), start),
                [save("hello", Status::Completed), Effect::Render]
            );
        }
    }

    #[test]
    fn live_text_is_read_only() {
        let start = Instant::now();
        for events in [vec![words("hello")], vec![words("hello"), ENTER]] {
            let mut dictation = after(start, &events);

            assert_eq!(dictation.handle(Event::Edited("x".into()), start), []);
            assert_eq!(dictation.handle(Event::InsertButton, start), []);
            assert_eq!(dictation.handle(Event::Inserted, start), []);
            assert_eq!(dictation.text(), "hello");
        }
    }

    #[test]
    fn edits_saved() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello"), finished()]);

        assert_eq!(dictation.handle(Event::Edited("x".into()), start), []);
        assert_eq!(dictation.text(), "x");
        assert_eq!(
            dictation.handle(Event::Escape, start),
            [save("x", Status::Completed), Effect::Close]
        );
    }

    #[test]
    fn empty_not_saved() {
        let start = Instant::now();

        let mut silent = after(start, &[ENTER]);
        assert_eq!(silent.handle(finished(), start), [Effect::Close]);
        assert_eq!(silent.state(), &State::Closed);

        let mut canceled = after(start, &[]);
        assert_eq!(
            canceled.handle(Event::Escape, start),
            [Effect::CancelSpeech, Effect::Close]
        );

        let mut broken = after(start, &[]);
        assert_eq!(
            broken.handle(failed(), start),
            [Effect::CancelSpeech, Effect::Render]
        );
    }

    /// A dictation whose words were saved and then taken back.
    fn retracted(start: Instant) -> Dictation {
        let mut dictation = Dictation::new(start);
        assert_eq!(
            dictation.handle(words("um"), start),
            [Effect::Render, save("um", Status::InProgress)]
        );
        dictation.handle(words(""), start);
        dictation
    }

    #[test]
    fn finishing_with_no_text_discards_the_saved_entry() {
        let start = Instant::now();
        for events in [vec![], vec![ENTER], vec![ENTER, ENTER]] {
            let mut dictation = retracted(start);
            for event in events {
                dictation.handle(event, start);
            }

            assert_eq!(
                dictation.handle(finished(), start),
                [Effect::Discard, Effect::Close]
            );
            assert_eq!(dictation.state(), &State::Closed);
        }
    }

    #[test]
    fn escape_and_quit_with_no_text_discard_the_saved_entry() {
        let start = Instant::now();
        for ending in [Event::Escape, Event::Quit] {
            for events in [vec![], vec![ENTER]] {
                let mut dictation = retracted(start);
                for event in events {
                    dictation.handle(event, start);
                }

                assert_eq!(
                    dictation.handle(ending.clone(), start),
                    [Effect::CancelSpeech, Effect::Discard, Effect::Close]
                );
            }
        }
    }

    #[test]
    fn a_failure_with_no_text_discards_the_saved_entry_once() {
        let start = Instant::now();
        for events in [vec![], vec![ENTER]] {
            let mut dictation = retracted(start);
            for event in events {
                dictation.handle(event, start);
            }

            assert_eq!(
                dictation.handle(failed(), start),
                [Effect::CancelSpeech, Effect::Discard, Effect::Render]
            );
            assert_eq!(dictation.handle(Event::Escape, start), [Effect::Close]);
        }
    }

    #[test]
    fn nothing_is_discarded_when_nothing_was_saved() {
        let start = Instant::now();
        for (ending, expected) in [
            (finished(), vec![Effect::Close]),
            (Event::Escape, vec![Effect::CancelSpeech, Effect::Close]),
            (Event::Quit, vec![Effect::CancelSpeech, Effect::Close]),
            (failed(), vec![Effect::CancelSpeech, Effect::Render]),
        ] {
            let mut dictation = after(start, &[words("")]);

            assert_eq!(dictation.handle(ending, start), expected);
        }
    }

    #[test]
    fn clearing_the_text_keeps_the_saved_entry() {
        let start = Instant::now();
        for ending in [finished(), failed()] {
            for closing in [Event::Escape, Event::Quit, Event::Inserted] {
                let mut dictation = after(start, &[words("hello"), ending.clone()]);

                assert_eq!(dictation.handle(Event::Edited(String::new()), start), []);
                assert_eq!(dictation.handle(closing, start), [Effect::Close]);
            }
        }
    }

    #[test]
    fn enter_with_the_text_cleared_does_nothing() {
        let start = Instant::now();
        for ending in [finished(), failed()] {
            let mut dictation = after(start, &[words("hello"), ending]);
            dictation.handle(Event::Edited(String::new()), start);
            let state = dictation.state().clone();

            assert_eq!(dictation.handle(ENTER, start), []);
            assert_eq!(dictation.handle(Event::InsertButton, start), []);
            assert_eq!(dictation.state(), &state);
        }
    }

    #[test]
    fn save_throttle() {
        let start = Instant::now();
        let mut dictation = Dictation::new(start);

        assert_eq!(
            dictation.handle(words("one"), start),
            [Effect::Render, save("one", Status::InProgress)]
        );
        assert_eq!(
            dictation.handle(words("one two"), ms(start, 500)),
            [Effect::Render]
        );
        assert_eq!(dictation.handle(Event::Tick, ms(start, 999)), []);
        assert_eq!(
            dictation.handle(Event::Tick, ms(start, 1_000)),
            [save("one two", Status::InProgress)]
        );
        assert_eq!(dictation.handle(Event::Tick, ms(start, 5_000)), []);
        assert_eq!(
            dictation.handle(words("one two three"), ms(start, 5_000)),
            [Effect::Render, save("one two three", Status::InProgress)]
        );
        assert_eq!(
            dictation.handle(words("one two three four"), ms(start, 5_999)),
            [Effect::Render]
        );
    }

    #[test]
    fn last_words_are_saved_while_finishing() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("one"), ENTER]);

        assert_eq!(
            dictation.handle(words("one two"), ms(start, 500)),
            [Effect::Render]
        );
        assert_eq!(
            dictation.handle(Event::Tick, ms(start, 1_000)),
            [save("one two", Status::InProgress)]
        );
    }

    #[test]
    fn finishing_saves_words_still_waiting() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("one"), words("one two")]);

        assert_eq!(
            dictation.handle(ENTER, ms(start, 100)),
            [
                Effect::FinishSpeech,
                save("one two", Status::InProgress),
                Effect::Render
            ]
        );
        assert_eq!(dictation.handle(Event::Tick, ms(start, 2_000)), []);
    }

    #[test]
    fn connection_failure() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello")]);

        assert_eq!(
            dictation.handle(failed(), start),
            [
                Effect::CancelSpeech,
                save("hello", Status::Failed),
                Effect::Render
            ]
        );
        assert_eq!(dictation.state(), &State::Failed(failure()));
        assert_eq!(dictation.text(), "hello");
    }

    #[test]
    fn quit_cancels() {
        let start = Instant::now();
        for events in [vec![words("hello")], vec![words("hello"), ENTER]] {
            let mut dictation = after(start, &events);

            assert_eq!(
                dictation.handle(Event::Quit, start),
                [
                    Effect::CancelSpeech,
                    save("hello", Status::Canceled),
                    Effect::Close
                ]
            );
            assert_eq!(dictation.state(), &State::Closed);
        }
    }

    #[test]
    fn quit_after_finish_saves_edits() {
        let start = Instant::now();
        let mut dictation = after(
            start,
            &[words("hello"), finished(), Event::Edited("x".into())],
        );

        assert_eq!(
            dictation.handle(Event::Quit, start),
            [save("x", Status::Completed), Effect::Close]
        );
    }

    #[test]
    fn late_events() {
        let start = Instant::now();
        for events in [
            vec![words("hello"), finished()],
            vec![words("hello"), failed()],
            vec![words("hello"), Event::Escape],
        ] {
            let mut dictation = after(start, &events);
            let state = dictation.state().clone();

            for late in [
                words("late"),
                Event::Speech(SpeechEvent::Idle),
                finished(),
                failed(),
                Event::Tick,
            ] {
                assert_eq!(dictation.handle(late, ms(start, 5_000)), []);
            }
            assert_eq!(dictation.state(), &state);
            assert_eq!(dictation.text(), "hello");
        }
    }

    #[test]
    fn nothing_happens_once_closed() {
        let start = Instant::now();
        let mut dictation = after(start, &[words("hello"), Event::Escape]);

        for event in [
            ENTER,
            Event::InsertButton,
            copy(None),
            Event::Escape,
            Event::Quit,
            Event::Edited("x".into()),
            Event::Inserted,
        ] {
            assert_eq!(dictation.handle(event, start), []);
        }
        assert_eq!(dictation.state(), &State::Closed);
    }
}
