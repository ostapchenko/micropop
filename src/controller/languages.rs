//! Carries out what the pop-up's language menu asks for.

use std::time::Instant;

use super::audio::Microphone;
use super::{Controller, Platform, Work};

impl<P: Platform> Controller<P> {
    /// Has dictations go on in this language, which is remembered.
    pub(crate) fn language_chosen(&mut self, value: &'static str, now: Instant) {
        let effects = self.settings.switch_to(value);
        self.carry_out_settings(effects);
        self.switch_language(now);
    }

    /// Offers the languages to switch between in an open dictation.
    pub(super) fn show_languages(&mut self) {
        if let Some(open) = &self.open
            && let Work::Dictation { .. } = open.work
        {
            self.platform
                .show_languages(self.settings.switcher().as_ref());
        }
    }

    /// Has a listening dictation go on with the chosen language.
    pub(super) fn switch_language(&mut self, now: Instant) {
        let wanted = self.wanted_plan();
        let (Some(open), Some(wanted)) = (&mut self.open, wanted) else {
            return;
        };
        if !open.work.is_listening() {
            return;
        }
        match &mut open.recording.microphone {
            Microphone::NotOpened(plan) | Microphone::Asking(plan) => *plan = wanted,
            // Read again rather than kept since the start.
            Microphone::On(_) if open.recording.options != wanted.options => {
                let session = open.recording.session;
                self.ask_audio_key(session, &*wanted.service, wanted.account, now);
            }
            // Looked at again once it is on.
            Microphone::Opening | Microphone::On(_) | Microphone::Off => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Call, Rig};

    use crate::dictation::Event;

    use crate::settings::OptionValues;

    use crate::settings_model::Action;
    use crate::settings_model::AudioAction;

    use std::vec;

    const LANGUAGES: &str = "languages";

    fn speaks(language: &str) -> OptionValues {
        OptionValues::from([(LANGUAGES.into(), vec![language.into()])])
    }

    /// Closed, with English and Ukrainian one at a time.
    fn bilingual() -> Rig {
        let mut rig = Rig::idle();
        for action in [
            Action::Audio(AudioAction::StartPicking {
                option: LANGUAGES,
                one_at_a_time: true,
            }),
            Action::Audio(AudioAction::Pick {
                option: LANGUAGES,
                value: "en",
            }),
            Action::Audio(AudioAction::Pick {
                option: LANGUAGES,
                value: "uk",
            }),
        ] {
            rig.controller.settings_action(action);
        }
        rig.calls();
        rig
    }

    /// The languages sessions were started or went on with.
    fn spoken(rig: &mut Rig) -> Vec<Call> {
        let mut calls = rig.calls();
        calls.retain(|call| matches!(call, Call::StartSpeech(_) | Call::ChangeLanguage(_)));
        calls
    }

    fn shown(rig: &Rig) -> Option<&'static str> {
        let languages = rig.controller.platform.languages.as_ref();
        languages.map(|languages| languages.active.label)
    }

    #[test]
    fn the_first_language_is_used_until_another_is_chosen_which_is_remembered() {
        let mut rig = bilingual();
        rig.open();
        assert_eq!(shown(&rig), Some("English"));
        rig.key();
        rig.started();
        assert_eq!(spoken(&mut rig), [Call::StartSpeech(speaks("en"))]);

        rig.controller.language_chosen("uk", rig.now);
        rig.key();
        assert_eq!(spoken(&mut rig), [Call::ChangeLanguage(speaks("uk"))]);
        assert_eq!(shown(&rig), Some("Ukrainian"));

        rig.popup(Event::Escape);
        rig.open();
        assert_eq!(shown(&rig), Some("Ukrainian"));
        rig.key();
        assert_eq!(spoken(&mut rig), [Call::StartSpeech(speaks("uk"))]);
    }

    #[test]
    fn a_language_chosen_before_the_microphone_is_on_is_the_one_used() {
        let mut rig = bilingual();
        rig.open();
        rig.controller.language_chosen("uk", rig.now);
        rig.key();
        rig.started();
        assert_eq!(spoken(&mut rig), [Call::StartSpeech(speaks("uk"))]);

        // While it is being turned on, the session has begun in the other one.
        let mut rig = bilingual();
        rig.open();
        rig.key();
        rig.controller.language_chosen("uk", rig.now);
        rig.started();
        rig.key();
        assert_eq!(
            spoken(&mut rig),
            [
                Call::StartSpeech(speaks("en")),
                Call::ChangeLanguage(speaks("uk"))
            ]
        );
    }

    #[test]
    fn going_back_before_the_key_is_read_changes_nothing() {
        let mut rig = bilingual();
        rig.open();
        rig.key();
        rig.started();
        rig.calls();
        rig.controller.language_chosen("uk", rig.now);
        rig.controller.language_chosen("en", rig.now);
        rig.key();
        assert_eq!(spoken(&mut rig), []);
        assert!(rig.is_open());
    }

    #[test]
    fn finished_text_stays_and_the_language_is_for_the_next_dictation() {
        let mut rig = bilingual();
        rig.open();
        rig.key();
        rig.started();
        rig.finish_with("hello");
        rig.calls();
        rig.controller.language_chosen("uk", rig.now);
        assert!(
            !rig.calls()
                .iter()
                .any(|call| matches!(call, Call::ReadKey(_)))
        );
        rig.popup(Event::Escape);
        rig.open();
        rig.key();
        assert_eq!(spoken(&mut rig), [Call::StartSpeech(speaks("uk"))]);
    }

    #[test]
    fn there_is_no_menu_without_something_to_switch_between() {
        let mut rig = Rig::idle();
        rig.open();
        assert_eq!(shown(&rig), None);
    }
}
