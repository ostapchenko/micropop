//! The states of one translation, from the first letter to closing.

use std::time::{Duration, Instant};

use crate::draft::{Cursor, Draft, Step, Voice};
use crate::languages::recognize;
use crate::speech::core::SpeechEvent;
use crate::text::TextEvent;

/// How long the owner has to stop typing before the text is translated.
pub const PAUSE: Duration = Duration::from_millis(700);

/// One of the two texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// What the owner wrote.
    Source,
    /// Its translation.
    Result,
}

/// What is selected where the owner is working.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selected {
    /// Nothing.
    Nothing,
    /// This part of a text.
    Part(Side, String),
}

/// What to translate, and into what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The text.
    pub text: String,
    /// The code of its language; `None` if it is to be found out.
    pub from: Option<String>,
    /// The code of the other language.
    pub to: String,
}

/// Something that happened to a translation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// It is on screen now.
    Opened,
    /// The owner changed the text.
    Edited(String),
    /// [`PAUSE`] has passed since some change.
    Paused,
    /// Enter was pressed.
    Enter {
        /// Whether this comes from holding the key down.
        repeat: bool,
    },
    /// The Insert button was clicked.
    InsertButton,
    /// Command+C was pressed or Copy clicked.
    Copy(Selected),
    /// The Listen button of this side was clicked.
    Listen(Side),
    /// Another language was chosen for the text; `None` finds it out.
    From(Option<String>),
    /// Another language was chosen for the translation.
    To(String),
    /// The two sides are to change places.
    Swap,
    /// The microphone button or the dictation shortcut was pressed.
    Microphone(Cursor),
    /// The speech session reported something.
    Speech(SpeechEvent),
    /// The service reported something.
    Text(TextEvent),
    /// Escape was pressed.
    Escape,
    /// The translation has been typed.
    Inserted,
    /// Nobody is at the Mac.
    Away,
    /// Something else takes the pop-up's place, or Micropop is quitting.
    Dismiss,
}

/// What the controller has to do, in the order given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Show the translation as it is now.
    Render,
    /// Start listening.
    StartSpeech,
    /// Stop recording and collect the last words.
    FinishSpeech,
    /// Stop the speech session and discard what is still coming.
    CancelSpeech,
    /// Come back with [`Event::Paused`] after [`PAUSE`].
    Wait,
    /// Ask the service for this, in place of anything asked before.
    Send(Job),
    /// Stop the answer and discard what is still coming.
    CancelSend,
    /// Keep the chosen languages for the next time.
    Remember,
    /// Read this side aloud, or stop reading it.
    Listen(Side),
    /// Put this text on the clipboard.
    CopyText(String),
    /// Type this text into the previous app.
    Insert(String),
    /// Write a complete translation to History.
    Save {
        /// What was translated.
        job: Job,
        /// The translation.
        result: String,
        /// Whether it is another one, rather than the last one with changes.
        another: bool,
    },
    /// Close the pop-up.
    Close,
}

/// How far the translation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    /// There is none.
    None,
    /// Asked for; the text on screen is still the one before.
    Asked,
    /// On its way.
    Arriving,
    /// Complete.
    Done,
}

/// One translation.
pub struct Translation {
    draft: Draft,
    from: Option<String>,
    to: String,
    /// The owner's languages.
    languages: Vec<String>,
    /// Whether the text is translated without being asked.
    automatic: bool,
    result: String,
    progress: Progress,
    /// What the result is a translation of.
    job: Option<Job>,
    /// What was last written to History.
    saved: Option<Job>,
    /// When to translate what was typed.
    due: Option<Instant>,
    /// Whether the translation is to be inserted once it is complete.
    insert_when_done: bool,
    closed: bool,
}

impl Translation {
    /// One between these languages, with this text to begin with.
    #[must_use]
    pub fn new(
        text: String,
        from: Option<String>,
        to: String,
        languages: Vec<String>,
        automatic: bool,
    ) -> Self {
        Self {
            draft: Draft::new(text),
            from,
            to,
            languages,
            automatic,
            result: String::new(),
            progress: Progress::None,
            job: None,
            saved: None,
            due: None,
            insert_when_done: false,
            closed: false,
        }
    }

    /// The text to translate.
    #[must_use]
    pub fn source(&self) -> &str {
        self.draft.text()
    }

    /// Changes whenever the text box has to take over [`source`](Self::source).
    #[must_use]
    pub fn source_changes(&self) -> u64 {
        self.draft.changes()
    }

