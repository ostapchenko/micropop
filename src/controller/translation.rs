//! Runs the translation in the pop-up.

use std::time::{Instant, SystemTime};

use super::audio::{Microphone, listening};
use super::inserting::Leaving;
use super::selection::Opening;
use super::{Controller, Open, Platform, Popup, Timer, Work};
use crate::config::behavior::PAUSE;
use crate::draft::Voice;
use crate::store::{Translated, TranslationEntry, epoch_ms};
use crate::text::{Message, Role};
use crate::translation::{Effect, Job, Side, Translation};
use crate::ui::translation_popup::Scene;
use crate::voice::Passage;

pub(super) use crate::translation::Event;

/// A translation in its pop-up.
pub(super) struct Desk {
    translation: Translation,
    /// Where the translation is in History.
    entry: TranslationEntry,
}

impl Desk {
    pub(super) fn voice(&self) -> Voice {
        self.translation.voice()
    }

    /// Whether nothing would be lost if it closed.
    pub(super) fn is_empty(&self) -> bool {
        self.voice() == Voice::Off && self.is_wordless()
    }

    /// Whether nothing has been said or written in it so far.
    pub(super) fn is_wordless(&self) -> bool {
        self.translation.source().trim().is_empty()
    }

    pub(super) fn text(&self, side: Side) -> &str {
        match side {
            Side::Source => self.translation.source(),
            Side::Result => self.translation.result(),
        }
    }

    /// The code of this side's language, if it is known.
    fn language(&self, side: Side) -> Option<String> {
        let code = match side {
            Side::Source => self
                .translation
                .from()
                .or_else(|| self.translation.detected()),
            Side::Result => Some(self.translation.to()),
        };
        code.map(str::to_owned)
    }

    /// The languages the owner may speak.
    pub(super) fn spoken(&self) -> Vec<String> {
        match self.translation.from() {
            Some(from) => vec![from.to_owned()],
            None => self.translation.languages().to_vec(),
        }
    }

    /// What the pop-up shows.
    pub(super) fn scene<S>(&self, microphone: &Microphone<S>) -> Scene<'_> {
        Scene {
            translation: &self.translation,
            listening: listening(self.voice(), microphone),
        }
    }
}

impl<P: Platform> Controller<P> {
    /// Opens a translation with what is selected, if wanted, or returns to the open one.
    pub(crate) fn translation_pressed(&mut self, now: Instant) {
        let wanted = self
            .settings
            .current()
            .is_some_and(|settings| settings.translation.takes_selection);
        let is_open = matches!(
            &self.open,
            Some(Open {
                work: Work::Translation(_),
                ..
            })
        );
        if wanted && !is_open {
            self.open_with_selection(Opening::Translation, now);
        } else {
            self.start_translation(None, now);
        }
    }

    /// Opens a translation of this text, or returns to the open one.
    pub(crate) fn start_translation(&mut self, text: Option<String>, now: Instant) {
        if let Some(Open {
            work: Work::Translation(_),
            leaving: Leaving::No | Leaving::WhenEnterIsUp,
            ..
        }) = &self.open
        {
            return self.platform.focus(Popup::Translation);
        }
        // Until the settings are loaded the languages are not known.
        if self.settings.current().is_none() || !self.make_room(now) {
            return;
        }
        let Some(settings) = self.settings.current() else {
            return;
        };
        let chosen = &settings.translation;
        let (from, to) = chosen.last_languages();
        let (languages, automatic) = (chosen.languages.clone(), chosen.while_typing);
        // A new text is more likely to be meant than one left behind, which stays for next time.
        let text = text.or_else(|| self.untranslated.take());
        let text = text.unwrap_or_default();
        let desk = Desk {
            translation: Translation::new(text, from, to, languages, automatic),
            entry: TranslationEntry::default(),
        };
        let session = self.next_session();
        self.open = Some(Open::new(session, Work::Translation(Box::new(desk))));
        self.render();
        self.platform.show(Popup::Translation);
        self.translate(Event::Opened, now);
    }

