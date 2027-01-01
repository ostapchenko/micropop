//! The voice provider in Settings.

use super::key::{Key, KeyView};
use super::{Effect, SettingsModel, Storage};
use crate::languages::base;
use crate::secrets::ApiKey;
use crate::services::Choice;
use crate::settings::{OptionValues, audio_account, voice_account};
use crate::voice::{VoiceService, Voices};

/// What Settings needs to know about a voice provider.
#[derive(Debug, Clone)]
pub struct VoiceInfo {
    /// The name it is saved under.
    pub id: &'static str,
    /// The name on screen.
    pub name: &'static str,
    /// What the owner should know before choosing it.
    pub help: &'static str,
    /// The name its API key is saved under; `None` if it needs none.
    pub account: Option<String>,
    /// The voices to choose from; none if there is nothing to choose.
    pub voices: &'static [Voices],
}

/// What the owner did with the voices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceAction {
    /// Read aloud with the provider of this ID.
    Choose(&'static str),
    /// Show the voices for the language with this code.
    ShowLanguage(&'static str),
    /// Use this voice for the language that is shown.
    Pick(&'static str),
    /// The key field was changed.
    EditKey {
        /// Whether nothing is left in it.
        empty: bool,
    },
    /// Try the key in the field, or the saved one if the field is untouched.
    TestKey(ApiKey),
    /// Save the key in the field.
    SaveKey(ApiKey),
}

/// Where the key of the voice provider is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceKey {
    /// It needs none.
    NotNeeded,
    /// It is the one of the audio provider, which has a row already.
    Shared,
    /// In a row of its own.
    Own(KeyView),
}

/// Everything about the voice provider but which one is chosen.
#[derive(Debug)]
pub(super) struct Voice {
    services: Vec<VoiceInfo>,
    /// The language whose voices are shown, once the owner has chosen one.
    language: Option<&'static str>,
    pub(super) key: Key,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            services: Vec::new(),
            language: None,
            // Its tests must not pass for those of the audio provider's key.
            key: Key::counting_tests_from(1 << 32),
        }
    }
}

/// The row with the voices for one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoicesView {
    /// Every language there is.
    pub languages: &'static [Voices],
    /// The one that is shown.
    pub shown: Voices,
    /// The voice in use for it.
    pub chosen: Option<Choice>,
}

impl From<&dyn VoiceService> for VoiceInfo {
    fn from(service: &dyn VoiceService) -> Self {
        Self {
            id: service.id(),
            name: service.name(),
            help: service.help(),
            account: service.account(),
            voices: service.voices(),
        }
    }
}

impl SettingsModel {
    /// Also offers these voice providers.
    #[must_use]
    pub fn with_voices(mut self, services: Vec<VoiceInfo>) -> Self {
        self.voice.services = services;
        self
    }

    /// The voice providers to choose from.
    #[must_use]
    pub fn voices(&self) -> &[VoiceInfo] {
        &self.voice.services
    }

    /// The chosen voice provider; `None` if the saved one does not exist.
    #[must_use]
    pub fn voice(&self) -> Option<&VoiceInfo> {
        let mut voices = self.voice.services.iter();
        voices.find(|voice| voice.id == self.settings.voice)
    }

    /// The row with the voices; `None` if the provider has none to choose from.
    #[must_use]
    pub fn voice_choices(&self) -> Option<VoicesView> {
        let languages = self.voice()?.voices;
        let of = |code: &str| languages.iter().find(|one| one.language == base(code));
        // At first a language that the owner uses.
        let used = self.settings.translation.languages.iter();
        let shown = self
            .voice
            .language
            .and_then(of)
            .or_else(|| used.map(String::as_str).find_map(of))
            .or(languages.first())?;
        Some(VoicesView {
            languages,
            shown: *shown,
            chosen: shown.chosen(&self.voice_options()),
        })
    }

    /// The voices chosen for the provider in use, by language.
    fn voice_options(&self) -> OptionValues {
        let account = voice_account(&self.settings.voice);
        let saved = self.settings.options.get(&account);
        saved.cloned().unwrap_or_default()
    }

