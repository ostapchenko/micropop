//! Runs the conversation in the pop-up.

use std::time::{Instant, SystemTime};

use super::audio::{Microphone, listening};
use super::inserting::Leaving;
use super::selection::Opening;
use super::{Controller, Open, Platform, Popup, Session, Work, failure_notice};
use crate::conversation::{Conversation, Effect, Event, Voice};
use crate::notice::NoticeAction;
use crate::prompts::Prompt;
use crate::services::Failure;
use crate::store::{ConversationEntry, Record, SaveKind, StoreError, epoch_ms};
use crate::text::{Message, TextEvent};
use crate::translation;
use crate::ui::conversation_popup::Scene;
use crate::voice::Passage;

/// What the AI is told about how to write. No service has a setting for this.
const FORMAT: &str = "Unless you are told above to write plain text, format your answer in \
                      Markdown where that helps, with code in fenced blocks that name the \
                      language. Do not use HTML or LaTeX.";

/// What unsent text belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum DraftKey {
    /// The next new conversation with the prompt of this ID.
    Prompt(String),
    /// The conversation started at this moment.
    Conversation(i64),
}

/// A conversation with what the app keeps about it.
pub(super) struct Talk {
    conversation: Conversation,
    entry: ConversationEntry,
    /// What is saved, apart from the messages.
    record: Record,
}

impl Talk {
    fn new(entry: ConversationEntry, record: Record, draft: String) -> Self {
        let (messages, record) = (
            record.messages,
            Record {
                messages: Vec::new(),
                ..record
            },
        );
        Self {
            conversation: Conversation::new(messages, draft),
            entry,
            record,
        }
    }

    pub(super) fn is_listening(&self) -> bool {
        self.conversation.voice() == Voice::Listening
    }

    pub(super) fn is_finishing(&self) -> bool {
        self.conversation.voice() == Voice::Finishing
    }

    /// Whether nothing would be lost if it closed.
    pub(super) fn is_empty(&self) -> bool {
        self.conversation.voice() == Voice::Off && self.has_no_words()
    }

    /// Whether nothing has been said or written in it so far.
    pub(super) fn has_no_words(&self) -> bool {
        self.conversation.messages().is_empty() && self.conversation.draft().trim().is_empty()
    }

    /// The text of the message at this place.
    pub(super) fn message(&self, place: usize) -> Option<&str> {
        let message = self.conversation.messages().get(place)?;
        Some(&message.text)
    }

    /// What the pop-up shows.
    pub(super) fn scene<S>(&self, microphone: &Microphone<S>) -> Scene<'_> {
        Scene {
            title: &self.record.title,
            conversation: &self.conversation,
            listening: listening(self.conversation.voice(), microphone),
        }
    }

    fn draft_key(&self) -> DraftKey {
        if self.conversation.messages().is_empty() {
            DraftKey::Prompt(self.record.prompt.clone())
        } else {
            DraftKey::Conversation(self.record.created_ms)
        }
    }
}

impl<P: Platform> Controller<P> {
    /// Opens a conversation with the prompt at this place of the owner's list.
    pub(crate) fn start_listed_conversation(&mut self, place: usize, now: Instant) {
        let prompts = self.settings.current().map(|settings| &settings.prompts);
        if let Some(prompt) = prompts.and_then(|prompts| prompts.get(place)).cloned() {
            self.start_conversation(&prompt, None, now);
        }
    }

    /// Opens a conversation with the prompt of this ID, and with what is selected, if wanted.
    pub(crate) fn prompt_pressed(&mut self, id: &str, now: Instant) {
        let wanted = self
            .settings
            .current()
            .is_some_and(|settings| settings.conversation_takes_selection);
        if wanted && !self.talks_about(id) {
            self.open_with_selection(Opening::Conversation(id.into()), now);
        } else {
            self.converse_about(id, None, now);
        }
    }

    /// Whether a conversation with the prompt of this ID is open.
    fn talks_about(&self, id: &str) -> bool {
        matches!(
            &self.open,
            Some(Open { work: Work::Conversation(talk), .. }) if talk.record.prompt == id
        )
    }

    /// Opens a conversation with the prompt of this ID and this text in its box.
    pub(super) fn converse_about(&mut self, id: &str, text: Option<String>, now: Instant) {
        let prompts = self.settings.current().map(|settings| &settings.prompts);
        let prompt = prompts.and_then(|prompts| prompts.iter().find(|prompt| prompt.id == id));
        if let Some(prompt) = prompt.cloned() {
            self.start_conversation(&prompt, text, now);
        }
    }

