//! The states of one conversation, from the first message to closing.

use std::time::{Duration, Instant};

use crate::speech::core::SpeechEvent;
use crate::speech::transcript::join;
use crate::store::SaveKind;
use crate::text::{Message, Role, TextEvent};

/// The shortest time between two saves of an answer on its way.
const SAVE_INTERVAL: Duration = Duration::from_secs(1);

/// What the microphone is doing for the text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// It is off.
    Off,
    /// Words are taken in as they come. The microphone may still be on its way.
    Listening,
    /// It is off and the last words are awaited.
    Finishing,
}

/// The text box as the microphone finds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    /// The text before the selection.
    pub before: String,
    /// The selected text, which spoken words replace.
    pub selected: String,
    /// The text after the selection.
    pub after: String,
}

/// What is selected where the owner is working.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selected {
    /// Nothing.
    Nothing,
    /// This part of the text box.
    Draft(String),
    /// This part of a message.
    Message(String),
}

/// Something that happened to a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Enter was pressed.
    Enter {
        /// Whether this comes from holding the key down.
        repeat: bool,
        /// Whether the cursor is in the latest answer.
        in_answer: bool,
    },
    /// Command+C was pressed.
    Copy(Selected),
    /// The Copy button of the message at this place was clicked.
    CopyMessage(usize),
    /// Escape was pressed.
    Escape,
    /// Try Again was clicked.
    Retry,
    /// The microphone button or the dictation shortcut was pressed.
    Microphone(Cursor),
    /// The speech session reported something.
    Speech(SpeechEvent),
    /// The service reported something.
    Text(TextEvent),
    /// The owner changed the text box.
    DraftEdited(String),
    /// The owner changed the latest answer.
    AnswerEdited(String),
    /// The text has been typed.
    Inserted,
    /// Nobody is at the Mac.
    Away,
    /// Something else takes the pop-up's place, or Micropop is quitting.
    Dismiss,
}

/// What the controller has to do, in the order given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Show the conversation as it is now.
    Render,
    /// Start listening.
    StartSpeech,
    /// Stop recording and collect the last words.
    FinishSpeech,
    /// Stop the speech session and discard what is still coming.
    CancelSpeech,
    /// Ask the service to answer these messages.
    Send(Vec<Message>),
    /// Stop the answer and discard what is still coming.
    CancelSend,
    /// Write the conversation to History.
    Save(SaveKind),
    /// Put this text on the clipboard.
    CopyText(String),
    /// Type this text into the previous app.
    Insert(String),
    /// Close the pop-up.
    Close,
}

/// One conversation.
pub struct Conversation {
    messages: Vec<Message>,
    draft: String,
    /// How often the text box was changed other than by the owner.
    draft_changes: u64,
    /// Where the cursor belongs after the last such change, in UTF-16 units.
    draft_cursor: usize,
    voice: Voice,
    /// What the microphone found.
    around: Cursor,
    answering: bool,
    /// The earliest time for the next save of an answer on its way.
    save_from: Option<Instant>,
    closed: bool,
}

impl Conversation {
    /// A conversation with these messages so far and this unsent text.
    #[must_use]
    pub fn new(messages: Vec<Message>, draft: String) -> Self {
        Self {
            messages,
            draft_cursor: draft.encode_utf16().count(),
            draft,
            draft_changes: 1,
            voice: Voice::Off,
            around: Cursor::default(),
            answering: false,
            save_from: None,
            closed: false,
        }
    }

    /// Everything said so far.
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// The text that has not been sent.
    #[must_use]
    pub fn draft(&self) -> &str {
        &self.draft
    }

    /// Changes whenever the text box has to take over [`draft`](Self::draft). Otherwise what
    /// the owner has typed there is newer.
    #[must_use]
    pub fn draft_changes(&self) -> u64 {
        self.draft_changes
    }

    /// Where the cursor belongs then, in UTF-16 units.
    #[must_use]
    pub fn draft_cursor(&self) -> usize {
        self.draft_cursor
    }

    /// What the microphone is doing.
    #[must_use]
    pub fn voice(&self) -> Voice {
        self.voice
    }

