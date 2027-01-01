//! Services that read text aloud.

pub mod deepgram;
mod macos;
mod player;

use std::any::Any;
use std::sync::Arc;

use objc2::MainThreadMarker;
use tokio::runtime::Handle;

use crate::secrets::ApiKey;
use crate::services::Failure;
use crate::translation::Side;

/// What can be read aloud in a pop-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passage {
    /// The text of a finished dictation.
    Dictation,
    /// The message at this place of a conversation.
    Message(usize),
    /// One side of a translation.
    Translation(Side),
}

/// A text that is being read aloud. Dropping it stops the voice.
pub struct Reading {
    _voice: Box<dyn Any>,
}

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

    /// Starts reading a text aloud.
    fn read(
        &self,
        mtm: MainThreadMarker,
        rt: &Handle,
        key: ApiKey,
        text: String,
        language: &str,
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