    /// Opens a new conversation, or returns to the open one with the same prompt.
    fn start_conversation(&mut self, prompt: &Prompt, text: Option<String>, now: Instant) {
        if let Some(Open {
            work: Work::Conversation(talk),
            leaving: Leaving::No | Leaving::WhenEnterIsUp,
            ..
        }) = &self.open
            && talk.record.prompt == prompt.id
        {
            return self.platform.focus(Popup::Conversation);
        }
        if self.make_room(now) {
            let started = epoch_ms(SystemTime::now());
            let record = Record {
                created_ms: started,
                active_ms: started,
                prompt: prompt.id.clone(),
                title: prompt.title().to_owned(),
                instructions: prompt.instructions.clone(),
                messages: Vec::new(),
            };
            self.open_conversation(ConversationEntry::default(), record, text);
        }
    }

    /// Goes on with a conversation from History.
    pub(crate) fn conversation_loaded(
        &mut self,
        id: i64,
        loaded: Result<Option<Record>, StoreError>,
        now: Instant,
    ) {
        let record = match loaded {
            Ok(Some(record)) => record,
            // Deleted meanwhile, which the refreshed list shows.
            Ok(None) => return self.refresh_history(),
            Err(error) => {
                return self
                    .report_history(&format!("The conversation could not be read: {error}"));
            }
        };
        if let Some(Open {
            work: Work::Conversation(talk),
            leaving: Leaving::No | Leaving::WhenEnterIsUp,
            ..
        }) = &self.open
            && talk.record.created_ms == record.created_ms
        {
            return self.platform.focus(Popup::Conversation);
        }
        if self.make_room(now) {
            self.open_conversation(ConversationEntry::saved(id), record, None);
        }
    }

    /// Closes the open pop-up for a conversation. Returns whether that was possible: a live
    /// dictation is brought forward instead, and typing goes on undisturbed.
    pub(super) fn make_room(&mut self, now: Instant) -> bool {
        let Some(open) = &self.open else { return true };
        if let Leaving::Hidden { .. } | Leaving::Typing { .. } = open.leaving {
            return false;
        }
        match &open.work {
            Work::Dictation { dictation, .. } if dictation.is_live() => {
                self.platform.focus(Popup::Dictation);
                return false;
            }
            Work::Dictation { .. } => self.popup_event(crate::dictation::Event::Escape, now),
            Work::Conversation(_) | Work::Translation(_) => self.dismiss(now),
        }
        self.open.is_none()
    }

    fn open_conversation(
        &mut self,
        entry: ConversationEntry,
        record: Record,
        text: Option<String>,
    ) {
        let mut talk = Talk::new(entry, record, String::new());
        let draft = self.drafts.remove(&talk.draft_key());
        // The text comes after what was left unsent.
        let parts: Vec<String> = draft.into_iter().chain(text).collect();
        if !parts.is_empty() {
            let draft = parts.join("\n\n");
            let messages = talk.conversation.messages().to_vec();
            talk.conversation = Conversation::new(messages, draft);
        }
        let session = self.next_session();
        self.open = Some(Open::new(session, Work::Conversation(Box::new(talk))));
        self.render();
        self.platform.show(Popup::Conversation);
    }

    /// Saves and closes an open conversation or translation.
    pub(super) fn dismiss(&mut self, now: Instant) {
        self.converse(Event::Dismiss, now);
        self.translate(translation::Event::Dismiss, now);
    }

    /// Whether the dictation shortcut is for the open conversation or translation: while it has
    /// the keyboard, or has the microphone on.
    pub(super) fn toggles_microphone(&mut self) -> bool {
        match &self.open {
            Some(Open {
                work: work @ (Work::Conversation(_) | Work::Translation(_)),
                leaving: Leaving::No,
                ..
            }) => work.is_live() || self.platform.has_keyboard(work.popup()),
            Some(_) | None => false,
        }
    }

    pub(super) fn toggle_microphone(&mut self, now: Instant) {
        let Some(open) = &self.open else { return };
        let cursor = self.platform.cursor(open.work.popup());
        self.converse(Event::Microphone(cursor.clone()), now);
        self.translate(translation::Event::Microphone(cursor), now);
    }

