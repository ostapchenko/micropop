//! Text services.

mod rig;

use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::debug::debug_name_only;
use crate::markdown::plain;
use crate::secrets::ApiKey;
use crate::services::Failure;

pub use rig::{Claude, Ollama, OpenAi};

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The owner.
    User,
    /// The service.
    Assistant,
}

/// What one side said.
#[derive(Clone, PartialEq, Eq)]
pub struct Message {
    /// Who wrote it.
    pub role: Role,
    /// The plain text.
    pub text: String,
    /// Whether all of it is there. An answer that was stopped or cut off is not complete.
    pub complete: bool,
}

impl fmt::Debug for Message {
    /// Leaves out the text, which must not end up in a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message")
            .field("role", &self.role)
            .field("complete", &self.complete)
            .finish_non_exhaustive()
    }
}

/// The messages as one readable text, without the marks of Markdown.
#[must_use]
pub fn transcript(messages: &[Message]) -> String {
    let parts: Vec<String> = messages
        .iter()
        .map(|message| {
            let name = match message.role {
                Role::User => "You",
                Role::Assistant if message.complete => "AI",
                Role::Assistant => "AI (incomplete)",
            };
            let text = match message.role {
                Role::User => message.text.clone(),
                Role::Assistant => plain(&message.text),
            };
            format!("{name}: {text}")
        })
        .collect();
    parts.join("\n\n")
}

/// What a service is asked to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The model's ID.
    pub model: String,
    /// The prompt's instructions; may be empty.
    pub instructions: String,
    /// The messages so far. The last message is the owner's, and none is empty.
    pub messages: Vec<Message>,
}

/// What happens to an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextEvent {
    /// More text, to be added to what came before.
    Piece(String),
    /// The answer is complete.
    Finished,
    /// The answer ended with an error.
    Failed(Failure),
}

/// An answer on its way. Dropping it cancels the request.
pub struct Sending {
    /// Never sent to: the request stops when this is dropped.
    _cancel: oneshot::Sender<()>,
}

debug_name_only!(Sending);

impl Sending {
    /// The handle to a request that stops when `cancel` is dropped.
    #[must_use]
    pub fn new(cancel: oneshot::Sender<()>) -> Self {
        Self { _cancel: cancel }
    }
}

/// A service that answers messages.
pub trait TextService: Send + Sync {
    /// The name it is saved under.
    fn id(&self) -> &'static str;

    /// The name on screen.
    fn name(&self) -> &'static str;

    /// Whether it needs an API key.
    fn needs_key(&self) -> bool;

    /// The model used until another is chosen; `None` if there is no sensible one.
    fn default_model(&self) -> Option<&'static str>;

    /// Which models to choose for what.
    fn models_help(&self) -> &'static str;

    /// What Settings explains about it; empty if nothing.
    fn help(&self) -> &'static str;

    /// Finds out whether the service accepts the key. Must be polled on a tokio runtime.
    fn check_key(&self, key: ApiKey) -> BoxFuture<'static, Result<(), Failure>>;

    /// The IDs of the models it offers. Must be polled on a tokio runtime.
    fn models(&self, key: ApiKey) -> BoxFuture<'static, Result<Vec<String>, Failure>>;

    /// Asks for an answer on `rt`. `on_event` is called from the request's task, in order.
    fn send(
        &self,
        rt: &Handle,
        key: ApiKey,
        request: Request,
        on_event: Box<dyn Fn(TextEvent) + Send + Sync>,
    ) -> Sending;
}

/// Every text provider.
#[must_use]
pub fn all() -> Vec<Arc<dyn TextService>> {
    vec![
        Arc::new(Claude::default()),
        Arc::new(OpenAi::default()),
        Arc::new(Ollama::default()),
    ]
}
