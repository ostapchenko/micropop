//! Services that read text aloud.

pub mod deepgram;
mod macos;
mod player;

use std::any::Any;
use std::sync::Arc;

use objc2::MainThreadMarker;
use tokio::runtime::Handle;

use crate::debug::debug_name_only;
use crate::secrets::ApiKey;
use crate::services::{Choice, Failure};
use crate::settings::OptionValues;
use crate::translation::Side;

/// What can be read aloud in a pop-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passage {
    /// The text of a finished dictation.
    Dictation,
    /// The message at this place of a prompt's.
    Message(usize),
    /// One side of a translation.
    Translation(Side),
}

/// A text that is being read aloud. Dropping it stops the voice.
pub struct Reading {
    _voice: Box<dyn Any>,
}

debug_name_only!(Reading, Script);

impl Reading {
    /// The handle to a voice that stops when `voice` is dropped.
    #[must_use]
    pub fn new(voice: impl Any) -> Self {
        Self {
            _voice: Box::new(voice),
        }
    }
}

/// Called once, from any thread, when a text has been read to its end or a voice fails.
pub type OnEnd = Box<dyn Fn(Result<(), Failure>) + Send + Sync>;

/// The voices for one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Voices {
    /// The code of the language, under which the chosen voice is saved.
    pub language: &'static str,
    /// What the language is called.
    pub name: &'static str,
    /// The voices, of which the first is used until another is chosen.
    pub choices: &'static [Choice],
}

impl Voices {
    /// The voice in use with these options.
    #[must_use]
    pub fn chosen(&self, options: &OptionValues) -> Option<Choice> {
        let saved = options.get(self.language).and_then(|values| values.first());
        let mut choices = self.choices.iter();
        let found = choices.find(|choice| Some(choice.value) == saved.map(String::as_str));
        found.or(self.choices.first()).copied()
    }
}

/// What is to be read aloud.
#[derive(Clone, PartialEq, Eq)]
pub struct Script {
    /// The text.
    pub text: String,
    /// The code of its language.
    pub language: String,
    /// The voices chosen for the provider, by language.
    pub options: OptionValues,
}

/// A voice provider.
pub trait VoiceService: Send + Sync {
    /// The name it is saved under.
    fn id(&self) -> &'static str;

    /// The name on screen.
    fn name(&self) -> &'static str;

    /// What the owner should know before choosing it.
    fn help(&self) -> &'static str;

    /// The name its API key is saved under; `None` if it needs none.
    fn account(&self) -> Option<String>;

    /// Whether it has a voice for the language with this code.
    fn speaks(&self, language: &str) -> bool;

    /// The voices to choose from in Settings; none if there is nothing to choose.
    fn voices(&self) -> &'static [Voices] {
        &[]
    }

    /// Starts reading aloud.
    fn read(
        &self,
        mtm: MainThreadMarker,
        rt: &Handle,
        key: ApiKey,
        script: Script,
        on_end: OnEnd,
    ) -> Reading;
}

/// Every voice provider. The first needs no key and is used until another is chosen.
#[must_use]
pub fn all() -> Vec<Arc<dyn VoiceService>> {
    vec![
        Arc::new(macos::MacVoice),
        Arc::new(deepgram::DeepgramVoice::default()),
    ]
}