    pub(super) fn act_on_voice(&mut self, action: VoiceAction) -> Vec<Effect> {
        match action {
            VoiceAction::Choose(id) => self.choose_voice(id),
            VoiceAction::ShowLanguage(code) => {
                self.voice.language = Some(code);
                Vec::new()
            }
            VoiceAction::Pick(voice) => {
                let Some(view) = self.voice_choices() else {
                    return Vec::new();
                };
                self.change(|settings| {
                    let account = voice_account(&settings.voice);
                    let options = settings.options.entry(account).or_default();
                    options.insert(view.shown.language.into(), vec![voice.into()]);
                })
            }
            VoiceAction::EditKey { empty } => {
                self.voice.key.edit(empty);
                Vec::new()
            }
            VoiceAction::TestKey(key) => self.test_voice_key(key),
            VoiceAction::SaveKey(key) => match self.own_account() {
                Some(account) if self.storage != Storage::Loading && self.voice.key.save(&key) => {
                    vec![Effect::SaveKey { account, key }]
                }
                Some(_) | None => Vec::new(),
            },
        }
    }

    /// Whether another voice provider can be chosen now. The key of this one may still be on
    /// its way.
    #[must_use]
    pub fn can_choose_voice(&self) -> bool {
        self.can_change() && !self.voice.key.is_saving()
    }

    fn choose_voice(&mut self, id: &str) -> Vec<Effect> {
        if !self.can_choose_voice() {
            return Vec::new();
        }
        let mut effects = self.change(|settings| settings.voice = id.into());
        if !effects.is_empty() {
            effects.extend(self.start_voice_key());
        }
        effects
    }

    /// Where the key of the chosen provider is set.
    #[must_use]
    pub fn voice_key(&self) -> VoiceKey {
        if self.own_account().is_some() {
            VoiceKey::Own(self.voice.key.view(self.storage != Storage::Loading))
        } else if self.voice().is_some_and(|voice| voice.account.is_some()) {
            VoiceKey::Shared
        } else {
            VoiceKey::NotNeeded
        }
    }

    /// The name the provider's key is saved under, if it has a row of its own.
    pub(super) fn own_account(&self) -> Option<String> {
        let account = self.voice()?.account.clone()?;
        (self.account().as_ref() != Some(&account)).then_some(account)
    }

    /// Begins anew with the key, as for another provider or window.
    pub(super) fn start_voice_key(&mut self) -> Vec<Effect> {
        self.voice.key.start_afresh();
        self.find_voice_key()
    }

    pub(super) fn find_voice_key(&self) -> Vec<Effect> {
        let account = self.own_account().filter(|_| !self.voice.key.is_saving());
        account
            .map(|account| Effect::FindKey { account })
            .into_iter()
            .collect()
    }

