//! Reads a text aloud with the chosen provider, for whatever feature has it.

use std::sync::Arc;

use crate::languages::detect;
use crate::markdown::plain;
use crate::notice::NoticeAction;
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Failure, FailureKind};
use crate::settings::voice_account;
use crate::voice::{Passage, Reading, Script, VoiceService};

use super::{Controller, Platform, Session, Work, failure_notice};

/// What a text is taken to be in if that cannot be found out, as with numbers.
const FALLBACK: &str = "en";

/// How far reading has come.
enum Progress {
    /// Waiting for the key.
    WaitsForKey {
        service: Arc<dyn VoiceService>,
        language: String,
    },
    /// The voice speaks, or is about to.
    Reading { _voice: Reading },
}

/// A text that is being read aloud.
struct Spoken {
    session: Session,
    passage: Passage,
    /// The text as it was, to notice a change.
    text: String,
    /// What is said.
    words: String,
    progress: Progress,
}

/// The one voice, from the choice of the provider to the last word.
pub(super) struct VoiceFlow {
    services: Vec<Arc<dyn VoiceService>>,
    spoken: Option<Spoken>,
}

impl VoiceFlow {
    pub(super) fn new(services: Vec<Arc<dyn VoiceService>>) -> Self {
        Self {
            services,
            spoken: None,
        }
    }

    /// The chosen provider if it speaks this language, or else one that does and needs no key.
    fn service(&self, chosen: &str, language: &str) -> Option<&Arc<dyn VoiceService>> {
        let chosen = self.services.iter().find(|known| known.id() == chosen);
        let free = self.services.iter().filter(|one| one.account().is_none());
        chosen
            .into_iter()
            .chain(free)
            .find(|service| service.speaks(language))
    }

    /// Whether the key read for this session is for reading aloud.
    pub(super) fn awaits_key(&self, session: Session) -> bool {
        self.spoken.as_ref().is_some_and(|spoken| {
            spoken.session == session && matches!(spoken.progress, Progress::WaitsForKey { .. })
        })
    }
}

impl<P: Platform> Controller<P> {
    /// Reads a text of the open pop-up aloud, or stops if it is being read. Without a language
    /// it is found out.
    pub(super) fn listen_to(&mut self, passage: Passage, language: Option<String>) {
        let before = self.voice.spoken.as_ref().map(|spoken| spoken.passage);
        self.stop_reading();
        if before == Some(passage) {
            return;
        }
        let Some(text) = self.passage(passage).map(str::to_owned) else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        // Nobody wants to hear the marks of Markdown.
        let words = match passage {
            Passage::Message(_) => plain(&text),
            Passage::Dictation | Passage::Translation(_) => text.clone(),
        };
        let language = language
            .or_else(|| detect(&words))
            .unwrap_or_else(|| FALLBACK.into());
        let chosen = self.settings.current().map(|settings| &*settings.voice);
        let Some(service) = self.voice.service(chosen.unwrap_or_default(), &language) else {
            return self.reading_failed(&no_voice());
        };
        let (service, account) = (Arc::clone(service), service.account());
        let session = self.next_session();
        if let Some(open) = &mut self.open {
            open.notice = None;
        }
        self.voice.spoken = Some(Spoken {
            session,
            passage,
            text,
            words,
            progress: Progress::WaitsForKey { service, language },
        });
        self.platform.show_reading(Some(passage));
        match account {
            Some(account) => self.platform.read_key(session, account),
            None => self.voice_key_read(Ok(Some(ApiKey::new("")))),
        }
        self.render();
    }

    /// Starts the voice that waits for this key.
    pub(super) fn voice_key_read(&mut self, key: Result<Option<ApiKey>, SecretError>) {
        let Some(spoken) = &mut self.voice.spoken else {
            return;
        };
        let Progress::WaitsForKey { service, language } = &spoken.progress else {
            return;
        };
        let message = match key {
            Ok(Some(key)) => {
                let account = voice_account(service.id());
                let options = self.settings.current();
                let options = options.and_then(|settings| settings.options.get(&account));
                let script = Script {
                    text: spoken.words.clone(),
                    language: language.clone(),
                    options: options.cloned().unwrap_or_default(),
                };
                let service = Arc::clone(service);
                let voice = self
                    .platform
                    .read_aloud(spoken.session, service, key, script);
                spoken.progress = Progress::Reading { _voice: voice };
                return;
            }
            Ok(None) => format!("No API key is saved for {}.", service.name()),
            Err(error) => format!("{error}."),
        };
        self.reading_failed(&Failure {
            kind: FailureKind::NoKey,
            message,
        });
    }