    /// Takes in what the owner did in the conversation pop-up.
    pub(crate) fn conversation_event(&mut self, event: Event, now: Instant) {
        let Some(open) = &self.open else { return };
        let wanted = match open.leaving {
            Leaving::No => true,
            // Another Enter must not insert twice.
            Leaving::WhenEnterIsUp => !matches!(event, Event::Enter { .. } | Event::Retry),
            Leaving::Hidden { .. } | Leaving::Typing { .. } => false,
        };
        if wanted {
            self.converse(event, now);
        }
    }

    /// Tells the open conversation, if there is one.
    pub(super) fn converse(&mut self, event: Event, now: Instant) {
        let Some(talk) = self.talk() else { return };
        for effect in talk.conversation.handle(event, now) {
            self.carry_out_talk(effect, now);
        }
        self.stop_outdated_reading();
        self.finish_unopened(now);
        // A copy that failed may have left the pop-up open.
        if !self.warnings.is_empty() {
            self.render();
        }
    }

    fn talk(&mut self) -> Option<&mut Talk> {
        match &mut self.open {
            Some(Open {
                work: Work::Conversation(talk),
                ..
            }) => Some(talk),
            Some(_) | None => None,
        }
    }

    fn carry_out_talk(&mut self, effect: Effect, now: Instant) {
        match effect {
            Effect::Render => self.render(),
            Effect::StartSpeech => self.start_listening(now),
            Effect::FinishSpeech => self.finish_speech(),
            Effect::CancelSpeech => self.cancel_speech(),
            Effect::Send(messages) => self.ask(messages, now),
            Effect::CancelSend => {
                self.text.cancel();
            }
            Effect::Save(kind) => self.save_talk(kind),
            Effect::CopyText(text) => {
                if let Err(error) = self.platform.copy(&text) {
                    self.warnings.push(format!("{error}."));
                }
            }
            Effect::Listen(place) => self.listen_to(Passage::Message(place), None),
            Effect::Insert(text) => self.insert(text, now),
            Effect::Close => {
                if let Some(talk) = self.talk() {
                    let (key, draft) = (talk.draft_key(), talk.conversation.draft().to_owned());
                    if !draft.trim().is_empty() {
                        self.drafts.insert(key, draft);
                    }
                }
                self.close_popup();
            }
        }
    }

    fn save_talk(&mut self, kind: SaveKind) {
        // Not through `talk`, as the platform is needed at the same time.
        let Some(Open {
            work: Work::Conversation(talk),
            ..
        }) = &mut self.open
        else {
            return;
        };
        if kind == SaveKind::Sent {
            talk.record.active_ms = epoch_ms(SystemTime::now());
        }
        let record = Record {
            messages: talk.conversation.messages().to_vec(),
            ..talk.record.clone()
        };
        self.platform.save_conversation(&talk.entry, record, kind);
    }

    /// Takes in what a service reports about an answer.
    pub(crate) fn text_event(&mut self, session: Session, event: TextEvent, now: Instant) {
        if !self.text.is_coming(session) {
            return;
        }
        if let Some(talk) = self.talk() {
            talk.record.active_ms = epoch_ms(SystemTime::now());
        }
        match event {
            TextEvent::Failed(failure) => self.answer_failed(&failure, now),
            TextEvent::Finished => {
                self.text.cancel();
                self.pass_on_text(TextEvent::Finished, now);
            }
            TextEvent::Piece(_) => self.pass_on_text(event, now),
        }
    }

    /// Hands what was written to the work the pop-up is open for.
    fn pass_on_text(&mut self, event: TextEvent, now: Instant) {
        self.converse(Event::Text(event.clone()), now);
        self.translate(translation::Event::Text(event), now);
    }

    fn ask(&mut self, messages: Vec<Message>, now: Instant) {
        let session = self.next_session();
        let Some(open) = &mut self.open else { return };
        let Work::Conversation(talk) = &open.work else {
            return;
        };
        open.notice = None;
        let asked = self.text.ask(
            &mut self.platform,
            session,
            self.settings.current(),
            self.settings
                .current()
                .and_then(|settings| settings.conversation_model.as_ref()),
            format!("{}\n\n{FORMAT}", talk.record.instructions)
                .trim_start()
                .to_owned(),
            messages,
        );
        self.answer_asked(asked, now);
    }

    /// Takes in whether an answer could be asked for.
    pub(super) fn answer_asked(&mut self, asked: Result<(), Failure>, now: Instant) {
        if let Err(failure) = asked {
            self.answer_failed(&failure, now);
        }
    }