    /// Where the cursor belongs then, in UTF-16 units.
    #[must_use]
    pub fn source_cursor(&self) -> usize {
        self.draft.cursor()
    }

    /// The translation, as far as it is there.
    #[must_use]
    pub fn result(&self) -> &str {
        &self.result
    }

    /// The chosen language of the text; `None` if it is found out.
    #[must_use]
    pub fn from(&self) -> Option<&str> {
        self.from.as_deref()
    }

    /// The language of the translation.
    #[must_use]
    pub fn to(&self) -> &str {
        &self.to
    }

    /// The owner's languages.
    #[must_use]
    pub fn languages(&self) -> &[String] {
        &self.languages
    }

    /// The language the text seems to be in, if none is chosen and it is clear.
    #[must_use]
    pub fn detected(&self) -> Option<&'static str> {
        if self.from.is_some() {
            return None;
        }
        recognize(self.source())
    }

    /// What the microphone is doing.
    #[must_use]
    pub fn voice(&self) -> Voice {
        self.draft.voice()
    }

    /// Whether a translation is on its way.
    #[must_use]
    pub fn is_translating(&self) -> bool {
        matches!(self.progress, Progress::Asked | Progress::Arriving)
    }

    /// Whether the translation is complete, and of the text as it is now.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.progress == Progress::Done && self.is_current()
    }

    /// Whether the translation on screen is of another text, or about to be replaced.
    #[must_use]
    pub fn is_outdated(&self) -> bool {
        self.progress == Progress::Asked || (self.progress == Progress::Done && !self.is_current())
    }

    /// Whether nothing of the translation asked for has arrived.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.progress == Progress::Asked
    }

    /// Whether the translation on screen can be copied.
    #[must_use]
    pub fn can_copy(&self) -> bool {
        self.progress == Progress::Done && !self.result.is_empty()
    }

    /// Whether the translation is inserted once it is complete.
    #[must_use]
    pub fn inserts_when_ready(&self) -> bool {
        self.insert_when_done
    }

    /// Takes in an event and returns what has to be done.
    pub fn handle(&mut self, event: Event, now: Instant) -> Vec<Effect> {
        if self.closed {
            return Vec::new();
        }
        match event {
            Event::Opened => self.translate_if_automatic(),
            Event::Edited(text) => self.edited(text, now),
            Event::Paused => {
                // A later change has a pause of its own.
                if self.due.is_some_and(|due| now >= due) && self.voice() == Voice::Off {
                    self.translate()
                } else {
                    Vec::new()
                }
            }
            Event::Enter { repeat } if !repeat => self.enter(),
            Event::InsertButton => self.insert(),
            Event::Copy(_) if self.voice() != Voice::Off => Vec::new(),
            Event::Copy(Selected::Part(Side::Source, text)) => vec![Effect::CopyText(text)],
            Event::Copy(Selected::Part(Side::Result, text)) => self.copy_and_close(text),
            Event::Copy(Selected::Nothing) if self.can_copy() => {
                self.copy_and_close(self.result.clone())
            }
            Event::Copy(Selected::Nothing) | Event::Enter { .. } => Vec::new(),
            Event::Listen(side) => vec![Effect::Listen(side)],
            Event::From(from) => self.choose(from, None),
            Event::To(to) => self.choose(self.from.clone(), Some(to)),
            Event::Swap => self.swap(),
            Event::Microphone(cursor) => done(self.draft.toggle(cursor)),
            Event::Speech(speech) => self.speech(speech),
            Event::Text(text) => self.text(text),
            Event::Escape => {
                let canceled = self.draft.cancel();
                if canceled.is_some() {
                    return done(canceled);
                }
                self.close()
            }
            Event::Away => done(self.draft.stop()),
            Event::Inserted | Event::Dismiss => self.close(),
        }
    }

    /// What a request would be about now.
    fn wanted(&self) -> Job {
        Job {
            text: self.source().trim().to_owned(),
            from: self.from.clone(),
            to: self.to.clone(),
        }
    }

    fn is_current(&self) -> bool {
        self.job.as_ref() == Some(&self.wanted())
    }

    fn is_blank(&self) -> bool {
        self.source().trim().is_empty()
    }

    fn edited(&mut self, text: String, now: Instant) -> Vec<Effect> {
        if !self.draft.edit(text) {
            return Vec::new();
        }
        self.insert_when_done = false;
        if self.is_blank() {
            return self.clear();
        }
        if !self.automatic {
            return vec![Effect::Render];
        }
        self.due = Some(now + PAUSE);
        vec![Effect::Wait, Effect::Render]
    }

    /// Without a text there is no translation either.
    fn clear(&mut self) -> Vec<Effect> {
        let was_translating = self.is_translating();
        self.result.clear();
        self.progress = Progress::None;
        self.job = None;
        self.saved = None;
        self.due = None;
        let cancel = was_translating.then_some(Effect::CancelSend);
        cancel.into_iter().chain([Effect::Render]).collect()
    }

    fn translate_if_automatic(&mut self) -> Vec<Effect> {
        if self.automatic {
            self.translate()
        } else {
            vec![Effect::Render]
        }
    }

    /// Asks for a translation, unless there is one of this very text or on its way.
    fn translate(&mut self) -> Vec<Effect> {
        self.due = None;
        if self.is_blank() {
            return self.clear();
        }
        if self.is_current() {
            return vec![Effect::Render];
        }
        let job = self.wanted();
        self.job = Some(job.clone());
        self.progress = Progress::Asked;
        vec![Effect::Send(job), Effect::Render]
    }

    fn enter(&mut self) -> Vec<Effect> {
        if self.voice() != Voice::Off {
            return done(self.draft.stop());
        }
        if self.is_blank() {
            return Vec::new();
        }
        if self.is_ready() {
            return self.insert();
        }
        if self.is_translating() && self.is_current() {
            self.insert_when_done = true;
            return vec![Effect::Render];
        }
        self.translate()
    }

    fn insert(&self) -> Vec<Effect> {
        if self.can_copy() {
            vec![Effect::Insert(self.result.clone())]
        } else {
            Vec::new()
        }
    }

    fn copy_and_close(&mut self, text: String) -> Vec<Effect> {
        let mut effects = vec![Effect::CopyText(text)];
        effects.extend(self.close());
        effects
    }

    /// Changes the languages. They stay different from each other.
    fn choose(&mut self, from: Option<String>, to: Option<String>) -> Vec<Effect> {
        let (old_from, old_to) = (self.from.clone(), self.to.clone());
        // The side just chosen stays, and the other one makes room.
        if let Some(to) = to {
            self.from = from.map(|from| if from == to { old_to } else { from });
            self.to = to;
        } else {
            if from.as_ref() == Some(&self.to) {
                self.to = old_from.unwrap_or_else(|| self.another_than(&old_to));
            }
            self.from = from;
        }
        self.insert_when_done = false;
        let mut effects = vec![Effect::Remember];
        // A translation that was asked for is wanted in the new language too.
        effects.extend(if self.job.is_some() {
            self.translate()
        } else {
            self.translate_if_automatic()
        });
        effects
    }

    /// The first of the owner's languages that is not this one.
    fn another_than(&self, language: &str) -> String {
        let mut languages = self.languages.iter();
        let other = languages.find(|known| *known != language);
        other.map_or_else(|| language.to_owned(), Clone::clone)
    }

    fn swap(&mut self) -> Vec<Effect> {
        if self.voice() != Voice::Off {
            return Vec::new();
        }
        let source = self
            .from
            .clone()
            .or_else(|| self.detected().map(str::to_owned))
            .filter(|source| *source != self.to)
            .unwrap_or_else(|| self.another_than(&self.to));
        let turns = self.is_ready() && !self.result.is_empty();
        self.from = Some(std::mem::replace(&mut self.to, source));
        self.insert_when_done = false;
        let mut effects = vec![Effect::Remember];
        if turns {
            // Each already is the translation of the other.
            let text = self.source().trim().to_owned();
            self.draft.set(std::mem::replace(&mut self.result, text));
            self.job = Some(self.wanted());
            effects.push(Effect::Render);
        } else {
            effects.extend(self.translate_if_automatic());
        }
        effects
    }

    fn speech(&mut self, event: SpeechEvent) -> Vec<Effect> {
        let finished = event == SpeechEvent::Finished;
        let step = self.draft.hear(event);
        let mut effects = done(step);
        if finished && step.is_some() {
            effects.extend(self.translate_if_automatic());
        }
        effects
    }

    fn text(&mut self, event: TextEvent) -> Vec<Effect> {
        if !self.is_translating() {
            return Vec::new();
        }
        match event {
            TextEvent::Piece(piece) => {
                if self.progress == Progress::Asked {
                    self.result.clear();
                    self.progress = Progress::Arriving;
                }
                self.result += &piece;
                vec![Effect::Render]
            }
            TextEvent::Finished => {
                if self.progress == Progress::Asked {
                    // An answer without a word.
                    self.result.clear();
                }
                self.progress = Progress::Done;
                let mut effects = vec![Effect::Render];
                effects.extend(self.save());
                if std::mem::take(&mut self.insert_when_done) {
                    effects.extend(self.insert());
                }
                effects
            }
            TextEvent::Failed(_) => {
                // Asked for again by the next Enter.
                self.job = None;
                self.progress = Progress::None;
                self.insert_when_done = false;
                vec![Effect::Render]
            }
        }
    }

    /// Writes what has just been completed to History. It is not left until the pop-up closes, as
    /// the owner may translate something else before.
    fn save(&mut self) -> Option<Effect> {
        if self.result.trim().is_empty() {
            return None;
        }
        let mut job = self.job.clone()?;
        job.from = job.from.or_else(|| recognize(&job.text).map(str::to_owned));
        let before = self.saved.replace(job.clone());
        let goes_on =
            before.is_some_and(|before| before.to == job.to && goes_on(&before.text, &job.text));
        Some(Effect::Save {
            job,
            result: self.result.clone(),
            another: !goes_on,
        })
    }

    fn close(&mut self) -> Vec<Effect> {
        self.closed = true;
        let mut effects = Vec::new();
        if self.voice() != Voice::Off {
            effects.push(Effect::CancelSpeech);
        }
        if self.is_translating() {
            effects.push(Effect::CancelSend);
        }
        effects.push(Effect::Close);
        effects
    }

    /// What would be lost by closing: a text whose translation is not in History.
    #[must_use]
    pub fn unsaved(&self) -> Option<&str> {
        (!self.is_blank() && !self.is_ready()).then(|| self.source())
    }
}