    /// Whether an answer is on its way.
    #[must_use]
    pub fn is_answering(&self) -> bool {
        self.answering
    }

    /// Whether the last message is without a complete answer, which can be asked for again.
    #[must_use]
    pub fn can_retry(&self) -> bool {
        let answered = |last: &Message| last.role == Role::Assistant && last.complete;
        !self.answering && self.messages.last().is_some_and(|last| !answered(last))
    }

    /// The place of the answer that can be edited and inserted.
    #[must_use]
    pub fn latest_answer(&self) -> Option<usize> {
        let last = self.messages.last()?;
        (last.role == Role::Assistant && last.complete).then(|| self.messages.len() - 1)
    }

    /// Takes in an event and returns what has to be done.
    pub fn handle(&mut self, event: Event, now: Instant) -> Vec<Effect> {
        if self.closed {
            return Vec::new();
        }
        match event {
            Event::Enter { repeat: true, .. } => Vec::new(),
            Event::Enter { in_answer, .. } => self.enter(in_answer),
            Event::Copy(_) if self.voice != Voice::Off => Vec::new(),
            Event::Copy(Selected::Draft(text)) => vec![Effect::CopyText(text)],
            Event::Copy(Selected::Message(text)) => self.copy_and_close(text),
            Event::Copy(Selected::Nothing) => self.copy_answer(),
            Event::CopyMessage(place) => {
                let message = self.messages.get(place);
                message
                    .map(|message| Effect::CopyText(message.text.clone()))
                    .into_iter()
                    .collect()
            }
            Event::Escape => self.escape(),
            Event::Retry => self.retry(),
            Event::Microphone(cursor) => self.microphone(cursor),
            Event::Speech(speech) => self.speech(speech),
            Event::Text(text) => self.text(text, now),
            Event::DraftEdited(text) => {
                // While listening the box belongs to the microphone.
                if self.voice == Voice::Off {
                    self.draft = text;
                }
                Vec::new()
            }
            Event::AnswerEdited(text) => {
                if let Some(answer) = self
                    .latest_answer()
                    .and_then(|at| self.messages.get_mut(at))
                {
                    answer.text = text;
                }
                Vec::new()
            }
            Event::Inserted | Event::Dismiss => self.close(),
            Event::Away => self.stop_listening(),
        }
    }

    fn enter(&mut self, in_answer: bool) -> Vec<Effect> {
        if self.voice != Voice::Off {
            return self.stop_listening();
        }
        if self.answering {
            return Vec::new();
        }
        if in_answer || self.draft.trim().is_empty() {
            return self.insert();
        }
        self.messages.push(Message {
            role: Role::User,
            text: self.draft.trim().to_owned(),
            complete: true,
        });
        self.set_draft(String::new(), 0);
        self.send()
    }

    fn insert(&self) -> Vec<Effect> {
        self.latest_answer()
            .and_then(|at| self.messages.get(at))
            .filter(|answer| !answer.text.is_empty())
            .map(|answer| Effect::Insert(answer.text.clone()))
            .into_iter()
            .collect()
    }

    fn retry(&mut self) -> Vec<Effect> {
        if !self.can_retry() {
            return Vec::new();
        }
        // The new answer takes the place of what there was of the old one.
        self.messages.pop_if(|last| last.role == Role::Assistant);
        self.send()
    }

    fn send(&mut self) -> Vec<Effect> {
        self.answering = true;
        self.save_from = None;
        // Services refuse empty messages, which editing an answer can leave.
        let messages = self
            .messages
            .iter()
            .filter(|message| !message.text.trim().is_empty())
            .cloned()
            .collect();
        vec![
            Effect::Save(SaveKind::Sent),
            Effect::Send(messages),
            Effect::Render,
        ]
    }

    fn text(&mut self, event: TextEvent, now: Instant) -> Vec<Effect> {
        if !self.answering {
            return Vec::new();
        }
        match event {
            TextEvent::Piece(piece) => {
                match self.messages.last_mut() {
                    Some(last) if last.role == Role::Assistant => last.text += &piece,
                    Some(_) | None => self.messages.push(Message {
                        role: Role::Assistant,
                        text: piece,
                        complete: false,
                    }),
                }
                let mut effects = vec![Effect::Render];
                if self.save_from.is_none_or(|from| now >= from) {
                    self.save_from = Some(now + SAVE_INTERVAL);
                    effects.push(Effect::Save(SaveKind::Update));
                }
                effects
            }
            TextEvent::Finished => {
                if let Some(last) = self.messages.last_mut() {
                    last.complete = true;
                }
                self.end_answer()
            }
            TextEvent::Failed(_) => self.end_answer(),
        }
    }