    fn answer_failed(&mut self, failure: &Failure, now: Instant) {
        self.text.cancel();
        if let Some(open) = &mut self.open {
            open.notice = Some(failure_notice(failure, NoticeAction::OpenTextSettings));
        }
        self.pass_on_text(TextEvent::Failed(failure.clone()), now);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Call, Rig, SceneShown, typed};
    use super::super::*;
    use super::*;
    use crate::clipboard::CopyError;

    use crate::controller::Timer;
    use crate::controller::history::PURGE_INTERVAL;

    use crate::controller::inserting::SWITCH_LIMIT;

    use crate::conversation::Cursor;
    use crate::conversation::{Event, Selected};
    use crate::dictation::Status;
    use crate::history_model::Action;

    use crate::notice::Notice;
    use crate::secrets::ApiKey;

    use crate::services::FailureKind;

    use crate::settings_model::GeneralAction;

    use crate::settings_model::{Action as SettingsAction, TextAction};

    use crate::speech::core::SpeechEvent;

    use crate::store::EntryId;
    use crate::text::Request;
    use crate::text::Role;

    use crate::ui::conversation_popup::Listening;

    use std::time::Duration;

    const ENTER: Event = Event::Enter {
        repeat: false,
        in_answer: false,
    };
    const ANSWER_KEY: &str = "chat-key";

    impl Rig {
        /// Presses the shortcut of this prompt, with nothing selected.
        pub(in crate::controller) fn press(&mut self, id: &str) {
            self.controller.prompt_pressed(id, self.now);
            self.select(None);
        }

        /// Answers what is selected.
        pub(in crate::controller) fn select(&mut self, text: Option<&str>) {
            let session = Session(self.controller.sessions);
            let text = text.map(str::to_owned);
            self.controller.selection_read(session, text, self.now);
        }

        /// An open conversation with this prompt, and nothing recorded in the log.
        pub(in crate::controller) fn talking(id: &str) -> Self {
            let mut rig = Self::idle();
            rig.press(id);
            rig.calls();
            rig
        }

        /// A conversation whose question has been answered.
        pub(in crate::controller) fn answered() -> Self {
            let mut rig = Self::talking("refine");
            rig.ask("question");
            rig.text(TextEvent::Piece("answer\nin two lines".into()));
            rig.text(TextEvent::Finished);
            rig.calls();
            rig
        }

        pub(in crate::controller) fn on(&mut self, event: Event) {
            self.controller.conversation_event(event, self.now);
        }

        /// Types and sends this.
        pub(in crate::controller) fn ask(&mut self, text: &str) {
            self.on(Event::DraftEdited(text.into()));
            self.on(ENTER);
            self.chat_key();
        }

        fn chat_key(&mut self) {
            self.key_result(Ok(Some(ApiKey::new(ANSWER_KEY))));
        }

        pub(in crate::controller) fn text(&mut self, event: TextEvent) {
            let session = self.answer_session();
            self.controller.text_event(session, event, self.now);
        }

        /// The answer on its way.
        fn answer_session(&mut self) -> Session {
            self.controller.text.session().unwrap_or(Session(0))
        }

        fn scene(&self) -> SceneShown {
            self.controller.platform.scene.clone().unwrap()
        }

        fn press_shortcut(&mut self) {
            self.controller.shortcut_pressed(self.now);
        }

        fn say_to_chat(&mut self, event: SpeechEvent) {
            let session = self.controller.open.as_ref().unwrap().recording.session;
            self.controller.speech_event(session, event, self.now);
        }

        fn saved(&self) -> Vec<(i64, String)> {
            let page = self.controller.platform.store.conversations(0).unwrap();
            let entries = page.entries.into_iter();
            entries
                .filter_map(|entry| match entry.id {
                    EntryId::Conversation(id) => Some((id, entry.text)),
                    EntryId::Dictation(_) | EntryId::Translation(_) => None,
                })
                .collect()
        }
    }

    fn requests(calls: &[Call]) -> Vec<(ApiKey, Request)> {
        calls
            .iter()
            .filter_map(|call| match call {
                Call::Send(key, request) => Some((key.clone(), request.clone())),
                _ => None,
            })
            .collect()
    }

    fn failure(kind: FailureKind) -> Failure {
        Failure {
            kind,
            message: "It broke.".into(),
        }
    }

    fn action(notice: Option<&Notice>) -> Option<NoticeAction> {
        match notice {
            Some(Notice::Error { action, .. }) => *action,
            _ => None,
        }
    }

