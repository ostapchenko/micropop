//! The voice provider in Settings.

use super::{Effect, SettingsModel};
use crate::languages::base;
use crate::services::Choice;
use crate::settings::{OptionValues, voice_account};
use crate::voice::{VoiceService, Voices};

/// What Settings needs to know about a voice provider.
#[derive(Debug, Clone, Copy)]
pub struct VoiceInfo {
    /// The name it is saved under.
    pub id: &'static str,
    /// The name on screen.
    pub name: &'static str,
    /// What the owner should know before choosing it.
    pub help: &'static str,
    /// The voices to choose from; none if there is nothing to choose.
    pub voices: &'static [Voices],
}

/// What the owner did with the voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceAction {
    /// Read aloud with the provider of this ID.
    Choose(&'static str),
    /// Show the voices for the language with this code.
    ShowLanguage(&'static str),
    /// Use this voice for the language that is shown.
    Pick(&'static str),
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
            voices: service.voices(),
        }
    }
}

impl SettingsModel {
    /// Also offers these voice providers.
    #[must_use]
    pub fn with_voices(mut self, services: Vec<VoiceInfo>) -> Self {
        self.voices = services;
        self
    }

    /// The voice providers to choose from.
    #[must_use]
    pub fn voices(&self) -> &[VoiceInfo] {
        &self.voices
    }

    /// The chosen voice provider; `None` if the saved one does not exist.
    #[must_use]
    pub fn voice(&self) -> Option<&VoiceInfo> {
        let mut voices = self.voices.iter();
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
            .voice_language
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
            VoiceAction::Choose(id) => self.change(|settings| settings.voice = id.into()),
            VoiceAction::ShowLanguage(code) => {
                self.voice_language = Some(code);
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Action;
    use super::super::tests::{choice, opened};
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn macos_reads_until_another_provider_is_chosen() {
        let voice = |id, name| VoiceInfo {
            id,
            name,
            help: "",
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
}
