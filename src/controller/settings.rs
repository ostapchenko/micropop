//! Carries out what the Settings window asks for.

use std::sync::Arc;
use std::time::Instant;

use super::{Controller, LookUp, Platform, Work};
use crate::audio::AudioService;
use crate::settings::{audio_account, text_account};
use crate::settings_model::{Action, Answer, Effect, Pane, Permission, Provider, Test, TestedKey};
use crate::text::TextService;
use crate::typing::Readiness;
use crate::{dictation, prompting, translation};

impl<P: Platform> Controller<P> {
    /// Opens the Settings window, or brings it to the front. Micropop stops listening then, as
    /// nobody dictates into Settings.
    pub(crate) fn open_settings(&mut self, now: Instant) {
        let effects = self.settings.open();
        self.carry_out_settings(effects);
        self.drop_listening(now);
        self.close_wordless_popup(now);
        self.platform.show_settings(&self.settings);
    }

    /// Cancels a dictation that listens. A prompt only turns its microphone off, and keeps
    /// what was said.
    fn drop_listening(&mut self, now: Instant) {
        let Some(open) = self.open.as_ref().filter(|open| open.work.is_listening()) else {
            return;
        };
        match &open.work {
            Work::Dictation { .. } => self.popup_event(dictation::Event::Escape, now),
            Work::Prompting(talk) if talk.has_no_words() => self.dismiss(now),
            Work::Prompting(_) => self.prompt(prompting::Event::Away, now),
            Work::Translation(desk) if desk.is_wordless() => self.dismiss(now),
            Work::Translation(_) => self.translate(translation::Event::Away, now),
        }
    }