    /// Takes in what the owner did in the translation pop-up.
    pub(crate) fn translation_event(&mut self, event: Event, now: Instant) {
        let Some(open) = &self.open else { return };
        let wanted = match open.leaving {
            Leaving::No => true,
            // Another Enter must not insert twice.
            Leaving::WhenEnterIsUp => matches!(event, Event::Escape | Event::Copy(_)),
            Leaving::Hidden { .. } | Leaving::Typing { .. } => false,
        };
        if wanted {
            self.translate(event, now);
        }
    }

    /// Tells the open translation, if there is one.
    pub(super) fn translate(&mut self, event: Event, now: Instant) {
        let Some(desk) = self.desk() else { return };
        for effect in desk.translation.handle(event, now) {
            self.carry_out_translation(effect, now);
        }
        self.stop_outdated_reading();
        self.finish_unopened(now);
        // A copy that failed may have left the pop-up open.
        if !self.warnings.is_empty() {
            self.render();
        }
    }

    fn desk(&mut self) -> Option<&mut Desk> {
        match &mut self.open {
            Some(Open {
                work: Work::Translation(desk),
                ..
            }) => Some(desk),
            Some(_) | None => None,
        }
    }

    fn carry_out_translation(&mut self, effect: Effect, now: Instant) {
        match effect {
            Effect::Render => self.render(),
            Effect::StartSpeech => self.start_listening(now),
            Effect::FinishSpeech => self.finish_speech(),
            Effect::CancelSpeech => self.cancel_speech(),
            Effect::Wait => {
                if let Some(open) = &self.open {
                    self.platform.after(PAUSE, open.session, Timer::Pause);
                }
            }
            Effect::Send(job) => self.ask_for_translation(&job, now),
            Effect::CancelSend => self.text.cancel(),
            Effect::Remember => self.remember_languages(now),
            Effect::Listen(side) => {
                let language = self.desk().and_then(|desk| desk.language(side));
                self.listen_to(Passage::Translation(side), language);
            }
            Effect::CopyText(text) => {
                if let Err(error) = self.platform.copy(&text) {
                    self.warnings.push(format!("{error}."));
                }
            }
            Effect::Insert(text) => self.insert(text, now),
            Effect::Save {
                job,
                result,
                another,
            } => self.save_translation(job, result, another),
            Effect::Close => {
                let unsaved = self.desk().and_then(|desk| desk.translation.unsaved());
                let unsaved = unsaved.map(str::to_owned);
                if unsaved.is_some() {
                    self.untranslated = unsaved;
                }
                self.close_popup();
            }
        }
    }

    fn save_translation(&mut self, job: Job, result: String, another: bool) {
        let Some(desk) = self.desk() else { return };
        if another {
            desk.entry = TranslationEntry::default();
        }
        let entry = desk.entry.clone();
        let translated = Translated {
            created_ms: epoch_ms(SystemTime::now()),
            job,
            result,
        };
        self.platform.save_translation(&entry, translated);
        // History may be open beside the pop-up.
        self.refresh_history();
    }

    fn ask_for_translation(&mut self, job: &Job, now: Instant) {
        let session = self.next_session();
        if let Some(open) = &mut self.open {
            open.notice = None;
        }
        let chosen = self
            .settings
            .current()
            .map(|settings| &settings.translation);
        let asked = self.text.ask(
            &mut self.platform,
            session,
            self.settings.current(),
            chosen.and_then(|chosen| chosen.model.as_ref()),
            chosen.map_or_else(String::new, |chosen| chosen.instructions(job)),
            vec![Message {
                role: Role::User,
                text: job.text.clone(),
                complete: true,
            }],
        );
        self.answer_asked(asked, now);
    }