    // Opening

    #[test]
    fn a_prompt_s_shortcut_opens_an_empty_conversation() {
        let mut rig = Rig::idle();
        rig.press("question");
        assert_eq!(rig.calls(), [Call::ReadSelection, Call::Render, Call::Show]);
        assert_eq!(rig.controller.platform.popup, Some(Popup::Conversation));
        let scene = rig.scene();
        assert_eq!(scene.title, "Quick question");
        assert_eq!(scene.messages, []);
    }

    #[test]
    fn a_prompt_s_shortcut_only_brings_its_conversation_back_from_behind_another_app() {
        let mut asked = Rig::talking("refine");
        asked.ask("question");
        let mut listening = Rig::talking("refine");
        listening.on(Event::Microphone(Cursor::default()));
        for mut rig in [Rig::talking("refine"), Rig::answered(), asked, listening] {
            rig.calls();
            rig.controller.platform.chat_focused = false;
            rig.controller.prompt_pressed("refine", rig.now);
            assert_eq!(rig.calls(), [Call::Focus]);
        }
    }

    #[test]
    fn the_same_prompt_again_returns_to_the_conversation() {
        let mut rig = Rig::answered();
        rig.press("refine");
        assert_eq!(rig.calls(), [Call::Focus]);
        assert_eq!(rig.scene().messages.len(), 2);
    }

    #[test]
    fn another_prompt_saves_and_replaces_the_conversation() {
        let mut rig = Rig::talking("refine");
        rig.ask("question");
        rig.text(TextEvent::Piece("half".into()));
        let old = rig.answer_session();

        rig.controller.start_listed_conversation(1, rig.now);

        assert!(rig.controller.platform.sent[0].try_recv().is_err());
        assert_eq!(rig.scene().title, "Quick question");
        let late = TextEvent::Piece("late".into());
        rig.controller.text_event(old, late, rig.now);
        assert_eq!(rig.scene().messages, []);
        assert_eq!(rig.saved()[0].1, "You: question\n\nAI (incomplete): half");
    }

    #[test]
    fn a_listening_dictation_is_brought_forward_instead() {
        let mut rig = Rig::listening();
        rig.press("refine");
        assert_eq!(rig.calls(), [Call::ReadSelection, Call::Focus]);
        assert_eq!(rig.controller.platform.popup, Some(Popup::Dictation));
    }

    #[test]
    fn a_finished_dictation_makes_room() {
        let mut rig = Rig::finished("words");
        rig.press("refine");
        assert_eq!(rig.scene().title, "Refine message");
        assert_eq!(rig.controller.platform.popup, Some(Popup::Conversation));
    }

    #[test]
    fn unsent_text_is_there_the_next_time_that_prompt_opens() {
        let mut rig = Rig::talking("refine");
        rig.on(Event::DraftEdited("unsent".into()));
        rig.on(Event::Escape);
        assert!(!rig.is_open());

        rig.press("question");
        assert_eq!(rig.scene().draft, "");
        rig.press("refine");
        assert_eq!(rig.scene().draft, "unsent");

        rig.ask("sent");
        rig.on(Event::Dismiss);
        rig.press("refine");
        assert_eq!(rig.scene().draft, "", "sent text does not come back");
    }

    // Answers

    #[test]
    fn enter_sends_the_instructions_and_the_conversation_with_the_saved_key() {
        let mut rig = Rig::talking("refine");
        rig.on(Event::DraftEdited("question".into()));
        rig.on(ENTER);
        assert!(rig.calls().contains(&Call::ReadKey("chat.claude".into())));
        assert_eq!(rig.saved().len(), 1, "saved before it is sent");

        rig.chat_key();

        let sent = requests(&rig.calls());
        let [(key, request)] = &sent[..] else {
            panic!("expected one request");
        };
        assert_eq!(key.as_str(), ANSWER_KEY);
        assert_eq!(request.model, "claude-opus-5-6");
        assert!(request.instructions.starts_with("Improve the clarity"));
        assert!(request.instructions.ends_with(FORMAT));
        assert_eq!(request.messages.len(), 1);
        assert!(rig.scene().answering);
    }