    /// Opens the Settings window on this page.
    pub(crate) fn open_settings_at(&mut self, pane: Pane, now: Instant) {
        let effects = self.settings.show_pane(pane);
        self.carry_out_settings(effects);
        self.open_settings(now);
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
                Effect::SetShortcut(name, key) => {
                    let set = self.platform.set_shortcut(&name, key);
                    self.settings_answer(Answer::ShortcutSet(name, key, set));
                }
                Effect::RemoveShortcut(name) => {
                    if let Err(error) = self.platform.remove_shortcut(&name) {
                        self.warn(format!("{error}."));
                    }
                }
                Effect::DeleteOld => self.delete_old(),
                Effect::FindLogin => self.platform.find_login(),
                Effect::ChangeLogin(on) => self.platform.change_login(on),
                Effect::OpenLoginItems => self.platform.open_login_items(),
                Effect::FindPermissions => self.find_permissions(),
                Effect::AskPermission(Permission::Microphone) => {
                    // No recording waits for this answer.
                    let session = self.next_session();
                    self.platform.request_microphone(session);
                }
                Effect::AskPermission(Permission::Accessibility) => {
                    self.typing_access_requested = true;
                    self.platform.request_typing_access();
                }
                Effect::OpenPrivacySettings(permission) => self.open_privacy_settings(permission),
                Effect::Store(settings) => {
                    self.platform.use_theme(settings.theme);
                    self.platform.show_prompts(&settings.prompts);
                    self.platform.store_settings(settings);
                    self.show_languages();
                }
                Effect::FindKey { account } => self.platform.find_key(account),
                Effect::SaveKey { account, key } => self.platform.save_key(account, key),
                Effect::TestAudioKey { test, service, key } => {
                    self.start_key_test(test, service, key);
                }
                Effect::TestTextKey { test, service, key } => {
                    self.with_text_service(service, |platform, service, account| {
                        platform.test_text_key(test, service, account, key);
                    });
                }
                Effect::LoadModels { provider } => self.load_models(provider),
                Effect::Warn(warning) => self.warn(warning),
            }
        }
        if self.settings.is_open() {
            self.platform.render_settings(&self.settings);
        }
    }

    /// Has Settings show what macOS allows now.
    pub(super) fn find_permissions(&mut self) {
        let microphone = self.platform.microphone_access();
        let accessibility = self.platform.typing_readiness() != Readiness::NeedsPermission;
        self.settings_answer(Answer::PermissionsFound {
            microphone,
            accessibility,
        });
    }

    /// Opens the page of System Settings where this is allowed.
    pub(crate) fn open_privacy_settings(&mut self, permission: Permission) {
        if !self.platform.open_privacy_settings(permission) {
            self.warn("System Settings could not be opened.".into());
        }
    }

    fn with_text_service(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut P, Arc<dyn TextService>, String),
    ) {
        // Always found: the model offers the services of this same list.
        if let Some(service) = self.text.service(id) {
            f(&mut self.platform, Arc::clone(service), text_account(id));
        }
    }

    fn load_models(&mut self, provider: Provider) {
        // Always found: the model offers the services of these same lists.
        let found: Option<(bool, LookUp)> = match provider {
            Provider::Audio(id) => self.audio_service(id).map(|service| {
                let needs_key = service.needs_key();
                (
                    needs_key,
                    Box::new(move |key| service.models(key)) as LookUp,
                )
            }),
            Provider::Text(id) => self.text.service(id).cloned().map(|service| {
                let needs_key = service.needs_key();
                (
                    needs_key,
                    Box::new(move |key| service.models(key)) as LookUp,
                )
            }),
        };
        if let Some((needs_key, look_up)) = found {
            self.platform.load_models(provider, needs_key, look_up);
        }
    }

    fn start_key_test(&mut self, test: Test, service: &str, key: TestedKey) {
        // Always found: the model offers the services of this same list.
        if let Some(service) = self.audio_service(service) {
            let account = audio_account(service.id());
            self.platform.test_key(test, service, account, key);
        }
    }

    fn audio_service(&self, id: &str) -> Option<Arc<dyn AudioService>> {
        let mut services = self.audio_services.iter();
        services.find(|known| known.id() == id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::super::Session;
    use super::super::tests::{Call, Rig, typed, with_key};
    use crate::settings::Settings;

    use super::*;

    use crate::dictation::Event;

    use crate::dictation::Status;

    use crate::login::OpenAtLogin;

    use crate::notice::Notice;

    use crate::secrets::ApiKey;

    use crate::settings::OptionValues;
    use crate::settings_model::AudioAction;

    use crate::settings_model::{LoginAction, TestFailure};
    use crate::shortcuts;
    use crate::shortcuts::DICTATION;
    use crate::shortcuts::ShortcutError;

    use crate::speech::microphone::MicAccess;
    use crate::store::StoreError;

    use global_hotkey::hotkey::HotKey;

    use std::vec;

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
        Action::Audio(AudioAction::Pick {
            option: "languages",
            value,
        })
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
            [
                Call::FindKey("audio.deepgram".into()),
                Call::FindKey("text.claude".into()),
                Call::ShowSettings
            ]
        );
        rig.controller.open_settings(rig.now);
        assert_eq!(deeds(&mut rig), [Call::ShowSettings]);
    }

    #[test]
    fn models_are_looked_up_with_the_key_of_their_provider() {
        let mut rig = in_settings();
        for provider in [Provider::Audio("deepgram"), Provider::Text("claude")] {
            rig.controller.settings_answer(Answer::KeyFound {
                account: provider.account(),
                found: Ok(true),
            });
            assert_eq!(deeds(&mut rig), [Call::LoadModels(provider, true)]);
        }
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
        rig.controller.settings_loaded(Ok(with_key()), rig.now);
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
            .settings_loaded(Err(StoreError::UnknownVersion), rig.now);
        rig.controller.open_settings(rig.now);
        rig.calls();

        rig.controller.settings_action(pick("uk"));
        rig.controller.settings_action(Action::StartOver);
        assert_eq!(deeds(&mut rig), []);

        rig.controller.settings_action(Action::ConfirmStartOver);
        assert_eq!(deeds(&mut rig), [Call::StoreSettings(Settings::default())]);
    }

    #[test]
    fn opening_at_login_is_asked_of_macos_and_not_stored() {
        let mut rig = in_settings();
        rig.controller.settings_action(Action::GotKeyboard);
        rig.controller
            .settings_answer(Answer::LoginFound(OpenAtLogin::Blocked));
        rig.controller
            .settings_action(Action::Login(LoginAction::OpenSystemSettings));
        rig.controller
            .settings_action(Action::Login(LoginAction::Turn(false)));
        assert_eq!(
            deeds(&mut rig),
            [
                Call::FindLogin,
                Call::OpenLoginItems,
                Call::ChangeLogin(false)
            ]
        );
    }

    #[test]
    fn what_macos_allows_is_looked_up_when_the_window_gets_the_keyboard() {
        let allowed = |rig: &Rig| {
            [Permission::Microphone, Permission::Accessibility]
                .map(|permission| rig.controller.settings.permission(permission).allowed)
        };
        let mut rig = in_settings();
        rig.controller.platform.access = MicAccess::Blocked;
        rig.controller.platform.readiness = Readiness::NeedsPermission;
        rig.controller.settings_action(Action::GotKeyboard);
        assert_eq!(allowed(&rig), [Some(false); 2]);

        // The owner allowed both in System Settings. A password field is no missing permission.
        rig.controller.platform.access = MicAccess::Allowed;
        rig.controller.platform.readiness = Readiness::SecureInput;
        rig.controller.settings_action(Action::GotKeyboard);
        assert_eq!(allowed(&rig), [Some(true); 2]);
    }

    #[test]
    fn allowing_the_microphone_in_settings_shows_the_answer_and_starts_nothing() {
        let mut rig = in_settings();
        rig.controller.platform.access = MicAccess::NotAsked;
        rig.controller.settings_action(Action::GotKeyboard);
        rig.calls();
        rig.controller
            .settings_action(Action::Allow(Permission::Microphone));
        assert_eq!(deeds(&mut rig), [Call::RequestMicrophone]);

        rig.controller.platform.access = MicAccess::Allowed;
        let session = Session(rig.controller.sessions);
        rig.controller.microphone_answered(session, true, rig.now);
        assert_eq!(deeds(&mut rig), []);
        let view = rig.controller.settings.permission(Permission::Microphone);
        assert_eq!(view.allowed, Some(true));
    }

    #[test]
    fn accessibility_is_asked_for_and_its_page_opened() {
        let mut rig = in_settings();
        rig.controller.platform.readiness = Readiness::NeedsPermission;
        rig.controller.settings_action(Action::GotKeyboard);
        rig.calls();
        rig.controller
            .settings_action(Action::Allow(Permission::Accessibility));
        assert_eq!(
            deeds(&mut rig),
            [
                Call::RequestTypingAccess,
                Call::OpenPrivacySettings(Permission::Accessibility)
            ]
        );
    }

    #[test]
    fn a_page_of_system_settings_that_does_not_open_is_reported() {
        let mut rig = Rig::idle();
        rig.controller.platform.opens_links = false;
        rig.controller.open_privacy_settings(Permission::Microphone);
        let warning = "System Settings could not be opened.";
        assert_eq!(rig.controller.warnings, [warning]);
    }

    #[test]
    fn a_key_goes_only_where_it_was_sent() {
        let mut rig = in_settings();
        let key = ApiKey::new("typed-key");
        rig.controller
            .settings_action(Action::Audio(AudioAction::EditKey { empty: false }));
        rig.controller
            .settings_action(Action::Audio(AudioAction::TestKey(key.clone())));
        let calls = deeds(&mut rig);
        let [Call::TestKey(test, account, TestedKey::Typed(tested))] = calls.as_slice() else {
            panic!("{calls:?}");
        };
        assert_eq!((account.as_str(), tested), ("audio.deepgram", &key));

        rig.controller.settings_answer(Answer::AudioKeyTested {
            test: *test,
            result: Err(TestFailure::NoKey),
        });
        rig.controller
            .settings_action(Action::Audio(AudioAction::SaveKey(key.clone())));
        assert_eq!(
            deeds(&mut rig),
            [Call::SaveKey("audio.deepgram".into(), key)]
        );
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

        let mut rig = Rig::finished("hello");
        rig.controller.open_settings(rig.now);
        assert!(rig.is_open());
    }

    #[test]
    fn opening_settings_cancels_a_dictation_that_listens() {
        for words in ["", "hello"] {
            let mut rig = Rig::listening();
            if !words.is_empty() {
                rig.say(words);
            }
            rig.calls();
            rig.controller.open_settings(rig.now);
            assert!(!rig.is_open());
            let calls = rig.calls();
            assert!(calls.contains(&Call::StopSpeech), "{calls:?}");
            assert!(calls.contains(&Call::ShowSettings), "{calls:?}");
            let canceled = Call::Save(words.into(), Status::Canceled);
            assert_eq!(calls.contains(&canceled), !words.is_empty());
        }
    }

    #[test]
    fn opening_settings_while_the_microphone_starts_cancels_too() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();
        rig.controller.open_settings(rig.now);
        assert!(!rig.is_open());
        rig.calls();
        rig.started();
        assert_eq!(rig.calls(), [Call::StopSpeech]);
    }
}
