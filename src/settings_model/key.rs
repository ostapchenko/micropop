//! The key's row in Settings. The key itself is never kept here.

use super::{problem, sentence};
use crate::notice::Notice;
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Failure, FailureKind};

/// Identifies one key test, so that the result of an outdated one can be told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Test(u64);

/// Which key a test uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestedKey {
    /// The one in the field.
    Typed(ApiKey),
    /// The one in the Keychain.
    Saved,
}

/// Why a key test failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestFailure {
    /// The saved key is not there any more.
    NoKey,
    /// The saved key could not be read.
    Keychain(SecretError),
    /// The service did not accept the key, or could not be asked.
    Service(Failure),
}

/// What the key's row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyView {
    /// Whenever this changes, the field must be emptied.
    pub field: u64,
    /// Shown in the empty field.
    pub placeholder: &'static str,
    /// What is saved and what is not.
    pub hint: &'static str,
    /// What came of the last test or save.
    pub notice: Option<Notice>,
    /// Whether the field can be changed.
    pub can_edit: bool,
    /// Whether there is a key to test.
    pub can_test: bool,
    /// Whether there is a change to save.
    pub can_save: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SavedKey {
    /// The Keychain has not answered yet.
    Looking,
    /// The Keychain could not say.
    Unknown,
    Missing,
    Present,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyField {
    Untouched,
    Edited { empty: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyWork {
    None,
    Testing(Test),
    Saving { removes: bool },
}

/// Everything about the key's row.
#[derive(Debug)]
pub(super) struct Key {
    saved: SavedKey,
    field: KeyField,
    work: KeyWork,
    notice: Option<Notice>,
    /// Counts how often the field was emptied.
    emptied: u64,
    /// Counts the tests.
    tests: u64,
}

impl Default for Key {
    fn default() -> Self {
        Self {
            saved: SavedKey::Looking,
            field: KeyField::Untouched,
            work: KeyWork::None,
            notice: None,
            emptied: 0,
            tests: 0,
        }
    }
}

impl Key {
    /// A key whose tests have numbers above this, so that those of another are no answer.
    pub(super) fn counting_tests_from(tests: u64) -> Self {
        Self {
            tests,
            ..Self::default()
        }
    }

    /// What the row shows. `usable` says whether keys can be used at all.
    pub(super) fn view(&self, usable: bool) -> KeyView {
        KeyView {
            field: self.emptied,
            placeholder: self.placeholder(),
            hint: self.hint(),
            notice: self.notice.clone(),
            can_edit: usable && !self.is_saving(),
            can_test: usable && self.can_test(),
            can_save: usable && self.can_save(),
        }
    }

    /// Forgets everything, for another service or window.
    pub(super) fn start_afresh(&mut self) {
        self.saved = SavedKey::Looking;
        self.work = KeyWork::None;
        self.notice = None;
        self.empty_field();
    }

    fn empty_field(&mut self) {
        self.field = KeyField::Untouched;
        self.emptied += 1;
    }

    /// The window has closed.
    pub(super) fn close(&mut self) {
        if self.is_saving() {
            // The next window has an empty field, which must not pass for a cleared one.
            self.empty_field();
        } else {
            self.start_afresh();
        }
    }

    /// Takes in whether a key is saved.
    pub(super) fn found(&mut self, found: Result<bool, SecretError>) {
        self.saved = match found {
            Ok(true) => SavedKey::Present,
            Ok(false) => SavedKey::Missing,
            Err(error) => {
                self.notice = Some(problem(sentence(&error)));
                SavedKey::Unknown
            }
        };
    }

    /// The field was changed.
    pub(super) fn edit(&mut self, empty: bool) {
        if self.is_saving() {
            return;
        }
        // Whatever was being tested or said was about the text before.
        self.work = KeyWork::None;
        self.notice = None;
        self.field = if empty && self.saved == SavedKey::Missing {
            KeyField::Untouched
        } else {
            KeyField::Edited { empty }
        };
    }

    /// Starts a test of the typed key, or of the saved one if the field is untouched. `None` if
    /// there is nothing to test.
    pub(super) fn test(&mut self, typed: ApiKey) -> Option<(Test, TestedKey)> {
        if !self.can_test() {
            return None;
        }
        self.tests += 1;
        let test = Test(self.tests);
        self.work = KeyWork::Testing(test);
        self.notice = Some(Notice::Info("Testing…".into()));
        let key = match self.field {
            KeyField::Untouched => TestedKey::Saved,
            KeyField::Edited { .. } => TestedKey::Typed(typed),
        };
        Some((test, key))
    }

    /// Takes in how a test of a key for the service of this name turned out.
    pub(super) fn tested(&mut self, test: Test, result: Result<(), TestFailure>, name: &str) {
        // Editing, saving, closing and changing the service all end the wait for a result.
        if self.work != KeyWork::Testing(test) {
            return;
        }
        self.work = KeyWork::None;
        self.notice = Some(match result {
            Ok(()) => Notice::Info("Key works".into()),
            Err(TestFailure::NoKey) => {
                self.saved = SavedKey::Missing;
                problem("No key is saved".into())
            }
            Err(TestFailure::Keychain(error)) => problem(sentence(&error)),
            Err(TestFailure::Service(failure)) => problem(match failure.kind {
                FailureKind::KeyRejected => format!("{name} rejected this key"),
                FailureKind::Connection => format!("Could not reach {name}"),
                FailureKind::NoKey
                | FailureKind::NoModel
                | FailureKind::MicBlocked
                | FailureKind::NoMicrophone
                | FailureKind::Service => failure.message,
            }),
        });
    }

    /// Starts saving this key. Returns whether there is a change to save.
    pub(super) fn save(&mut self, key: &ApiKey) -> bool {
        if !self.can_save() {
            return false;
        }
        self.work = KeyWork::Saving {
            removes: key.is_empty(),
        };
        self.notice = None;
        true
    }

    /// Takes in how saving turned out. Returns what went wrong, which the row says too.
    pub(super) fn saved(&mut self, result: Result<(), SecretError>) -> Option<String> {
        let KeyWork::Saving { removes } = self.work else {
            return None;
        };
        self.work = KeyWork::None;
        let done = if removes { "removed" } else { "saved" };
        if let Err(error) = result {
            let trouble = format!("The key was not {done}. {}", sentence(&error));
            self.notice = Some(problem(trouble.clone()));
            return Some(trouble);
        }
        self.saved = if removes {
            SavedKey::Missing
        } else {
            SavedKey::Present
        };
        self.empty_field();
        self.notice = Some(Notice::Info(format!("Key {done}")));
        None
    }

    pub(super) fn is_saving(&self) -> bool {
        matches!(self.work, KeyWork::Saving { .. })
    }

    /// Whether a key is saved.
    pub(super) fn is_present(&self) -> bool {
        self.saved == SavedKey::Present
    }

    /// Whether the Keychain has not answered yet.
    pub(super) fn is_looking(&self) -> bool {
        self.saved == SavedKey::Looking
    }

    fn can_test(&self) -> bool {
        self.work == KeyWork::None
            && match self.field {
                KeyField::Edited { empty } => !empty,
                KeyField::Untouched => {
                    matches!(self.saved, SavedKey::Present | SavedKey::Unknown)
                }
            }
    }

    fn can_save(&self) -> bool {
        !self.is_saving() && self.field != KeyField::Untouched
    }

    fn placeholder(&self) -> &'static str {
        match (self.field, self.saved) {
            (KeyField::Untouched, SavedKey::Present) => "Saved",
            (KeyField::Untouched, SavedKey::Missing) => "Paste a key",
            (KeyField::Untouched, SavedKey::Looking | SavedKey::Unknown)
            | (KeyField::Edited { .. }, _) => "",
        }
    }

    fn hint(&self) -> &'static str {
        match (self.work, self.field, self.saved) {
            (KeyWork::Saving { .. }, _, _) => "Saving…",
            (_, KeyField::Edited { empty: true }, _) => {
                "Not removed yet. Click Save to remove the saved key."
            }
            (_, KeyField::Edited { empty: false }, _) => "Not saved yet. Click Save to keep it.",
            (_, KeyField::Untouched, SavedKey::Looking) => "Looking in the Keychain…",
            (_, KeyField::Untouched, SavedKey::Missing) => "No key is saved.",
            (_, KeyField::Untouched, SavedKey::Present) => {
                "A key is saved in the Keychain. To remove it, press Delete in the field, \
                 then click Save."
            }
            (_, KeyField::Untouched, SavedKey::Unknown) => {
                "Micropop could not find out whether a key is saved."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{find, opened, said, unopened, unreadable};
    use super::super::{Action, Answer, Effect, SettingsModel};
    use super::*;
    use crate::settings::Settings;
    use crate::settings_model::AudioAction;

    const KEY: &str = "sk-secret";

    fn key_notice(model: &SettingsModel) -> String {
        said(model.audio_key().notice)
    }

    fn typed(model: &mut SettingsModel) {
        model.act(Action::Audio(AudioAction::EditKey { empty: false }));
    }

    /// Starts a test of the typed key.
    fn start_test(model: &mut SettingsModel) -> Test {
        match model
            .act(Action::Audio(AudioAction::TestKey(ApiKey::new(KEY))))
            .as_slice()
        {
            [Effect::TestAudioKey { test, .. }] => *test,
            other => panic!("expected a test, got {other:?}"),
        }
    }

    fn finish_test(model: &mut SettingsModel, test: Test, result: Result<(), TestFailure>) {
        model.answer(Answer::AudioKeyTested { test, result });
    }

    fn service_failure(kind: FailureKind) -> TestFailure {
        TestFailure::Service(Failure {
            kind,
            message: "HTTP 500.".into(),
        })
    }

    fn key_saved(result: Result<(), SecretError>) -> Answer {
        Answer::KeySaved {
            account: "audio.macos".into(),
            result,
        }
    }

    #[test]
    fn a_saved_key_shows_only_that_it_is_there() {
        let mut model = unopened();
        model.loaded(Ok(Settings::default()));
        let account = String::from("audio.macos");
        assert_eq!(model.open(), [Effect::FindKey { account }]);
        assert_eq!(model.audio_key().placeholder, "");
        assert!(!model.audio_key().can_test);

        find(&mut model, "audio.macos", Ok(true));

        assert_eq!(model.audio_key().placeholder, "Saved");
        assert!(model.audio_key().can_test && !model.audio_key().can_save);
    }

    #[test]
    fn saving_an_untouched_field_changes_nothing() {
        let mut model = opened(true);
        assert_eq!(
            model.act(Action::Audio(AudioAction::SaveKey(ApiKey::new("")))),
            []
        );
        assert_eq!(model.audio_key().placeholder, "Saved");
    }

    #[test]
    fn saving_a_cleared_field_removes_the_key() {
        let mut model = opened(true);
        model.act(Action::Audio(AudioAction::EditKey { empty: true }));
        assert!(model.audio_key().hint.contains("Not removed yet"));
        assert!(!model.audio_key().can_test);

        assert_eq!(
            model.act(Action::Audio(AudioAction::SaveKey(ApiKey::new("")))),
            [Effect::SaveKey {
                account: "audio.macos".into(),
                key: ApiKey::new("")
            }]
        );
        model.answer(key_saved(Ok(())));

        assert_eq!(key_notice(&model), "Key removed");
        assert_eq!(model.audio_key().hint, "No key is saved.");
    }

    #[test]
    fn without_a_saved_key_an_emptied_field_has_nothing_to_save() {
        let mut model = opened(false);
        typed(&mut model);
        model.act(Action::Audio(AudioAction::EditKey { empty: true }));
        assert!(!model.audio_key().can_save);
    }

    #[test]
    fn a_saved_key_is_cleared_from_the_field() {
        let mut model = opened(false);
        typed(&mut model);
        assert!(model.audio_key().hint.contains("Not saved yet"));
        let before = model.audio_key().field;
        let key = ApiKey::new(KEY);
        let effects = model.act(Action::Audio(AudioAction::SaveKey(key.clone())));
        let account = String::from("audio.macos");
        assert_eq!(effects, [Effect::SaveKey { account, key }]);
        assert!(!model.audio_key().can_edit && !model.can_choose_audio());
        assert_eq!(model.audio_key().field, before);

        model.answer(key_saved(Ok(())));

        assert_ne!(model.audio_key().field, before);
        assert_eq!(model.audio_key().placeholder, "Saved");
        assert_eq!(key_notice(&model), "Key saved");
        assert!(model.audio_key().can_edit && !model.audio_key().can_save);
    }

    #[test]
    fn a_key_that_could_not_be_saved_stays_in_the_field_with_the_reason() {
        let mut model = opened(false);
        typed(&mut model);
        let before = model.audio_key().field;
        model.act(Action::Audio(AudioAction::SaveKey(ApiKey::new(KEY))));

        model.answer(key_saved(Err(SecretError::NoAccess("locked".into()))));

        assert_eq!(model.audio_key().field, before);
        assert!(key_notice(&model).contains("not saved"));
        assert!(key_notice(&model).contains("locked"));
        assert!(model.audio_key().can_save);
    }

    #[test]
    fn closing_while_a_key_is_saved_does_not_lose_the_failure_or_the_saved_key() {
        let failure = || key_saved(Err(SecretError::NoAccess("locked".into())));
        let mut model = opened(true);
        typed(&mut model);
        model.act(Action::Audio(AudioAction::SaveKey(ApiKey::new(KEY))));
        model.act(Action::Close);
        let mut reopened = opened(true);
        typed(&mut reopened);
        reopened.act(Action::Audio(AudioAction::SaveKey(ApiKey::new(KEY))));
        reopened.act(Action::Close);
        reopened.open();

        assert!(matches!(
            model.answer(failure()).as_slice(),
            [Effect::Warn(_)]
        ));

        reopened.answer(failure());
        assert!(key_notice(&reopened).contains("not saved"));
        // The field of the new window is empty, but the owner has not cleared it.
        assert_eq!(
            reopened.act(Action::Audio(AudioAction::SaveKey(ApiKey::new("")))),
            []
        );
    }

    #[test]
    fn a_test_uses_the_typed_key_or_else_the_saved_one_and_saves_neither() {
        let mut model = opened(true);
        assert!(matches!(
            model
                .act(Action::Audio(AudioAction::TestKey(ApiKey::new(""))))
                .as_slice(),
            [Effect::TestAudioKey {
                service: "macos",
                key: TestedKey::Saved,
                ..
            }]
        ));

        typed(&mut model);
        let key = ApiKey::new(KEY);
        let effects = model.act(Action::Audio(AudioAction::TestKey(key.clone())));
        assert!(
            matches!(effects.as_slice(), [Effect::TestAudioKey { key: TestedKey::Typed(k), .. }] if *k == key)
        );
        assert!(model.audio_key().hint.contains("Not saved yet"));
    }

    #[test]
    fn a_test_result_names_the_service() {
        for (result, shown) in [
            (Ok(()), "Key works"),
            (
                Err(service_failure(FailureKind::KeyRejected)),
                "Main rejected this key",
            ),
            (
                Err(service_failure(FailureKind::Connection)),
                "Could not reach Main",
            ),
            (Err(service_failure(FailureKind::Service)), "HTTP 500."),
            (Err(TestFailure::NoKey), "No key is saved"),
        ] {
            let mut model = opened(true);
            let test = start_test(&mut model);
            assert!(!model.audio_key().can_test);
            finish_test(&mut model, test, result);
            assert_eq!(key_notice(&model), shown);
        }
    }

    #[test]
    fn a_test_result_is_not_shown_for_another_key_service_or_window() {
        let changes: [&[Action]; 4] = [
            &[Action::Audio(AudioAction::EditKey { empty: false })],
            &[Action::Audio(AudioAction::Choose("echo"))],
            &[Action::Close],
            &[Action::Audio(AudioAction::SaveKey(ApiKey::new(KEY)))],
        ];
        for change in changes {
            let mut model = opened(true);
            typed(&mut model);
            let test = start_test(&mut model);
            for action in change {
                model.act(action.clone());
            }
            model.open();
            finish_test(&mut model, test, Ok(()));
            assert_eq!(key_notice(&model), "", "{change:?}");
        }

        let mut model = opened(true);
        typed(&mut model);
        let earlier = start_test(&mut model);
        typed(&mut model);
        start_test(&mut model);
        finish_test(&mut model, earlier, Ok(()));
        assert_eq!(key_notice(&model), "Testing…");
    }

    #[test]
    fn a_key_belongs_to_its_service() {
        let mut model = opened(true);
        typed(&mut model);
        let before = model.audio_key().field;
        let effects = model.act(Action::Audio(AudioAction::Choose("echo")));
        let account = String::from("audio.echo");
        assert_eq!(effects.last(), Some(&Effect::FindKey { account }));
        assert_ne!(model.audio_key().field, before, "the typed key is cleared");

        find(&mut model, "audio.macos", Ok(true));
        assert_eq!(model.audio_key().placeholder, "");
    }

    #[test]
    fn a_keychain_that_cannot_be_read_is_reported() {
        let mut model = opened(false);
        find(
            &mut model,
            "audio.macos",
            Err(SecretError::NoAccess("locked".into())),
        );
        assert!(key_notice(&model).contains("locked"));
        assert_eq!(model.audio_key().placeholder, "");
    }

    #[test]
    fn the_model_never_holds_or_prints_a_key() {
        let mut model = opened(false);
        typed(&mut model);
        let tested = model.act(Action::Audio(AudioAction::TestKey(ApiKey::new(KEY))));
        let saved = model.act(Action::Audio(AudioAction::SaveKey(ApiKey::new(KEY))));
        let action = Action::Audio(AudioAction::SaveKey(ApiKey::new(KEY)));
        let printed = format!("{tested:?} {saved:?} {action:?} {model:?}");
        assert!(!printed.contains(KEY), "{printed}");
    }

    #[test]
    fn a_key_can_be_saved_although_the_settings_are_unreadable() {
        let mut model = unreadable();
        typed(&mut model);
        assert!(matches!(
            model
                .act(Action::Audio(AudioAction::SaveKey(ApiKey::new(KEY))))
                .as_slice(),
            [Effect::SaveKey { .. }]
        ));
    }

    #[test]
    fn opening_an_open_window_keeps_what_was_typed() {
        let mut model = opened(true);
        typed(&mut model);
        assert_eq!(model.open(), []);
        assert!(model.audio_key().can_save);
    }
}