    #[test]
    fn an_answer_arrives_piece_by_piece_and_is_saved() {
        let mut rig = Rig::talking("refine");
        rig.ask("question");
        rig.text(TextEvent::Piece("an".into()));
        rig.text(TextEvent::Piece("swer".into()));
        rig.text(TextEvent::Finished);
        let answer = (Role::Assistant, "answer".to_owned(), true);
        assert_eq!(rig.scene().messages[1], answer);
        assert!(!rig.scene().answering);
        assert_eq!(rig.saved()[0].1, "You: question\n\nAI: answer");
    }

    #[test]
    fn a_missing_key_offers_settings_and_another_try() {
        let mut rig = Rig::talking("refine");
        rig.on(Event::DraftEdited("question".into()));
        rig.on(ENTER);
        rig.key_result(Ok(None));
        let scene = rig.scene();
        assert_eq!(
            action(scene.notice.as_ref()),
            Some(NoticeAction::OpenTextSettings)
        );
        assert_eq!(scene.messages.len(), 1);
        rig.calls();

        rig.on(Event::Retry);
        rig.chat_key();

        assert_eq!(requests(&rig.calls()).len(), 1);
        assert_eq!(rig.scene().notice, None);
    }

    #[test]
    fn a_service_without_a_model_says_so_and_sends_nothing() {
        let mut rig = Rig::talking("refine");
        let choose = SettingsAction::Text(TextAction::Choose("ollama"));
        rig.controller.settings_action(choose);
        rig.calls();

        rig.ask("question");

        assert_eq!(requests(&rig.calls()), []);
        let notice = rig.scene().notice;
        assert!(format!("{notice:?}").contains("No model is chosen for Ollama"));

        // Put right in Settings, the same conversation goes on, without a key.
        let model = SettingsAction::Text(TextAction::SetModel("gemma4".into()));
        rig.controller.settings_action(model);
        rig.calls();
        rig.on(Event::Retry);
        let calls = rig.calls();
        assert!(!calls.iter().any(|call| matches!(call, Call::ReadKey(_))));
        assert_eq!(requests(&calls)[0].1.model, "gemma4");
    }

    #[test]
    fn a_failed_answer_is_explained_and_not_sent_again() {
        let mut rig = Rig::talking("refine");
        rig.ask("question");
        rig.calls();
        rig.text(TextEvent::Failed(failure(FailureKind::Connection)));
        assert!(rig.scene().notice.is_some());
        assert_eq!(requests(&rig.calls()), []);
    }

