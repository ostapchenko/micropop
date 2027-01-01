//! The voice provider in Settings.

use super::{Effect, SettingsModel};
use crate::voice::VoiceService;

/// What Settings needs to know about a voice provider.
#[derive(Debug, Clone, Copy)]
pub struct VoiceInfo {
    /// The name it is saved under.
    pub id: &'static str,
    /// The name on screen.
    pub name: &'static str,
    /// What the owner should know before choosing it.
    pub help: &'static str,
}

impl From<&dyn VoiceService> for VoiceInfo {
    fn from(service: &dyn VoiceService) -> Self {
        Self {
            id: service.id(),
            name: service.name(),
            help: service.help(),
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

    pub(super) fn choose_voice(&mut self, id: &str) -> Vec<Effect> {
        self.change(|settings| settings.voice = id.into())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Action;
    use super::super::tests::opened;
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn macos_reads_until_another_provider_is_chosen() {
        let voice = |id, name| VoiceInfo { id, name, help: "" };
        let offered = vec![voice("macos", "macOS"), voice("echo", "Echo")];
        let mut model = opened(true).with_voices(offered);
        assert_eq!(model.voice().map(|voice| voice.name), Some("macOS"));
        let changed = Settings {
            voice: "echo".into(),
            ..Settings::default()
        };
        assert_eq!(
            model.act(Action::ChooseVoice("echo")),
            [Effect::Store(changed)]
        );
        assert_eq!(model.voice().map(|voice| voice.name), Some("Echo"));
    }
}
