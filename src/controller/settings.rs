//! Carries out what the Settings window asks for.

use std::sync::Arc;
use std::time::Instant;

use super::{Controller, Platform};
use crate::settings::stt_account;
use crate::settings_model::{Action, Answer, Effect, Test, TestedKey};
use crate::shortcuts::DICTATION;

impl<P: Platform> Controller<P> {
    /// Opens the Settings window, or brings it to the front.
    pub(crate) fn open_settings(&mut self, now: Instant) {
        let effects = self.settings.open();
        self.carry_out_settings(effects);
        self.close_wordless_popup(now);
        self.platform.show_settings(&self.settings);
    }

    /// Takes in what the owner did in the window.
    pub(crate) fn settings_action(&mut self, action: Action) {
        let closed = action == Action::Close;
        let effects = self.settings.act(action);
        self.carry_out_settings(effects);
        if closed {
            self.platform.close_settings();
            self.window_closed();
        }
    }

    /// Takes in how something the window asked for turned out.
    pub(crate) fn settings_answer(&mut self, answer: Answer) {
        let effects = self.settings.answer(answer);
        self.carry_out_settings(effects);
    }

    /// Does what the settings ask for, then shows them.
    pub(super) fn carry_out_settings(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::PauseShortcuts => {
                    let paused = self.platform.pause_shortcuts();
                    self.settings_answer(Answer::ShortcutsPaused(paused));
                }
                Effect::ResumeShortcuts => {
                    let resumed = self.platform.resume_shortcuts();
                    self.settings_answer(Answer::ShortcutsResumed(resumed));
                }
                Effect::SetShortcut(key) => {
                    let set = self.platform.set_shortcut(DICTATION, key);
                    self.settings_answer(Answer::ShortcutSet(key, set));
                }
                Effect::Store(settings) => self.platform.store_settings(settings),
                Effect::FindKey { account } => self.platform.find_key(account),
                Effect::SaveKey { account, key } => self.platform.save_key(account, key),
                Effect::TestKey { test, service, key } => self.start_key_test(test, service, key),
                Effect::Warn(warning) => self.warn(warning),
            }
        }
        if self.settings.is_open() {
            self.platform.render_settings(&self.settings);
        }
    }

    fn start_key_test(&mut self, test: Test, service: &str, key: TestedKey) {
        // Always found: the model offers the services of this same list.
        if let Some(service) = self.services.iter().find(|known| known.id() == service) {
            let account = stt_account(service.id());
            self.platform
                .test_key(test, Arc::clone(service), account, key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Call, Rig, typed};
    use super::super::*;
    use super::*;
    use crate::secrets::ApiKey;
    use crate::settings_model::TestFailure;

    const RECORD_D: [Action; 2] = [
        Action::Record,
        Action::Press {
            code: 2,
            modifiers: global_hotkey::hotkey::Modifiers::CONTROL,
        },
    ];

    /// With the window open and nothing recorded in the log.
    fn in_settings() -> Rig {
        let mut rig = Rig::idle();
        rig.controller.open_settings(rig.now);
        rig.calls();
        rig
    }

    fn pick(value: &'static str) -> Action {
        Action::Pick {
            option: "languages",
            value,
        }
    }

    fn control_d() -> HotKey {
        shortcuts::parse("ctrl+KeyD").unwrap()
    }

    /// The calls other than drawing the window.
    fn deeds(rig: &mut Rig) -> Vec<Call> {
        let mut calls = rig.calls();
        calls.retain(|call| *call != Call::RenderSettings);
        calls
    }

    #[test]
    fn opening_looks_for_a_key_and_shows_the_window_each_time() {
        let mut rig = Rig::idle();
        rig.controller.open_settings(rig.now);
        assert_eq!(
            deeds(&mut rig),
            [Call::FindKey("stt.deepgram".into()), Call::ShowSettings]
        );
        rig.controller.open_settings(rig.now);
        assert_eq!(deeds(&mut rig), [Call::ShowSettings]);
    }

    #[test]
    fn options_apply_from_the_next_dictation_without_a_restart() {
        let mut rig = in_settings();
        rig.controller.settings_action(pick("uk"));
        assert!(matches!(
            deeds(&mut rig).as_slice(),
            [Call::StoreSettings(_)]
        ));

        rig.open();
        rig.key();

        let expected = OptionValues::from([("languages".into(), vec!["uk".into()])]);
        assert!(rig.calls().contains(&Call::StartSpeech(expected)));
    }

    #[test]
    fn a_recorded_shortcut_is_set_after_the_old_one_is_back_and_then_stored() {
        let mut rig = in_settings();
        for action in RECORD_D {
            rig.controller.settings_action(action);
        }

        let calls = deeds(&mut rig);

        assert!(
            matches!(
                calls.as_slice(),
                [
                    Call::PauseShortcuts,
                    Call::ResumeShortcuts,
                    Call::SetShortcut(name, key),
                    Call::StoreSettings(settings),
                ] if name == DICTATION
                    && *key == control_d()
                    && shortcuts::parse(&settings.shortcuts[DICTATION]) == Ok(control_d())
            ),
            "{calls:?}"
        );
    }

    #[test]
    fn a_refused_shortcut_is_not_stored() {
        let mut rig = in_settings();
        rig.controller.platform.shortcut_result = Err(ShortcutError::Refused("taken".into()));
        for action in RECORD_D {
            rig.controller.settings_action(action);
        }
        assert!(
            !deeds(&mut rig)
                .iter()
                .any(|call| matches!(call, Call::StoreSettings(_)))
        );
    }

    #[test]
    fn a_shortcut_refused_at_launch_is_shown_in_settings_too() {
        let mut rig = Rig::launched();
        rig.controller.platform.shortcut_result = Err(ShortcutError::Refused("taken".into()));
        rig.controller
            .settings_loaded(Ok(Settings::default()), rig.now);
        rig.controller.open_settings(rig.now);

        let Some(Notice::Error { text, .. }) = rig.controller.settings.shortcut().notice else {
            panic!("nothing is shown");
        };
        assert!(text.contains("taken"), "{text}");
    }

    #[test]
    fn closing_while_recording_brings_the_shortcuts_back() {
        let mut rig = in_settings();
        rig.controller.settings_action(Action::Record);
        rig.calls();
        rig.controller.settings_action(Action::Close);
        assert_eq!(
            deeds(&mut rig),
            [Call::ResumeShortcuts, Call::CloseSettings]
        );
    }

    #[test]
    fn unreadable_settings_are_not_stored_until_the_owner_starts_over() {
        let mut rig = Rig::launched();
        rig.controller
            .settings_loaded(Err(StoreError::Settings), rig.now);
        rig.controller.open_settings(rig.now);
        rig.calls();

        rig.controller.settings_action(pick("uk"));
        rig.controller.settings_action(Action::StartOver);
        assert_eq!(deeds(&mut rig), []);

        rig.controller.settings_action(Action::ConfirmStartOver);
        assert_eq!(deeds(&mut rig), [Call::StoreSettings(Settings::default())]);
    }

    #[test]
    fn a_key_goes_only_where_it_was_sent() {
        let mut rig = in_settings();
        let key = ApiKey::new("typed-key");
        rig.controller
            .settings_action(Action::EditKey { empty: false });
        rig.controller.settings_action(Action::TestKey(key.clone()));
        let calls = deeds(&mut rig);
        let [Call::TestKey(test, account, TestedKey::Typed(tested))] = calls.as_slice() else {
            panic!("{calls:?}");
        };
        assert_eq!((account.as_str(), tested), ("stt.deepgram", &key));

        rig.controller.settings_answer(Answer::KeyTested {
            test: *test,
            result: Err(TestFailure::NoKey),
        });
        rig.controller.settings_action(Action::SaveKey(key.clone()));
        assert_eq!(deeds(&mut rig), [Call::SaveKey("stt.deepgram".into(), key)]);
    }

    #[test]
    fn a_failure_after_closing_is_shown_in_the_next_pop_up() {
        let mut rig = in_settings();
        rig.controller.settings_action(pick("uk"));
        rig.controller.settings_action(Action::Close);
        rig.controller
            .settings_answer(Answer::Stored(Err(StoreError::UnknownVersion)));

        rig.open();

        assert!(
            rig.notice_text()
                .contains("changes in Settings were not saved")
        );
    }

    #[test]
    fn closing_the_pop_up_leaves_an_open_settings_window_in_front() {
        let mut rig = in_settings();
        rig.controller.platform.active = true;
        rig.open();
        rig.calls();

        rig.popup(Event::Escape);

        let calls = deeds(&mut rig);
        assert!(calls.contains(&Call::FocusWindow) && !calls.contains(&Call::HideApp));
    }

    #[test]
    fn with_settings_open_behind_another_app_inserting_still_reaches_that_app() {
        let mut rig = in_settings();
        rig.open();
        rig.key();
        rig.started();
        rig.finish_with("hello");
        rig.calls();

        rig.popup(Event::InsertButton);
        rig.insert();

        let calls = deeds(&mut rig);
        assert_eq!(typed(&calls), "hello");
        assert!(!calls.contains(&Call::HideApp) && !calls.contains(&Call::FocusWindow));
    }

    #[test]
    fn inserting_when_started_from_settings_explains_and_leaves_the_clipboard_alone() {
        let mut rig = in_settings();
        rig.controller.platform.active = true;
        rig.open();
        rig.key();
        rig.started();
        rig.finish_with("hello");
        rig.calls();

        rig.popup(Event::InsertButton);

        let calls = deeds(&mut rig);
        assert!(!calls.contains(&Call::Copy("hello".into())));
        assert!(!calls.contains(&Call::Hide) && typed(&calls).is_empty());
        assert!(rig.notice_text().contains("Micropop is in front"));
    }

    #[test]
    fn closing_settings_returns_to_the_previous_app_unless_a_pop_up_is_open() {
        let mut rig = in_settings();
        rig.controller.platform.active = true;
        rig.controller.settings_action(Action::Close);
        assert_eq!(deeds(&mut rig), [Call::CloseSettings, Call::HideApp]);

        let mut rig = in_settings();
        rig.controller.platform.active = true;
        rig.open();
        rig.calls();
        rig.controller.settings_action(Action::Close);
        assert_eq!(deeds(&mut rig), [Call::CloseSettings]);
    }

    #[test]
    fn opening_settings_closes_a_pop_up_only_if_it_ended_without_words() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key_result(Ok(None));
        rig.controller.open_settings(rig.now);
        assert!(!rig.is_open());

        let mut rig = Rig::listening();
        rig.controller.open_settings(rig.now);
        assert!(rig.is_open());

        let mut rig = Rig::finished("hello");
        rig.controller.open_settings(rig.now);
        assert!(rig.is_open());
    }
}