    /// Takes in that a voice has come to its end.
    pub(crate) fn read_aloud(&mut self, session: Session, ended: Result<(), Failure>) {
        let spoken = self.voice.spoken.as_ref();
        if spoken.is_none_or(|spoken| spoken.session != session) {
            return;
        }
        match ended {
            Ok(()) => self.stop_reading(),
            Err(failure) => self.reading_failed(&failure),
        }
    }

    pub(super) fn stop_reading(&mut self) {
        if self.voice.spoken.take().is_some() {
            self.platform.show_reading(None);
        }
    }

    /// Stops the voice if its text has changed or is gone.
    pub(super) fn stop_outdated_reading(&mut self) {
        if let Some(spoken) = &self.voice.spoken
            && self.passage(spoken.passage) != Some(&spoken.text)
        {
            self.stop_reading();
        }
    }

    fn reading_failed(&mut self, failure: &Failure) {
        self.stop_reading();
        if let Some(open) = &mut self.open {
            open.notice = Some(failure_notice(failure, NoticeAction::OpenAudioSettings));
        }
        self.render();
    }

    /// A text of the open pop-up.
    fn passage(&self, passage: Passage) -> Option<&str> {
        match (&self.open.as_ref()?.work, passage) {
            (Work::Dictation { dictation, .. }, Passage::Dictation) => Some(dictation.text()),
            (Work::Prompting(talk), Passage::Message(place)) => talk.message(place),
            (Work::Translation(desk), Passage::Translation(side)) => Some(desk.text(side)),
            (Work::Dictation { .. } | Work::Prompting(_) | Work::Translation(_), _) => None,
        }
    }
}

