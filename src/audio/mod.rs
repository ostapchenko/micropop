//! Speech-to-text services.

pub mod deepgram;
mod macos;

use std::sync::Arc;

use futures_util::future::{BoxFuture, FutureExt};
use tokio::sync::{mpsc, oneshot};

use crate::debug::debug_name_only;
use crate::secrets::ApiKey;
use crate::services::{Failure, OptionSpec};
use crate::settings::OptionValues;

/// What a speech-to-text session reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioEvent {
    /// The service is connected and taking audio.
    Ready,
    /// The current phrase so far; a later event replaces it.
    Interim(String),
    /// A phrase that will not change any more.
    Final(String),
    /// Every result has arrived.
    Finished,
    /// The connection ended after the last audio, but the service did not say that every result
    /// had arrived.
    CutOff,
    /// The session ended with an error.
    Failed(Failure),
}

/// What a speech-to-text session is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// 16 kHz mono audio.
    Audio(Vec<i16>),
    /// No more audio is coming; send the last results.
    Finish,
}

/// A session in progress. Dropping it cancels the session.
pub struct Running {
    /// Where the audio goes. Dropping only this finishes the session.
    pub input: mpsc::Sender<Input>,
    /// Never sent to: the session stops when this is dropped.
    _cancel: oneshot::Sender<()>,
}

debug_name_only!(Running);

impl Running {
    /// The handle to a session that stops when `cancel` is dropped.
    #[must_use]
    pub fn new(input: mpsc::Sender<Input>, cancel: oneshot::Sender<()>) -> Self {
        Self {
            input,
            _cancel: cancel,
        }
    }
}

/// An audio provider.
pub trait AudioService: Send + Sync {
    /// The name it is saved under.
    fn id(&self) -> &'static str;

    /// The name on screen.
    fn name(&self) -> &'static str;

    /// What to know about it; empty if nothing is needed.
    fn help(&self) -> &'static str {
        ""
    }

    /// Whether it works only with an API key.
    fn needs_key(&self) -> bool {
        true
    }

    /// The model used until another is chosen; `None` if there are none to choose from.
    fn default_model(&self) -> Option<&'static str> {
        None
    }

    /// What to know before choosing a model; empty if nothing is needed.
    fn models_help(&self) -> &'static str {
        ""
    }

    /// Looks up the models to choose from, the best first. The chosen one is among the options,
    /// for [`chosen_model`](crate::settings::chosen_model). Must be polled on a tokio runtime.
    fn models(&self, _key: ApiKey) -> BoxFuture<'static, Result<Vec<String>, Failure>> {
        async { Ok(Vec::new()) }.boxed()
    }

    /// What else can be chosen in Settings.
    fn options(&self) -> &'static [OptionSpec];

    /// These options, but for listening to one of these languages, by the codes of
    /// [`LANGUAGES`](crate::languages::LANGUAGES).
    fn listening_for(&self, options: &OptionValues, languages: &[String]) -> OptionValues;

    /// Finds out whether the service accepts the key. Must be polled on a tokio runtime.
    fn check_key(&self, key: ApiKey) -> BoxFuture<'static, Result<(), Failure>>;

    /// Starts a session on `rt`. `on_event` is called from the session's task, in order.
    fn start(
        &self,
        rt: &tokio::runtime::Handle,
        key: ApiKey,
        options: &OptionValues,
        on_event: Box<dyn Fn(AudioEvent) + Send>,
    ) -> Running;
}

/// Every audio provider.
#[must_use]
pub fn all() -> Vec<Arc<dyn AudioService>> {
    vec![
        Arc::new(deepgram::Deepgram::default()),
        Arc::new(macos::MacSpeech),
    ]
}