    fn test_voice_key(&mut self, typed: ApiKey) -> Vec<Effect> {
        let Some(account) = self.own_account() else {
            return Vec::new();
        };
        // The key belongs to a service that also listens, and that can tell.
        let mut services = self.audio_services().iter();
        let Some(service) = services.find(|one| audio_account(one.id) == account) else {
            return Vec::new();
        };
        let service = service.id;
        let test = self.voice.key.test(typed);
        test.map(|(test, key)| Effect::TestAudioKey { test, service, key })
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{choice, find, opened, said};
    use super::super::{Action, Answer, AudioAction};
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn macos_reads_until_another_provider_is_chosen() {
        let voice = |id, name| VoiceInfo {
            id,
            name,
            help: "",
            account: None,
            voices: &[],
        };
        let offered = vec![voice("macos", "macOS"), voice("echo", "Echo")];
        let mut model = opened(true).with_voices(offered);
        assert_eq!(model.voice().map(|voice| voice.name), Some("macOS"));
        let changed = Settings {
            voice: "echo".into(),
            ..Settings::default()
        };
        assert_eq!(
            model.act(Action::Voice(VoiceAction::Choose("echo"))),
            [Effect::Store(changed)]
        );
        assert_eq!(model.voice().map(|voice| voice.name), Some("Echo"));
    }

    #[test]
    fn each_language_has_a_voice_of_its_own() {
        const fn voices(language: &'static str, choices: &'static [Choice]) -> Voices {
            Voices {
                language,
                name: language,
                choices,
            }
        }
        const VOICES: &[Voices] = &[
            voices("de", &[choice("max", "Max")]),
            voices("en", &[choice("ann", "Ann"), choice("bob", "Bob")]),
        ];
        let echo = VoiceInfo {
            id: "echo",
            name: "Echo",
            help: "",
            account: None,
            voices: VOICES,
        };
        let mut model = opened(true).with_voices(vec![echo]);
        assert_eq!(model.voice_choices(), None, "macOS is chosen");
        let mut act = |action| model.act(Action::Voice(action)).len();
        assert_eq!(act(VoiceAction::Choose("echo")), 1);
        assert_eq!(act(VoiceAction::Pick("bob")), 1);
        assert_eq!(act(VoiceAction::ShowLanguage("de")), 0);

        let shown = |model: &SettingsModel| {
            let view = model.voice_choices().unwrap();
            (view.shown.language, view.chosen.unwrap().value)
        };
        assert_eq!(shown(&model), ("de", "max"));
        model.act(Action::Voice(VoiceAction::ShowLanguage("en")));
        assert_eq!(shown(&model), ("en", "bob"));
    }

    /// A provider that reads with the key of a service that also listens.
    fn with_the_key_of_echo() -> SettingsModel {
        let voice = VoiceInfo {
            id: "echo",
            name: "Echo",
            help: "",
            account: Some("audio.echo".into()),
            voices: &[],
        };
        let mut model = opened(true).with_voices(vec![voice]);
        model.act(Action::Voice(VoiceAction::Choose("echo")));
        model
    }

    fn own(model: &SettingsModel) -> KeyView {
        match model.voice_key() {
            VoiceKey::Own(key) => key,
            other => panic!("expected a row, got {other:?}"),
        }
    }

    #[test]
    fn a_key_that_nothing_else_shows_is_saved_and_tested_for_the_voice() {
        let mut model = with_the_key_of_echo();
        find(&mut model, "audio.echo", Ok(false));
        assert_eq!(own(&model).placeholder, "Paste a key");
        let key = ApiKey::new("secret");
        model.act(Action::Voice(VoiceAction::EditKey { empty: false }));

        let effects = model.act(Action::Voice(VoiceAction::TestKey(key.clone())));
        let [Effect::TestAudioKey { test, service, .. }] = &*effects else {
            panic!("expected a test, got {effects:?}");
        };
        assert_eq!(*service, "echo");
        let (test, result) = (*test, Ok(()));
        model.answer(Answer::AudioKeyTested { test, result });
        assert_eq!(said(own(&model).notice), "Key works");
        assert_eq!(model.audio_key().notice, None, "the other key is not meant");

        let account = String::from("audio.echo");
        let save = Effect::SaveKey {
            account: account.clone(),
            key: key.clone(),
        };
        assert_eq!(model.act(Action::Voice(VoiceAction::SaveKey(key))), [save]);
        assert!(!model.can_choose_voice() && !model.can_choose_audio());
        let result = Ok(());
        model.answer(Answer::KeySaved { account, result });
        assert_eq!(own(&model).placeholder, "Saved");
    }

    #[test]
    fn a_key_has_only_one_row() {
        let mut model = with_the_key_of_echo();
        model.act(Action::Audio(AudioAction::Choose("echo")));
        assert_eq!(model.voice_key(), VoiceKey::Shared);

        let effects = model.act(Action::Audio(AudioAction::Choose("macos")));
        let account = String::from("audio.echo");
        assert!(effects.contains(&Effect::FindKey { account }));
        assert_eq!(own(&model).placeholder, "", "looked up again");
    }
}