fn no_voice() -> Failure {
    Failure {
        kind: FailureKind::Service,
        message: "There is no voice for this language. You can add voices to macOS under \
                  Accessibility in System Settings."
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Call, Rig, with_key};
    use super::*;
    use crate::dictation::Event;
    use crate::prompting;
    use crate::settings::{OptionValues, Settings};
    use crate::settings_model::{Action, VoiceAction};
    use crate::text::TextEvent;
    use tokio::sync::oneshot;

    const TEXT: &str = "Where is the nearest station?";

    fn said(provider: &'static str, text: &str, language: &str) -> Call {
        let script = Script {
            text: text.into(),
            language: language.into(),
            options: OptionValues::new(),
        };
        Call::ReadAloud(provider, script)
    }

    /// A finished dictation that is being read by macOS.
    fn reading() -> Rig {
        let mut rig = Rig::finished(TEXT);
        rig.popup(Event::Listen);
        rig
    }

    fn is_heard(rig: &mut Rig) -> bool {
        let voices = &mut rig.controller.platform.voices;
        voices
            .last_mut()
            .is_some_and(|voice| voice.try_recv() == Err(oneshot::error::TryRecvError::Empty))
    }

    fn end(rig: &mut Rig, ended: Result<(), Failure>) {
        let session = rig.controller.platform.voice.unwrap();
        rig.controller.read_aloud(session, ended);
    }

    #[test]
    fn a_dictation_is_read_in_its_own_language_until_the_end() {
        let mut rig = reading();
        assert!(rig.calls().contains(&said("macos", TEXT, "en")));
        let platform = &rig.controller.platform;
        assert_eq!(platform.reading, Some(Passage::Dictation));
        assert!(is_heard(&mut rig));
        end(&mut rig, Ok(()));
        assert_eq!(rig.controller.platform.reading, None);
    }

    #[test]
    fn listen_again_stops() {
        let mut rig = reading();
        rig.calls();
        rig.popup(Event::Listen);
        assert!(!is_heard(&mut rig));
        assert_eq!(rig.controller.platform.reading, None);
        assert_eq!(rig.calls(), []);
    }

    #[test]
    fn an_edit_and_closing_stop_the_voice() {
        for event in [
            Event::Edited("Where is it?".into()),
            Event::Escape,
            Event::Enter { repeat: false },
        ] {
            let mut rig = reading();
            rig.popup(event.clone());
            assert!(!is_heard(&mut rig), "{event:?}");
        }
    }

    #[test]
    fn the_voices_chosen_for_a_provider_are_used() {
        let options = OptionValues::from([("en".into(), vec!["flux-sean-en".into()])]);
        let mut rig = Rig::finished(TEXT);
        rig.load(Settings {
            options: [("voice.macos".into(), options.clone())].into(),
            ..with_key()
        });
        rig.calls();
        rig.popup(Event::Listen);
        let used = rig.calls().into_iter().find_map(|call| match call {
            Call::ReadAloud(_, script) => Some(script.options),
            _ => None,
        });
        assert_eq!(used, Some(options));
    }

    #[test]
    fn deepgram_reads_with_the_key_saved_for_it() {
        let mut rig = Rig::finished(TEXT);
        rig.controller
            .settings_action(Action::Voice(VoiceAction::Choose("deepgram")));
        rig.calls();
        rig.popup(Event::Listen);
        assert!(
            rig.calls()
                .contains(&Call::ReadKey("audio.deepgram".into()))
        );
        rig.key();
        assert_eq!(rig.calls(), [said("deepgram", TEXT, "en")]);
    }

    #[test]
    fn a_missing_key_is_explained() {
        let mut rig = Rig::finished(TEXT);
        rig.controller
            .settings_action(Action::Voice(VoiceAction::Choose("deepgram")));
        rig.popup(Event::Listen);
        rig.key_result(Ok(None));
        assert!(rig.notice_text().contains("No API key"));
        assert_eq!(rig.controller.platform.reading, None);
    }

    #[test]
    fn macos_reads_what_the_chosen_provider_does_not_speak() {
        let text = "איפה התחנה הקרובה ביותר?";
        let mut rig = Rig::finished(text);
        rig.controller
            .settings_action(Action::Voice(VoiceAction::Choose("deepgram")));
        rig.popup(Event::Listen);
        assert!(rig.calls().contains(&said("macos", text, "he")));
    }

    #[test]
    fn a_language_without_a_voice_is_explained() {
        let mut rig = Rig::finished("一番近い駅はどこですか？");
        rig.popup(Event::Listen);
        assert!(rig.notice_text().contains("no voice"));
        assert!(rig.controller.platform.voices.is_empty());
    }

    #[test]
    fn a_failing_voice_is_explained_but_not_an_earlier_one() {
        let broke = || Failure {
            kind: FailureKind::Connection,
            message: "It broke.".into(),
        };
        let mut rig = reading();
        end(&mut rig, Err(broke()));
        assert_eq!(rig.notice_text(), "It broke.");

        let mut rig = reading();
        let earlier = rig.controller.platform.voice.unwrap();
        rig.popup(Event::Listen);
        rig.popup(Event::Listen);
        rig.controller.read_aloud(earlier, Err(broke()));
        assert!(is_heard(&mut rig));
    }

    #[test]
    fn an_answer_is_read_until_another_one_or_the_microphone() {
        let mut rig = Rig::answered();
        let listen = |place| prompting::Event::Listen(place);
        rig.on(listen(1));
        assert!(
            rig.calls()
                .contains(&said("macos", "answer\nin two lines", "en"))
        );
        rig.on(listen(0));
        let platform = &rig.controller.platform;
        assert_eq!(platform.voices.len(), 2);
        assert_eq!(platform.reading, Some(Passage::Message(0)));
        rig.on(prompting::Event::Microphone(prompting::Cursor::default()));
        assert!(!is_heard(&mut rig));
    }

    #[test]
    fn asking_for_a_follow_up_goes_on_reading() {
        let mut rig = Rig::answered();
        rig.on(prompting::Event::Listen(1));
        rig.ask("more");
        rig.text(TextEvent::Piece("new".into()));
        assert!(is_heard(&mut rig));
    }
}
