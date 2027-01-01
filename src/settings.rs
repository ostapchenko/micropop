//! The choices made in Settings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::microphones::Device;
use crate::prompts::{self, Prompt};
use crate::shortcuts::DICTATION;

/// A service's chosen options: option ID to chosen values.
pub type OptionValues = BTreeMap<String, Vec<String>>;

/// Everything Settings stores, apart from API keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Shortcut name to key combination.
    pub shortcuts: BTreeMap<String, String>,
    /// The chosen STT service.
    #[serde(rename = "stt")]
    pub audio: String,
    /// The options of each service, such as `stt.deepgram`.
    pub options: BTreeMap<String, OptionValues>,
    /// The chosen microphone; `None` follows the system default.
    #[serde(default)]
    pub microphone: Option<Device>,
    /// The chosen text provider.
    #[serde(rename = "chat", default = "default_text")]
    pub text: String,
    /// The prompts, in the owner's order.
    #[serde(default = "prompts::ready_made")]
    pub prompts: Vec<Prompt>,
    /// Whether opening Micropop starts a dictation.
    #[serde(default = "yes")]
    pub dictate_when_opened: bool,
    /// Whether a sound says that listening starts or stops.
    #[serde(default)]
    pub sounds: bool,
    /// After how many days something in History is deleted; `None` keeps it forever.
    #[serde(default)]
    pub keep_days: Option<u32>,
}

impl Settings {
    /// The model chosen for a text provider, if any.
    #[must_use]
    pub fn text_model(&self, service: &str) -> Option<&str> {
        let model = self.options.get(&text_account(service))?.get(MODEL)?;
        model.first().map(String::as_str)
    }

    /// Chooses the model of a text provider; an empty one takes the choice back.
    pub fn set_text_model(&mut self, service: &str, model: &str) {
        let options = self.options.entry(text_account(service)).or_default();
        if model.is_empty() {
            options.remove(MODEL);
        } else {
            options.insert(MODEL.into(), vec![model.into()]);
        }
    }
}

/// The option a text provider's model is saved under.
const MODEL: &str = "model";

fn yes() -> bool {
    true
}

fn default_text() -> String {
    "claude".into()
}

/// The name the options and key of a text provider are saved under.
#[must_use]
pub fn text_account(service: &str) -> String {
    format!("chat.{service}")
}

/// The name the options and key of an STT service are saved under.
#[must_use]
pub fn audio_account(service: &str) -> String {
    format!("stt.{service}")
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shortcuts: BTreeMap::from([(DICTATION.into(), "ctrl+shift+KeyM".into())]),
            audio: "deepgram".into(),
            options: BTreeMap::new(),
            microphone: None,
            text: default_text(),
            prompts: prompts::ready_made(),
            dictate_when_opened: true,
            sounds: false,
            keep_days: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_from_before_conversations_get_the_ready_made_prompts() {
        let old = r#"{"shortcuts":{"dictation":"ctrl+shift+KeyD"},"stt":"deepgram","options":{}}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.shortcuts[DICTATION], "ctrl+shift+KeyD");
        assert_eq!(settings.text, "claude");
        assert_eq!(settings.prompts, prompts::ready_made());
        assert!(settings.dictate_when_opened && !settings.sounds);
        assert_eq!(settings.keep_days, None, "nothing is deleted unasked");
    }

    #[test]
    fn providers_keep_the_names_they_are_saved_under() {
        let old = r#"{"shortcuts":{},"stt":"one","chat":"two","options":{}}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(
            (settings.audio.as_str(), settings.text.as_str()),
            ("one", "two")
        );
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            (&saved["stt"], &saved["chat"]),
            (&"one".into(), &"two".into())
        );
        // Saved keys are found by these.
        assert_eq!(audio_account("one"), "stt.one");
        assert_eq!(text_account("two"), "chat.two");
    }

    #[test]
    fn deleted_prompts_do_not_come_back() {
        let none = Settings {
            prompts: Vec::new(),
            ..Settings::default()
        };
        let json = serde_json::to_string(&none).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), none);
    }

    #[test]
    fn each_service_remembers_its_own_model() {
        let mut settings = Settings::default();
        settings.set_text_model("claude", "one");
        settings.set_text_model("ollama", "two");
        assert_eq!(settings.text_model("claude"), Some("one"));
        settings.set_text_model("claude", "");
        assert_eq!(settings.text_model("claude"), None);
        assert_eq!(settings.text_model("ollama"), Some("two"));
    }
}