    fn end_answer(&mut self) -> Vec<Effect> {
        self.answering = false;
        vec![Effect::Save(SaveKind::Update), Effect::Render]
    }

    fn copy_answer(&mut self) -> Vec<Effect> {
        let answer = self
            .messages
            .iter()
            .rev()
            .find(|message| message.role == Role::Assistant && message.complete)
            .map(|answer| answer.text.clone());
        answer.map_or_else(Vec::new, |text| self.copy_and_close(text))
    }

    fn copy_and_close(&mut self, text: String) -> Vec<Effect> {
        // Copying nothing would only wipe the clipboard.
        if text.is_empty() {
            return Vec::new();
        }
        let mut effects = vec![Effect::CopyText(text)];
        effects.extend(self.close());
        effects
    }

    fn escape(&mut self) -> Vec<Effect> {
        if self.voice != Voice::Off {
            self.voice = Voice::Off;
            return vec![Effect::CancelSpeech, Effect::Render];
        }
        if self.answering {
            let mut effects = vec![Effect::CancelSend];
            effects.extend(self.end_answer());
            return effects;
        }
        self.close()
    }

    fn close(&mut self) -> Vec<Effect> {
        self.closed = true;
        let mut effects = Vec::new();
        if self.voice != Voice::Off {
            effects.push(Effect::CancelSpeech);
        }
        if self.answering {
            effects.push(Effect::CancelSend);
        }
        if !self.messages.is_empty() {
            effects.push(Effect::Save(SaveKind::Update));
        }
        effects.push(Effect::Close);
        effects
    }

    fn microphone(&mut self, cursor: Cursor) -> Vec<Effect> {
        if self.voice != Voice::Off {
            return self.stop_listening();
        }
        self.voice = Voice::Listening;
        self.around = cursor;
        self.place_words("");
        vec![Effect::StartSpeech, Effect::Render]
    }

    fn stop_listening(&mut self) -> Vec<Effect> {
        if self.voice != Voice::Listening {
            return Vec::new();
        }
        self.voice = Voice::Finishing;
        vec![Effect::FinishSpeech, Effect::Render]
    }

    fn speech(&mut self, event: SpeechEvent) -> Vec<Effect> {
        if self.voice == Voice::Off {
            return Vec::new();
        }
        match event {
            SpeechEvent::Text(words) => {
                self.place_words(&words);
                vec![Effect::Render]
            }
            SpeechEvent::Idle => self.stop_listening(),
            SpeechEvent::Finished => {
                self.voice = Voice::Off;
                vec![Effect::Render]
            }
            SpeechEvent::Failed(_) => {
                self.voice = Voice::Off;
                vec![Effect::CancelSpeech, Effect::Render]
            }
        }
    }

    /// Puts the spoken words where the cursor was. Without any, the text stays as it was.
    fn place_words(&mut self, words: &str) {
        let mut text = self.around.before.clone();
        if words.is_empty() {
            text += &self.around.selected;
        } else {
            join(&mut text, words);
        }
        let cursor = text.encode_utf16().count();
        if words.is_empty() {
            text += &self.around.after;
        } else if !self.around.after.is_empty() {
            join(&mut text, &self.around.after);
        }
        self.set_draft(text, cursor);
    }