    #[test]
    fn escape_cancels_the_request_and_late_events_change_nothing() {
        let mut rig = Rig::talking("refine");
        rig.ask("question");
        rig.text(TextEvent::Piece("an".into()));
        let session = rig.answer_session();

        rig.on(Event::Escape);

        // Closed, as its handle is gone.
        assert!(matches!(
            rig.controller.platform.sent[0].try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        let late = TextEvent::Failed(failure(FailureKind::Connection));
        rig.controller.text_event(session, late, rig.now);
        assert_eq!(rig.scene().notice, None);
        assert!(rig.is_open());
    }

    #[test]
    fn a_key_that_arrives_after_escape_sends_nothing() {
        let mut rig = Rig::talking("refine");
        rig.on(Event::DraftEdited("question".into()));
        rig.on(ENTER);
        let session = rig.answer_session();
        rig.on(Event::Escape);
        rig.calls();
        let key = Ok(Some(ApiKey::new(ANSWER_KEY)));
        rig.controller.key_read(session, key, rig.now);
        assert_eq!(rig.calls(), []);
    }

    // Insert and copy

    #[test]
    fn enter_types_the_answer_on_one_line_and_closes() {
        let mut rig = Rig::answered();
        rig.on(ENTER);
        rig.insert();
        assert_eq!(typed(&rig.calls()), "answer in two lines");
        assert!(!rig.is_open());
    }

    #[test]
    fn an_edited_answer_is_what_is_inserted_and_saved() {
        let mut rig = Rig::answered();
        rig.on(Event::AnswerEdited("better".into()));
        rig.on(ENTER);
        rig.insert();
        assert_eq!(typed(&rig.calls()), "better");
        assert_eq!(rig.saved()[0].1, "You: question\n\nAI: better");
    }

    #[test]
    fn an_insert_that_fails_brings_the_conversation_back() {
        let mut rig = Rig::answered();
        rig.on(ENTER);
        rig.controller.platform.active = true;
        rig.pass(SWITCH_LIMIT);
        rig.timer(Timer::Insert);
        assert!(rig.calls().contains(&Call::BringBack));
        assert_eq!(rig.controller.platform.popup, Some(Popup::Conversation));
        assert_eq!(rig.scene().messages.len(), 2);
        assert!(rig.scene().notice.is_some());
    }

    #[test]
    fn copying_from_the_text_box_stays_open_and_says_if_it_failed() {
        let mut rig = Rig::answered();
        rig.controller.platform.copy_result = Err(CopyError);
        rig.on(Event::Copy(Selected::Draft("part".into())));
        assert!(rig.is_open());
        assert!(rig.scene().notice.is_some());

        rig.controller.platform.copy_result = Ok(());
        rig.on(Event::Copy(Selected::Nothing));
        assert!(!rig.is_open());
    }

    // Microphone

    #[test]
    fn the_dictation_shortcut_is_the_microphone_button_of_a_focused_conversation() {
        let mut rig = Rig::talking("refine");
        rig.controller.platform.cursor.before = "Hi".into();
        rig.press_shortcut();
        assert_eq!(rig.scene().listening, Listening::Starting);
        rig.key();
        rig.started();
        assert_eq!(rig.scene().listening, Listening::On);
        rig.say_to_chat(SpeechEvent::Text("there".into()));
        assert_eq!(rig.scene().draft, "Hi there");

        // Also from another app, as the microphone is on.
        rig.controller.platform.chat_focused = false;
        rig.calls();
        rig.press_shortcut();
        assert!(rig.calls().contains(&Call::FinishSpeech));
        rig.say_to_chat(SpeechEvent::Finished);
        assert_eq!(rig.scene().listening, Listening::Off);
        assert_eq!(rig.scene().draft, "Hi there");
        assert!(rig.is_open());
    }

    #[test]
    fn dictating_into_another_app_closes_the_conversation_and_keeps_its_text() {
        let mut rig = Rig::answered();
        rig.on(Event::DraftEdited("unsent".into()));
        rig.controller.platform.chat_focused = false;
        rig.press_shortcut();
        assert_eq!(rig.controller.platform.popup, Some(Popup::Dictation));

        rig.popup(crate::dictation::Event::Escape);
        let id = rig.saved()[0].0;
        let record = rig.controller.platform.store.conversation(id);
        rig.controller.conversation_loaded(id, record, rig.now);
        assert_eq!(rig.scene().draft, "unsent");
        assert_eq!(rig.scene().messages.len(), 2);
    }

    #[test]
    fn a_microphone_failure_leaves_the_text_and_offers_the_dictation_settings() {
        let mut rig = Rig::talking("refine");
        rig.controller.platform.cursor.before = "typed".into();
        rig.press_shortcut();
        rig.key_result(Ok(None));
        let scene = rig.scene();
        assert_eq!(scene.draft, "typed");
        assert_eq!(scene.listening, Listening::Off);
        assert_eq!(
            action(scene.notice.as_ref()),
            Some(NoticeAction::OpenAudioSettings)
        );
    }

    #[test]
    fn stopping_before_the_microphone_is_on_ends_listening() {
        let mut rig = Rig::talking("refine");
        rig.press_shortcut();
        rig.on(ENTER);
        assert_eq!(rig.scene().listening, Listening::Off);
        rig.calls();
        rig.key();
        assert_eq!(rig.calls(), [], "a late key starts nothing");
    }

    #[test]
    fn locking_the_mac_stops_the_microphone_and_keeps_the_conversation() {
        let mut rig = Rig::talking("refine");
        rig.press_shortcut();
        rig.key();
        rig.started();
        rig.calls();
        rig.controller.away(rig.now);
        assert!(rig.calls().contains(&Call::FinishSpeech));
        assert!(rig.is_open());
    }

    #[test]
    fn a_second_recording_ignores_the_timers_of_the_first() {
        let mut rig = Rig::talking("refine");
        rig.press_shortcut();
        let first = rig.controller.open.as_ref().unwrap().recording.session;
        rig.on(Event::Escape);
        rig.press_shortcut();
        rig.calls();
        rig.controller.timer(first, Timer::Tick, rig.now);
        assert_eq!(rig.calls(), []);
    }

    // History and quitting

    #[test]
    fn quitting_saves_what_there_is_of_an_answer() {
        let mut rig = Rig::talking("refine");
        rig.ask("question");
        rig.text(TextEvent::Piece("a".into()));
        rig.text(TextEvent::Piece("b".into()));
        rig.controller.quit(rig.now);
        assert_eq!(rig.saved()[0].1, "You: question\n\nAI (incomplete): ab");
        assert_eq!(rig.calls().last(), Some(&Call::Flush));
    }

    #[test]
    fn a_conversation_from_history_goes_on_where_it_was() {
        let mut rig = Rig::answered();
        rig.on(Event::Escape);
        let id = rig.saved()[0].0;
        let record = || Rig::answered().controller.platform.store.conversation(1);

        rig.controller.conversation_loaded(id, record(), rig.now);
        rig.ask("more");

        let (_, request) = requests(&rig.calls()).remove(0);
        assert_eq!(request.messages.len(), 3);
        assert_eq!(rig.saved().len(), 1, "the same entry");
    }

    #[test]
    fn opening_from_history_asks_only_for_what_is_on_screen() {
        let mut rig = Rig::answered();
        rig.on(Event::Escape);
        rig.controller.open_history(rig.now);
        rig.calls();
        rig.controller
            .history_action(Action::Open(EntryId::Conversation(1)));
        rig.controller
            .history_action(Action::Delete(EntryId::Conversation(1)));
        assert_eq!(rig.saved().len(), 1, "nothing is listed yet");
        assert!(!rig.calls().contains(&Call::LoadConversation(1)));
    }

    #[test]
    fn old_history_is_deleted_every_hour_only_if_a_time_is_set() {
        let mut rig = Rig::answered();
        rig.on(Event::Escape);
        let day = Duration::from_hours(24);
        let old = epoch_ms(SystemTime::now() - 7 * day - Duration::from_mins(1));
        let store = &mut rig.controller.platform.store;
        let mut record = store.conversation(1).unwrap().unwrap();
        record.active_ms = old;
        ConversationEntry::default()
            .save(store, &record, SaveKind::Sent)
            .unwrap();
        let dictation = store.create_dictation(old, "old").unwrap();
        store
            .update_dictation(dictation, "old", Status::Completed)
            .unwrap();
        let entries = |rig: &Rig| {
            let store = &rig.controller.platform.store;
            store.everything(0).unwrap().entries.len()
        };

        rig.controller.timer(Session(0), Timer::Purge, rig.now);
        assert_eq!(entries(&rig), 3, "forever");

        let general = |action| SettingsAction::General(action);
        rig.controller
            .settings_action(general(GeneralAction::Keep(Some(7))));
        assert_eq!(entries(&rig), 3, "only asked so far");
        rig.controller
            .settings_action(general(GeneralAction::ConfirmKeep));
        assert_eq!(entries(&rig), 1, "at once");

        let store = &mut rig.controller.platform.store;
        ConversationEntry::default()
            .save(store, &record, SaveKind::Sent)
            .unwrap();
        rig.controller.timer(Session(0), Timer::Purge, rig.now);
        assert_eq!(entries(&rig), 1);
        assert_eq!(
            rig.calls().last(),
            Some(&Call::After(PURGE_INTERVAL, Timer::Purge))
        );
    }

    #[test]
    fn opening_settings_closes_only_an_empty_conversation() {
        let mut rig = Rig::talking("refine");
        rig.controller.open_settings(rig.now);
        assert!(!rig.is_open());

        let mut rig = Rig::answered();
        rig.controller
            .open_settings_at(crate::settings_model::Pane::Text, rig.now);
        assert!(rig.is_open());
    }

    #[test]
    fn opening_settings_turns_the_microphone_of_a_conversation_off() {
        for words in [false, true] {
            let mut rig = if words {
                Rig::answered()
            } else {
                Rig::talking("refine")
            };
            rig.on(Event::Microphone(Cursor::default()));
            let session = rig.controller.open.as_ref().unwrap().recording.session;
            rig.controller
                .key_read(session, Ok(Some(ApiKey::new("secret-key"))), rig.now);
            assert!(rig.controller.open.as_ref().unwrap().work.is_live());
            rig.controller.open_settings(rig.now);
            let open = rig.controller.open.as_ref();
            assert!(!open.is_some_and(|open| open.work.is_listening()));
            assert_eq!(open.is_some(), words, "nothing said, nothing to keep");
        }
    }

    #[test]
    fn the_menu_follows_the_prompts() {
        let mut rig = Rig::idle();
        let names = ["Refine message", "Quick question"];
        assert_eq!(rig.controller.platform.menu, names);
        let add = crate::settings_model::PromptAction::Add;
        rig.controller.settings_action(SettingsAction::Prompt(add));
        assert_eq!(rig.controller.platform.menu.len(), 3);
    }
}