/// Whether a text is the one before with changes: what both begin and end with is at least half
/// of the shorter one.
fn goes_on(before: &str, after: &str) -> bool {
    let shorter = before.chars().count().min(after.chars().count());
    let alike = |(one, other): &(char, char)| one == other;
    let start = before.chars().zip(after.chars()).take_while(alike).count();
    let end = before.chars().rev().zip(after.chars().rev());
    let end = end.take(shorter - start).take_while(alike).count();
    (start + end) * 2 >= shorter
}

/// What a step of the microphone means for the controller.
fn done(step: Option<Step>) -> Vec<Effect> {
    let Some(step) = step else { return Vec::new() };
    let act = match step {
        Step::Start => Some(Effect::StartSpeech),
        Step::Finish => Some(Effect::FinishSpeech),
        Step::Cancel => Some(Effect::CancelSpeech),
        Step::Show => None,
    };
    act.into_iter().chain([Effect::Render]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{Failure, FailureKind};

    const ENTER: Event = Event::Enter { repeat: false };
    const HELLO: &str = "Where is the nearest station?";
    const PRYVIT: &str = "Де найближча станція?";

    struct Desk {
        it: Translation,
        now: Instant,
    }

    impl Desk {
        fn with(automatic: bool) -> Self {
            let languages = ["en", "uk", "de"].map(str::to_owned).to_vec();
            Self {
                it: Translation::new(String::new(), None, "uk".into(), languages, automatic),
                now: Instant::now(),
            }
        }

        fn on(&mut self, event: Event) -> Vec<Effect> {
            self.it.handle(event, self.now)
        }

        fn write(&mut self, text: &str) -> Vec<Effect> {
            self.on(Event::Edited(text.into()))
        }

        fn pause(&mut self) -> Vec<Effect> {
            self.now += PAUSE;
            self.on(Event::Paused)
        }

        fn answer(&mut self, text: &str) -> Vec<Effect> {
            self.on(Event::Text(TextEvent::Piece(text.into())));
            self.on(Event::Text(TextEvent::Finished))
        }

        /// With a text and its translation.
        fn translated() -> Self {
            let mut desk = Self::with(true);
            desk.write(HELLO);
            desk.pause();
            desk.answer(PRYVIT);
            desk
        }

        fn languages(&self) -> (Option<&str>, &str) {
            (self.it.from(), self.it.to())
        }
    }

    fn job(text: &str, from: Option<&str>, to: &str) -> Job {
        Job {
            text: text.into(),
            from: from.map(str::to_owned),
            to: to.into(),
        }
    }

    fn sent(effects: &[Effect]) -> Option<&Job> {
        effects.iter().find_map(|effect| match effect {
            Effect::Send(job) => Some(job),
            _ => None,
        })
    }

    #[test]
    fn a_pause_in_typing_translates() {
        let mut desk = Desk::with(true);
        assert!(desk.write("Hel").contains(&Effect::Wait));
        desk.now += PAUSE / 2;
        desk.write("Hello");
        desk.now += PAUSE / 2;
        assert_eq!(desk.on(Event::Paused), [], "the later letter starts anew");
        let effects = desk.pause();
        assert_eq!(sent(&effects), Some(&job("Hello", None, "uk")));
        assert!(desk.it.is_translating());
        assert_eq!(sent(&desk.pause()), None, "once is enough");
    }

    #[test]
    fn without_automatic_translation_only_enter_translates() {
        let mut desk = Desk::with(false);
        assert_eq!(desk.write("Hello"), [Effect::Render]);
        assert_eq!(desk.pause(), []);
        assert!(sent(&desk.on(ENTER)).is_some());
        desk.answer("Привіт");
        assert_eq!(desk.on(ENTER), [Effect::Insert("Привіт".into())]);
    }

    #[test]
    fn enter_translates_what_has_changed_instead_of_inserting_the_old() {
        let mut desk = Desk::translated();
        desk.write("Where?");
        assert!(!desk.it.is_ready());
        let effects = desk.on(ENTER);
        assert_eq!(sent(&effects), Some(&job("Where?", None, "uk")));
        assert_eq!(desk.it.result(), PRYVIT, "until the new one begins");
    }

    #[test]
    fn enter_while_it_arrives_inserts_it_once_complete_unless_edited() {
        let mut desk = Desk::with(true);
        desk.write("Hello");
        desk.on(ENTER);
        desk.on(ENTER);
        assert!(desk.it.inserts_when_ready());
        let effects = desk.answer("Привіт");
        assert!(effects.contains(&Effect::Insert("Привіт".into())));

        let mut desk = Desk::with(true);
        desk.write("Hello");
        desk.on(ENTER);
        desk.on(ENTER);
        desk.write("Hello!");
        let effects = desk.answer("Привіт");
        assert!(!effects.contains(&Effect::Insert("Привіт".into())));
    }

    #[test]
    fn holding_enter_and_an_empty_box_do_nothing() {
        let mut desk = Desk::with(true);
        assert_eq!(desk.on(ENTER), []);
        desk.write("Hello");
        assert_eq!(desk.on(Event::Enter { repeat: true }), []);
    }

    #[test]
    fn an_emptied_box_empties_the_translation_and_stops_the_request() {
        let mut desk = Desk::translated();
        desk.write("more");
        desk.pause();
        assert_eq!(desk.write(" "), [Effect::CancelSend, Effect::Render]);
        assert_eq!(desk.it.result(), "");
    }

    #[test]
    fn another_language_translates_again_and_is_remembered() {
        let mut desk = Desk::translated();
        let effects = desk.on(Event::To("de".into()));
        assert_eq!(effects[0], Effect::Remember);
        assert_eq!(sent(&effects), Some(&job(HELLO, None, "de")));
        let effects = desk.on(Event::From(Some("en".into())));
        assert_eq!(sent(&effects), Some(&job(HELLO, Some("en"), "de")));
    }

    #[test]
    fn the_two_languages_stay_different() {
        let mut desk = Desk::with(true);
        desk.on(Event::From(Some("uk".into())));
        assert_eq!(desk.languages(), (Some("uk"), "en"));
        desk.on(Event::To("uk".into()));
        assert_eq!(desk.languages(), (Some("en"), "uk"));
        desk.on(Event::From(Some("uk".into())));
        assert_eq!(desk.languages(), (Some("uk"), "en"));
    }

    #[test]
    fn swapping_turns_the_texts_without_asking_again() {
        let mut desk = Desk::translated();
        let effects = desk.on(Event::Swap);
        assert_eq!(effects, [Effect::Remember, Effect::Render]);
        assert_eq!(desk.languages(), (Some("uk"), "en"), "English was found");
        assert_eq!((desk.it.source(), desk.it.result()), (PRYVIT, HELLO));
        assert!(desk.it.is_ready());
        desk.on(Event::Swap);
        assert_eq!(desk.languages(), (Some("en"), "uk"));
        assert_eq!((desk.it.source(), desk.it.result()), (HELLO, PRYVIT));
    }

    #[test]
    fn swapping_without_a_translation_changes_only_the_languages() {
        let mut desk = Desk::with(true);
        desk.on(Event::Swap);
        assert_eq!(desk.languages(), (Some("uk"), "en"));
        desk.write(PRYVIT);
        assert!(sent(&desk.on(Event::Swap)).is_some());
        assert_eq!(desk.it.source(), PRYVIT);
    }

    #[test]
    fn spoken_words_are_translated_once_they_are_complete() {
        let mut desk = Desk::with(true);
        let effects = desk.on(Event::Microphone(Cursor::default()));
        assert_eq!(effects, [Effect::StartSpeech, Effect::Render]);
        desk.on(Event::Speech(SpeechEvent::Text("Hello".into())));
        assert_eq!(desk.pause(), []);
        assert_eq!(desk.on(ENTER), [Effect::FinishSpeech, Effect::Render]);
        let effects = desk.on(Event::Speech(SpeechEvent::Finished));
        assert_eq!(sent(&effects), Some(&job("Hello", None, "uk")));
    }

    #[test]
    fn escape_stops_listening_and_then_closes() {
        let mut desk = Desk::with(true);
        desk.on(Event::Microphone(Cursor::default()));
        assert_eq!(
            desk.on(Event::Escape),
            [Effect::CancelSpeech, Effect::Render]
        );
        assert_eq!(desk.on(Event::Escape), [Effect::Close]);
        assert_eq!(desk.write("late"), []);
    }

    #[test]
    fn a_failure_keeps_the_text_and_enter_tries_again() {
        let mut desk = Desk::with(true);
        desk.write("Hello");
        desk.pause();
        let failure = Failure {
            kind: FailureKind::Connection,
            message: "It broke.".into(),
        };
        desk.on(Event::Text(TextEvent::Failed(failure)));
        assert!(!desk.it.is_translating());
        assert_eq!(desk.it.unsaved(), Some("Hello"));
        assert!(sent(&desk.on(ENTER)).is_some());
    }

    #[test]
    fn a_translation_is_saved_once_complete_with_the_language_found() {
        let mut desk = Desk::with(true);
        desk.write(HELLO);
        desk.pause();
        let saved = Effect::Save {
            job: job(HELLO, Some("en"), "uk"),
            result: PRYVIT.into(),
            another: true,
        };
        assert_eq!(desk.answer(PRYVIT), [Effect::Render, saved]);
        assert_eq!(desk.on(Event::Escape), [Effect::Close]);

        let mut desk = Desk::with(true);
        desk.write("Hello");
        desk.pause();
        assert_eq!(desk.on(Event::Dismiss), [Effect::CancelSend, Effect::Close]);
    }

    #[test]
    fn a_changed_text_is_the_same_entry_and_another_text_or_language_a_new_one() {
        let mut desk = Desk::translated();
        let another = |desk: &mut Desk, event| {
            desk.on(event);
            desk.pause();
            desk.answer("…")
                .into_iter()
                .find_map(|effect| match effect {
                    Effect::Save { another, .. } => Some(another),
                    _ => None,
                })
        };
        let write = |text: &str| Event::Edited(text.into());
        assert_eq!(
            another(&mut desk, write(&format!("{HELLO} Now"))),
            Some(false)
        );
        assert_eq!(
            another(&mut desk, write("So, where is the nearest station? Now")),
            Some(false)
        );
        assert_eq!(another(&mut desk, write("Thanks a lot")), Some(true));
        assert_eq!(another(&mut desk, Event::To("de".into())), Some(true));
        desk.write("");
        assert_eq!(another(&mut desk, write("Thanks a lot")), Some(true));
    }

    #[test]
    fn copying_takes_the_translation_and_closes_but_a_part_of_the_text_stays() {
        let mut desk = Desk::translated();
        let part = Selected::Part(Side::Source, "Where".into());
        assert_eq!(
            desk.on(Event::Copy(part)),
            [Effect::CopyText("Where".into())]
        );
        let effects = desk.on(Event::Copy(Selected::Nothing));
        assert_eq!(effects.first(), Some(&Effect::CopyText(PRYVIT.into())));
        assert_eq!(effects.last(), Some(&Effect::Close));
        let mut empty = Desk::with(true);
        assert_eq!(empty.on(Event::Copy(Selected::Nothing)), []);
    }

    #[test]
    fn a_text_to_begin_with_is_translated_at_once() {
        let languages = vec!["en".into(), "uk".into()];
        let mut it = Translation::new("Hello".into(), None, "uk".into(), languages, true);
        assert!(sent(&it.handle(Event::Opened, Instant::now())).is_some());
    }
}