    fn remember_languages(&mut self, now: Instant) {
        let Some(desk) = self.desk() else { return };
        let from = desk.translation.from().map(str::to_owned);
        let to = desk.translation.to().to_owned();
        let effects = self.settings.remember_languages(from, to);
        self.carry_out_settings(effects);
        self.switch_language(now);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Session;
    use super::super::tests::{Call, DeskShown, Rig, typed, with_key};
    use super::*;
    use crate::draft::Cursor;
    use crate::prompting;
    use crate::secrets::ApiKey;
    use crate::settings::{OptionValues, OwnModel, Tone};
    use crate::settings_model::{Action, TranslationAction};
    use crate::speech::core::SpeechEvent;
    use crate::store::Kind;
    use crate::text::{Request, TextEvent};
    use crate::translation::Selected;
    use crate::typing::Readiness;

    const ENTER: Event = Event::Enter { repeat: false };
    const HELLO: &str = "Where is the nearest station?";

    impl Rig {
        /// An open translation without a text, and nothing recorded in the log.
        fn translating() -> Self {
            let mut rig = Self::idle();
            rig.controller.start_translation(None, rig.now);
            rig.calls();
            rig
        }

        fn desk(&mut self, event: Event) {
            self.controller.translation_event(event, self.now);
        }

        /// What was asked of the AI, with its key given.
        fn request(&mut self) -> Option<Request> {
            self.key_result(Ok(Some(ApiKey::new("chat-key"))));
            self.calls().into_iter().find_map(|call| match call {
                Call::Send(_, request) => Some(request),
                _ => None,
            })
        }

        fn write(&mut self, text: &str) {
            self.desk(Event::Edited(text.into()));
            self.pass(PAUSE);
            self.timer(Timer::Pause);
        }

        /// With a text and its translation.
        fn translated() -> Self {
            let mut rig = Self::translating();
            rig.write(HELLO);
            rig.request();
            rig.text(TextEvent::Piece("Де найближча станція?".into()));
            rig.text(TextEvent::Finished);
            rig.calls();
            rig
        }

        fn on_desk(&self) -> DeskShown {
            self.controller.platform.desk.clone().unwrap()
        }

        fn translations(&mut self) -> Vec<String> {
            let page = self
                .controller
                .platform
                .store
                .page(Some(Kind::Translation), 0)
                .unwrap();
            page.entries.into_iter().map(|entry| entry.text).collect()
        }
    }

    #[test]
    fn a_pause_sends_the_text_with_instructions_to_translate_it() {
        let mut rig = Rig::translating();
        rig.write(HELLO);
        let request = rig.request().unwrap();
        assert!(request.instructions.contains("into Spanish"));
        assert_eq!(request.messages.len(), 1);
        assert_eq!(request.messages[0].text, HELLO);
    }

    #[test]
    fn the_translation_appears_and_enter_inserts_it() {
        let mut rig = Rig::translated();
        assert_eq!(rig.on_desk().result, "Де найближча станція?");
        rig.desk(ENTER);
        rig.insert();
        assert_eq!(typed(&rig.calls()), "Де найближча станція?");
        assert!(!rig.is_open());
        assert_eq!(rig.translations().len(), 1);
    }

    #[test]
    fn every_text_translated_in_one_pop_up_is_in_history_before_it_closes() {
        let mut rig = Rig::translated();
        rig.controller.open_history(rig.now);
        rig.calls();
        rig.write("Thanks a lot");
        rig.request();
        rig.text(TextEvent::Piece("Дуже дякую".into()));
        rig.text(TextEvent::Finished);
        assert!(rig.is_open());
        assert_eq!(rig.translations().len(), 2);
        assert!(rig.calls().contains(&Call::LoadHistory(0)), "and shown");
    }

    #[test]
    fn the_selected_text_is_filled_in_and_translated() {
        let mut rig = Rig::idle();
        rig.controller.translation_pressed(rig.now);
        assert_eq!(rig.calls(), [Call::ReadSelection]);
        assert!(!rig.is_open(), "the app in front still has the keyboard");
        rig.select(Some(HELLO));
        assert_eq!(rig.on_desk().source, HELLO);
        assert_eq!(rig.request().unwrap().messages[0].text, HELLO);
    }

    #[test]
    fn without_a_selection_it_opens_empty() {
        let mut rig = Rig::idle();
        rig.controller.translation_pressed(rig.now);
        rig.select(None);
        assert!(rig.is_open());
        assert_eq!(rig.on_desk().source, "");
    }

    #[test]
    fn the_selection_is_left_alone_if_it_is_not_wanted_or_cannot_be_read() {
        let mut rig = Rig::idle();
        rig.controller
            .settings_action(Action::Translation(TranslationAction::TakeSelection(false)));
        rig.calls();
        rig.controller.translation_pressed(rig.now);
        assert!(!rig.calls().contains(&Call::ReadSelection) && rig.is_open());

        for readiness in [Readiness::SecureInput, Readiness::NeedsPermission] {
            let mut rig = Rig::idle();
            rig.controller.platform.readiness = readiness;
            rig.controller.translation_pressed(rig.now);
            assert!(!rig.calls().contains(&Call::ReadSelection) && rig.is_open());
        }
    }

    #[test]
    fn only_the_last_shortcut_pressed_opens_something() {
        let mut rig = Rig::idle();
        rig.controller.translation_pressed(rig.now);
        let first = Session(rig.controller.sessions);
        rig.controller.prompt_pressed("refine", rig.now);
        rig.controller
            .selection_read(first, Some("late".into()), rig.now);
        assert!(!rig.is_open());
        rig.select(Some("text"));
        let scene = rig.controller.platform.scene.clone().unwrap();
        assert_eq!(scene.draft, "text");
    }

    #[test]
    fn a_selection_in_a_prompt_is_not_sent_and_follows_an_unsent_text() {
        let mut rig = Rig::idle();
        rig.controller.prompt_pressed("refine", rig.now);
        rig.select(Some("one"));
        rig.on(prompting::Event::Escape);
        rig.calls();
        rig.controller.prompt_pressed("refine", rig.now);
        rig.select(Some("two"));
        let scene = rig.controller.platform.scene.clone().unwrap();
        assert_eq!(scene.draft, "one\n\ntwo");
        assert!(!scene.answering);
    }

    #[test]
    fn the_shortcut_returns_to_an_open_translation() {
        let mut listening = Rig::translating();
        listening.desk(Event::Microphone(Cursor::default()));
        for mut rig in [Rig::translated(), listening] {
            rig.calls();
            rig.controller.platform.chat_focused = false;
            rig.controller.translation_pressed(rig.now);
            assert_eq!(rig.calls(), [Call::Focus], "and nothing else happens");
        }
    }

    #[test]
    fn the_last_languages_come_back() {
        let mut rig = Rig::translating();
        rig.desk(Event::From(Some("es".into())));
        rig.desk(Event::Escape);
        rig.controller.start_translation(None, rig.now);
        let desk = rig.on_desk();
        assert_eq!((desk.from.as_deref(), &*desk.to), (Some("es"), "en"));
    }

    #[test]
    fn a_text_that_was_not_translated_comes_back_and_a_translated_one_does_not() {
        let mut rig = Rig::translating();
        rig.desk(Event::Edited("draft".into()));
        rig.desk(Event::Escape);
        assert_eq!(rig.translations(), [""; 0]);
        rig.controller.start_translation(None, rig.now);
        assert_eq!(rig.on_desk().source, "draft");

        let mut rig = Rig::translated();
        rig.desk(Event::Escape);
        rig.controller.start_translation(None, rig.now);
        assert_eq!(rig.on_desk().source, "");
    }

    #[test]
    fn a_failure_is_explained_and_the_text_stays() {
        let mut rig = Rig::translating();
        rig.write(HELLO);
        rig.key_result(Ok(None));
        let desk = rig.on_desk();
        assert_eq!(desk.source, HELLO);
        assert!(format!("{:?}", desk.notice).contains("No API key"));
        rig.desk(ENTER);
        assert!(rig.request().is_some());
        assert_eq!(rig.on_desk().notice, None);
    }

    #[test]
    fn a_translation_can_have_a_model_and_a_tone_of_its_own() {
        let mut settings = with_key();
        settings.translation.model = Some(OwnModel {
            provider: "claude".into(),
            model: Some("small".into()),
        });
        settings.translation.tone = Tone::Formal;
        let mut rig = Rig::launched();
        rig.controller.settings_loaded(Ok(settings), rig.now);
        rig.popup(crate::dictation::Event::Escape);
        rig.controller.start_translation(None, rig.now);
        rig.write(HELLO);
        let request = rig.request().unwrap();
        assert_eq!(request.model, "small");
        assert!(request.instructions.contains("formally"));

        rig.controller.prompt_pressed("question", rig.now);
        rig.select(None);
        rig.ask("question");
        let request = rig.request();
        assert!(request.is_none_or(|request| request.model != "small"));
    }

    #[test]
    fn dictating_listens_for_the_language_on_the_left() {
        let languages = |codes: &[&str]| {
            let codes = codes.iter().map(ToString::to_string).collect();
            Call::StartSpeech(OptionValues::from([("languages".into(), codes)]))
        };
        let mut rig = Rig::translating();
        rig.controller.shortcut_pressed(rig.now);
        rig.key();
        assert!(rig.calls().contains(&languages(&["en", "es"])));

        let mut rig = Rig::translating();
        rig.desk(Event::From(Some("es".into())));
        rig.desk(Event::Microphone(Cursor::default()));
        rig.key();
        assert!(rig.calls().contains(&languages(&["es"])));
        rig.started();
        rig.say("Привіт");
        rig.desk(ENTER);
        let session = Session(rig.controller.sessions);
        rig.controller
            .speech_event(session, SpeechEvent::Finished, rig.now);
        assert_eq!(rig.request().unwrap().messages[0].text, "Привіт");
    }

    #[test]
    fn each_side_is_read_in_its_language() {
        let mut rig = Rig::translated();
        rig.desk(Event::Listen(Side::Source));
        rig.desk(Event::Listen(Side::Result));
        let read: Vec<_> = rig
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::ReadAloud(_, script) => Some(script.language),
                _ => None,
            })
            .collect();
        assert_eq!(read, ["en", "es"], "found out, and chosen");
        let shown = rig.controller.platform.reading;
        assert_eq!(shown, Some(Passage::Translation(Side::Result)));
    }

    #[test]
    fn copying_closes_and_saves() {
        let mut rig = Rig::translated();
        rig.desk(Event::Copy(Selected::Nothing));
        assert!(
            rig.calls()
                .contains(&Call::Copy("Де найближча станція?".into()))
        );
        assert!(!rig.is_open());
        assert_eq!(rig.translations().len(), 1);
    }

    #[test]
    fn a_missing_model_is_named_as_the_reason() {
        let mut settings = with_key();
        settings.translation.model = Some(OwnModel {
            provider: "ollama".into(),
            model: None,
        });
        let mut rig = Rig::launched();
        rig.controller.settings_loaded(Ok(settings), rig.now);
        rig.popup(crate::dictation::Event::Escape);
        rig.controller.start_translation(None, rig.now);
        rig.write(HELLO);
        let notice = format!("{:?}", rig.on_desk().notice);
        assert!(notice.contains("No model is chosen"), "{notice}");
    }

    #[test]
    fn a_dictation_takes_the_place_of_a_translation_only_from_the_menu() {
        let mut rig = Rig::translated();
        rig.controller.start_dictation(rig.now);
        assert_eq!(rig.translations().len(), 1, "saved first");
        assert_eq!(rig.controller.platform.popup, Some(Popup::Dictation));
    }
}
