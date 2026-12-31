//! The choices made in Settings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::microphones::Device;
use crate::shortcuts::DICTATION;

/// A service's chosen options: option ID to chosen values.
pub type OptionValues = BTreeMap<String, Vec<String>>;

/// Everything Settings stores, apart from API keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Shortcut name to key combination.
    pub shortcuts: BTreeMap<String, String>,
    /// The chosen STT service.
    pub stt: String,
    /// The options of each service, such as `stt.deepgram`.
    pub options: BTreeMap<String, OptionValues>,
    /// The chosen microphone; `None` follows the system default.
    #[serde(default)]
    pub microphone: Option<Device>,
}

/// The name the options and key of an STT service are saved under.
#[must_use]
pub fn stt_account(service: &str) -> String {
    format!("stt.{service}")
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shortcuts: BTreeMap::from([(DICTATION.into(), "ctrl+shift+KeyM".into())]),
            stt: "deepgram".into(),
            options: BTreeMap::new(),
            microphone: None,
        }
    }
}