    fn set_draft(&mut self, text: String, cursor: usize) {
        self.draft = text;
        self.draft_cursor = cursor;
        self.draft_changes += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{Failure, FailureKind};

    const ENTER: Event = Event::Enter {
        repeat: false,
        in_answer: false,
    };
    const IN_ANSWER: Event = Event::Enter {
        repeat: false,
        in_answer: true,
    };
    const UPDATE: Effect = Effect::Save(SaveKind::Update);

    /// A conversation with a clock that the test moves.
    struct Talk {
        talk: Conversation,
        now: Instant,
    }

    impl Talk {
        fn new() -> Self {
            Self {
                talk: Conversation::new(Vec::new(), String::new()),
                now: Instant::now(),
            }
        }

        /// One question, sent.
        fn asked() -> Self {
            let mut talk = Self::new();
            talk.write("question");
            talk.on(ENTER);
            talk
        }

        /// One question with its answer.
        fn answered() -> Self {
            let mut talk = Self::asked();
            talk.piece("answer");
            talk.on(Event::Text(TextEvent::Finished));
            talk
        }

        fn on(&mut self, event: Event) -> Vec<Effect> {
            self.talk.handle(event, self.now)
        }

        fn write(&mut self, text: &str) {
            assert_eq!(self.on(Event::DraftEdited(text.into())), []);
        }

        fn piece(&mut self, text: &str) -> Vec<Effect> {
            self.on(Event::Text(TextEvent::Piece(text.into())))
        }

        fn say(&mut self, text: &str) -> Vec<Effect> {
            self.on(Event::Speech(SpeechEvent::Text(text.into())))
        }

        fn listen(&mut self, before: &str, selected: &str, after: &str) -> Vec<Effect> {
            self.on(Event::Microphone(Cursor {
                before: before.into(),
                selected: selected.into(),
                after: after.into(),
            }))
        }

        /// Each message as its author, text and completeness.
        fn said(&self) -> Vec<(Role, &str, bool)> {
            self.talk
                .messages()
                .iter()
                .map(|one| (one.role, one.text.as_str(), one.complete))
                .collect()
        }
    }

    fn sent(effects: &[Effect]) -> Vec<&str> {
        let messages = effects.iter().find_map(|effect| match effect {
            Effect::Send(messages) => Some(messages),
            _ => None,
        });
        messages
            .unwrap()
            .iter()
            .map(|message| message.text.as_str())
            .collect()
    }

    fn failed() -> Failure {
        Failure {
            kind: FailureKind::Connection,
            message: "No connection".into(),
        }
    }

    #[test]
    fn enter_sends_the_text_and_empties_the_box() {
        let mut talk = Talk::new();
        talk.write(" question\n");
        let before = talk.talk.draft_changes();

        let effects = talk.on(ENTER);

        assert_eq!(sent(&effects), ["question"]);
        assert_eq!(effects[0], Effect::Save(SaveKind::Sent));
        assert_eq!(talk.talk.draft(), "");
        assert_ne!(talk.talk.draft_changes(), before);
        assert!(talk.talk.is_answering());
    }

    #[test]
    fn holding_enter_and_an_empty_box_without_an_answer_do_nothing() {
        let mut talk = Talk::new();
        assert_eq!(talk.on(ENTER), []);
        talk.write(" \n");
        assert_eq!(talk.on(ENTER), []);
        talk.write("question");
        let held = Event::Enter {
            repeat: true,
            in_answer: false,
        };
        assert_eq!(talk.on(held), []);
    }

    #[test]
    fn enter_in_an_empty_box_inserts_the_latest_answer() {
        let mut talk = Talk::answered();
        assert_eq!(talk.on(ENTER), [Effect::Insert("answer".into())]);
        assert_eq!(talk.on(Event::Inserted), [UPDATE, Effect::Close]);
    }

    #[test]
    fn enter_in_the_answer_inserts_it_even_with_text_in_the_box() {
        let mut talk = Talk::answered();
        talk.write("follow-up");
        assert_eq!(talk.on(IN_ANSWER), [Effect::Insert("answer".into())]);
    }

    #[test]
    fn enter_does_nothing_while_an_answer_arrives() {
        let mut talk = Talk::asked();
        talk.piece("ans");
        talk.write("follow-up");
        assert_eq!(talk.on(ENTER), []);
        assert_eq!(talk.talk.draft(), "follow-up");
    }

    #[test]
    fn a_follow_up_is_based_on_the_edited_answer() {
        let mut talk = Talk::answered();
        talk.on(Event::AnswerEdited("better answer".into()));
        talk.write("warmer");
        let effects = talk.on(ENTER);
        assert_eq!(sent(&effects), ["question", "better answer", "warmer"]);
    }

    #[test]
    fn an_answer_edited_to_nothing_is_not_sent_or_inserted() {
        let mut talk = Talk::answered();
        talk.on(Event::AnswerEdited(String::new()));
        assert_eq!(talk.on(ENTER), []);
        assert_eq!(talk.on(Event::Copy(Selected::Nothing)), []);
        talk.write("again");
        let effects = talk.on(ENTER);
        assert_eq!(sent(&effects), ["question", "again"]);
    }

    #[test]
    fn an_answer_cannot_be_edited_while_it_arrives() {
        let mut talk = Talk::asked();
        talk.piece("ans");
        talk.on(Event::AnswerEdited("other".into()));
        assert_eq!(talk.said()[1], (Role::Assistant, "ans", false));
    }

    #[test]
    fn pieces_make_one_answer_saved_at_most_once_a_second() {
        let mut talk = Talk::asked();
        assert_eq!(talk.piece("a"), [Effect::Render, UPDATE]);
        assert_eq!(talk.piece("b"), [Effect::Render]);
        talk.now += SAVE_INTERVAL;
        assert_eq!(talk.piece("c"), [Effect::Render, UPDATE]);
        assert_eq!(
            talk.on(Event::Text(TextEvent::Finished)),
            [UPDATE, Effect::Render]
        );
        assert_eq!(talk.said()[1], (Role::Assistant, "abc", true));
    }

    #[test]
    fn a_failed_send_keeps_the_message_for_another_try() {
        let mut talk = Talk::asked();
        talk.on(Event::Text(TextEvent::Failed(failed())));
        assert_eq!(talk.said(), [(Role::User, "question", true)]);
        assert!(talk.talk.can_retry());

        let effects = talk.on(Event::Retry);

        assert_eq!(sent(&effects), ["question"]);
        assert!(!talk.talk.can_retry());
        assert_eq!(talk.on(Event::Retry), []);
    }

    #[test]
    fn a_partial_answer_is_kept_and_replaced_only_by_another_try() {
        let mut talk = Talk::asked();
        talk.piece("ans");
        talk.on(Event::Text(TextEvent::Failed(failed())));
        assert_eq!(talk.said()[1], (Role::Assistant, "ans", false));
        assert_eq!(talk.on(ENTER), [], "nothing complete to insert");

        let effects = talk.on(Event::Retry);

        assert_eq!(sent(&effects), ["question"]);
        assert_eq!(talk.said().len(), 1);
    }

    #[test]
    fn escape_stops_the_answer_then_closes() {
        let mut talk = Talk::asked();
        talk.piece("ans");
        assert_eq!(
            talk.on(Event::Escape),
            [Effect::CancelSend, UPDATE, Effect::Render]
        );
        assert_eq!(talk.piece("wer"), [], "late pieces are ignored");
        assert_eq!(talk.said()[1], (Role::Assistant, "ans", false));
        assert_eq!(talk.on(Event::Escape), [UPDATE, Effect::Close]);
        assert_eq!(talk.on(Event::Escape), []);
    }

    #[test]
    fn a_conversation_without_messages_is_not_saved() {
        let mut talk = Talk::new();
        talk.write("unsent");
        assert_eq!(talk.on(Event::Escape), [Effect::Close]);
        assert_eq!(talk.talk.draft(), "unsent");
    }

    #[test]
    fn copying_from_the_box_stays_open_and_from_an_answer_closes() {
        let copied = |text: &str| Effect::CopyText(text.into());
        let mut talk = Talk::answered();
        let draft = Event::Copy(Selected::Draft("part".into()));
        assert_eq!(talk.on(draft), [copied("part")]);
        assert_eq!(talk.on(Event::CopyMessage(1)), [copied("answer")]);
        let message = Event::Copy(Selected::Message("swer".into()));
        assert_eq!(talk.on(message), [copied("swer"), UPDATE, Effect::Close]);

        let mut talk = Talk::answered();
        assert_eq!(
            talk.on(Event::Copy(Selected::Nothing)),
            [copied("answer"), UPDATE, Effect::Close]
        );
        assert_eq!(Talk::new().on(Event::Copy(Selected::Nothing)), []);
    }

    #[test]
    fn copying_while_an_answer_arrives_takes_the_complete_one_before() {
        let mut talk = Talk::answered();
        talk.write("more");
        talk.on(ENTER);
        talk.piece("sec");
        assert_eq!(
            talk.on(Event::Copy(Selected::Nothing)),
            [
                Effect::CopyText("answer".into()),
                Effect::CancelSend,
                UPDATE,
                Effect::Close
            ]
        );
    }

    #[test]
    fn spoken_words_replace_the_selection_with_spaces_where_needed() {
        let mut talk = Talk::new();
        assert_eq!(
            talk.listen("Hi", " Bob", "see you"),
            [Effect::StartSpeech, Effect::Render]
        );
        assert_eq!(talk.talk.draft(), "Hi Bobsee you");
        talk.say("there");
        assert_eq!(talk.talk.draft(), "Hi there see you");
        talk.say("Zoë 👋");
        assert_eq!(talk.talk.draft(), "Hi Zoë 👋 see you");
        assert_eq!(talk.talk.draft_cursor(), 9);
    }

    #[test]
    fn a_selection_survives_if_nothing_is_said() {
        let mut talk = Talk::new();
        talk.listen("a ", "b", " c");
        talk.say("word");
        talk.say("");
        talk.on(Event::Speech(SpeechEvent::Finished));
        assert_eq!(talk.talk.draft(), "a b c");
        assert_eq!(talk.talk.voice(), Voice::Off);
    }

    #[test]
    fn enter_stops_listening_and_sends_nothing() {
        let mut talk = Talk::new();
        talk.listen("", "", "");
        talk.say("hello");
        assert_eq!(talk.on(ENTER), [Effect::FinishSpeech, Effect::Render]);
        assert_eq!(talk.on(ENTER), []);
        talk.say("hello you");
        talk.on(Event::Speech(SpeechEvent::Finished));
        assert_eq!(talk.talk.draft(), "hello you");
        assert_eq!(sent(&talk.on(ENTER)), ["hello you"]);
    }

    #[test]
    fn escape_stops_listening_and_keeps_the_words() {
        let mut talk = Talk::new();
        talk.listen("", "", "");
        talk.say("hello");
        assert_eq!(
            talk.on(Event::Escape),
            [Effect::CancelSpeech, Effect::Render]
        );
        talk.say("late");
        assert_eq!(talk.talk.draft(), "hello");
    }

    #[test]
    fn copy_and_typing_do_nothing_while_listening() {
        let mut talk = Talk::answered();
        talk.listen("", "", "");
        talk.say("hello");
        assert_eq!(talk.on(Event::Copy(Selected::Nothing)), []);
        talk.write("typed");
        assert_eq!(talk.talk.draft(), "hello");
    }

    #[test]
    fn silence_leaving_and_the_shortcut_stop_listening() {
        for event in [
            Event::Speech(SpeechEvent::Idle),
            Event::Away,
            Event::Microphone(Cursor::default()),
        ] {
            let mut talk = Talk::new();
            talk.listen("", "", "");
            assert_eq!(
                talk.on(event.clone()),
                [Effect::FinishSpeech, Effect::Render]
            );
            if event != Event::Microphone(Cursor::default()) {
                talk.on(Event::Speech(SpeechEvent::Finished));
                assert_eq!(talk.on(event), []);
            }
        }
    }

    #[test]
    fn a_microphone_failure_keeps_the_words() {
        let mut talk = Talk::new();
        talk.listen("Hi", "", "");
        talk.say("there");
        talk.on(Event::Speech(SpeechEvent::Failed(failed())));
        assert_eq!(talk.talk.draft(), "Hi there");
        assert_eq!(talk.talk.voice(), Voice::Off);
    }

    #[test]
    fn being_replaced_stops_everything_and_saves() {
        let mut talk = Talk::asked();
        talk.piece("ans");
        talk.listen("", "", "");
        assert_eq!(
            talk.on(Event::Dismiss),
            [
                Effect::CancelSpeech,
                Effect::CancelSend,
                UPDATE,
                Effect::Close
            ]
        );
    }
}
