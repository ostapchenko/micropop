//! Claude, `OpenAI` and Ollama, through the Rig library. No Rig type leaves this file.

use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use rig_core::completion::{CompletionRequest, FinishReason};
use rig_core::error::ProviderError;
use rig_core::message::Message as RigMessage;
use rig_core::model::ModelList;
use rig_core::providers::anthropic::{Anthropic, AnthropicConfig};
use rig_core::providers::ollama;
use rig_core::providers::openai::extension::OpenAiOptions;
use rig_core::providers::openai::{OpenAI, OpenAIConfig};
use rig_core::streaming::{CompletionStream, Item, StreamEvent};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::{Request, Role, Sending, TextEvent, TextService};
use crate::config::ai;
use crate::debug::debug_name_only;
use crate::secrets::ApiKey;
use crate::services::{Failure, FailureKind};

/// How much of a service's own explanation is shown.
const REASON_LENGTH: usize = 300;

const CLAUDE: &str = "Claude";
const OPENAI: &str = "OpenAI";
const OLLAMA: &str = "Ollama";

/// Anthropic's Claude.
pub struct Claude {
    address: String,
}

debug_name_only!(Claude);

impl Claude {
    /// The service at this address, for tests.
    #[must_use]
    pub fn new(address: String) -> Self {
        Self { address }
    }

    fn client(&self, key: &ApiKey) -> Anthropic {
        AnthropicConfig::new(key.as_str())
            .with_base_url(&self.address)
            .client()
    }
}

impl Default for Claude {
    fn default() -> Self {
        Self::new(ai::CLAUDE_URL.into())
    }
}

impl TextService for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn name(&self) -> &'static str {
        CLAUDE
    }

    fn needs_key(&self) -> bool {
        true
    }

    fn default_model(&self) -> Option<&'static str> {
        Some(ai::CLAUDE_MODEL)
    }

    fn models_help(&self) -> &'static str {
        ai::CLAUDE_SUGGESTED
    }

    fn help(&self) -> &'static str {
        ""
    }

    fn check_key(&self, key: ApiKey) -> BoxFuture<'static, Result<(), Failure>> {
        let client = self.client(&key);
        Box::pin(async move {
            client
                .verify()
                .await
                .map_err(|error| failure(CLAUDE, &error))
        })
    }

    fn models(&self, key: ApiKey) -> BoxFuture<'static, Result<Vec<String>, Failure>> {
        let client = self.client(&key);
        Box::pin(async move { ids(CLAUDE, ai::LIST_LIMIT, client.list_models()).await })
    }

    fn send(
        &self,
        rt: &Handle,
        key: ApiKey,
        request: Request,
        on_event: Box<dyn Fn(TextEvent) + Send + Sync>,
    ) -> Sending {
        let model = self.client(&key).completion(request.model.as_str());
        answer(rt, CLAUDE, on_event, move || {
            Ok(model.stream(completion(request)?.max_tokens(ai::CLAUDE_LIMIT))?)
        })
    }
}

/// `OpenAI`'s models.
pub struct OpenAi {
    address: String,
}

debug_name_only!(OpenAi);

impl OpenAi {
    /// The service at this address, for tests.
    #[must_use]
    pub fn new(address: String) -> Self {
        Self { address }
    }

    fn client(&self, key: &ApiKey) -> OpenAI {
        OpenAIConfig::new(key.as_str())
            .with_base_url(&self.address)
            .client()
    }
}

impl Default for OpenAi {
    fn default() -> Self {
        Self::new(ai::OPENAI_URL.into())
    }
}

impl TextService for OpenAi {
    fn id(&self) -> &'static str {
        "openai"
    }

    fn name(&self) -> &'static str {
        OPENAI
    }

    fn needs_key(&self) -> bool {
        true
    }

    fn default_model(&self) -> Option<&'static str> {
        Some(ai::OPENAI_MODEL)
    }

    fn models_help(&self) -> &'static str {
        ai::OPENAI_SUGGESTED
    }

    fn help(&self) -> &'static str {
        ""
    }

    fn check_key(&self, key: ApiKey) -> BoxFuture<'static, Result<(), Failure>> {
        let client = self.client(&key);
        Box::pin(async move {
            client
                .verify()
                .await
                .map_err(|error| failure(OPENAI, &error))
        })
    }

    fn models(&self, key: ApiKey) -> BoxFuture<'static, Result<Vec<String>, Failure>> {
        let client = self.client(&key);
        Box::pin(async move { ids(OPENAI, ai::LIST_LIMIT, client.list_models()).await })
    }

    fn send(
        &self,
        rt: &Handle,
        key: ApiKey,
        request: Request,
        on_event: Box<dyn Fn(TextEvent) + Send + Sync>,
    ) -> Sending {
        let model = self.client(&key).responses(request.model.as_str());
        answer(rt, OPENAI, on_event, move || {
            // OpenAI would otherwise keep the answer, to be looked up later.
            let options = OpenAiOptions::new().store(false);
            Ok(model.stream(completion(request)?.provider_option(options))?)
        })
    }
}

/// Models that run on this Mac.
pub struct Ollama {
    address: String,
}

debug_name_only!(Ollama);

impl Ollama {
    /// The service at this address, for tests.
    #[must_use]
    pub fn new(address: String) -> Self {
        Self { address }
    }

    fn client(&self) -> ollama::Ollama {
        ollama::OllamaConfig::new()
            .with_base_url(&self.address)
            .client()
    }
}

impl Default for Ollama {
    fn default() -> Self {
        Self::new(ai::OLLAMA_URL.into())
    }
}

impl TextService for Ollama {
    fn id(&self) -> &'static str {
        "ollama"
    }

    fn name(&self) -> &'static str {
        OLLAMA
    }

    fn needs_key(&self) -> bool {
        false
    }

    fn default_model(&self) -> Option<&'static str> {
        None
    }

    fn models_help(&self) -> &'static str {
        ai::OLLAMA_SUGGESTED
    }

    fn help(&self) -> &'static str {
        "Ollama has to be running on this Mac. Your text stays here, except with models that \
         Ollama itself runs in its cloud."
    }

    fn check_key(&self, _key: ApiKey) -> BoxFuture<'static, Result<(), Failure>> {
        Box::pin(async { Ok(()) })
    }

    fn models(&self, _key: ApiKey) -> BoxFuture<'static, Result<Vec<String>, Failure>> {
        let client = self.client();
        Box::pin(async move { ids(OLLAMA, ai::LIST_LIMIT, client.list_models()).await })
    }

    fn send(
        &self,
        rt: &Handle,
        _key: ApiKey,
        request: Request,
        on_event: Box<dyn Fn(TextEvent) + Send + Sync>,
    ) -> Sending {
        let model = self.client().native_completion(request.model.as_str());
        answer(rt, OLLAMA, on_event, move || {
            Ok(model.stream(completion(request)?)?)
        })
    }
}

/// The request as Rig takes it.
fn completion(request: Request) -> Result<CompletionRequest, Box<ProviderError>> {
    let mut messages: Vec<RigMessage> = request
        .messages
        .into_iter()
        .map(|message| match message.role {
            Role::User => RigMessage::user(message.text),
            Role::Assistant => RigMessage::assistant(message.text),
        })
        .collect();
    let last = messages
        .pop()
        .ok_or_else(|| ProviderError::Response("there is nothing to send".into()))?;
    let completion = CompletionRequest::new(last).messages(messages);
    Ok(if request.instructions.trim().is_empty() {
        completion
    } else {
        completion.preamble(request.instructions)
    })
}

/// Reads an answer on `rt` and reports it, until it ends or the result is dropped.
fn answer(
    rt: &Handle,
    service: &'static str,
    on_event: Box<dyn Fn(TextEvent) + Send + Sync>,
    open: impl FnOnce() -> Result<CompletionStream, Box<ProviderError>> + Send + 'static,
) -> Sending {
    let (cancel, cancelled) = oneshot::channel();
    rt.spawn(async move {
        let reading = async {
            let end = match open() {
                Ok(stream) => read(service, stream, &on_event).await,
                Err(error) => Err(failure(service, &error)),
            };
            on_event(end.map_or_else(TextEvent::Failed, |()| TextEvent::Finished));
        };
        tokio::select! {
            // First, so that nothing is reported once the handle is gone.
            biased;
            _ = cancelled => {}
            () = reading => {}
        }
    });
    Sending::new(cancel)
}

async fn read(
    service: &'static str,
    mut stream: CompletionStream,
    on_event: &(dyn Fn(TextEvent) + Send + Sync),
) -> Result<(), Failure> {
    let mut wrote = false;
    while let Some(item) = stream.next().await {
        match item.map_err(|error| failure(service, &error))? {
            Item::Event(StreamEvent::Text { text, .. }) if !text.is_empty() => {
                wrote = true;
                on_event(TextEvent::Piece(text));
            }
            // Thinking and the like, which is not part of the answer.
            Item::Event(_) | Item::Unknown(_) => {}
        }
    }
    let response = stream
        .finish()
        .await
        .map_err(|error| failure(service, &error))?;
    let problem = match response.finish_reason() {
        Some(FinishReason::ContentFilter) => "declined to answer this.",
        Some(FinishReason::Length) => "stopped, because the answer became too long.",
        _ if response.error.is_some() => "declined to answer this.",
        _ if !wrote => "sent an empty answer.",
        _ => return Ok(()),
    };
    Err(Failure {
        kind: FailureKind::Service,
        message: format!("{service} {problem}"),
    })
}

/// The models' IDs, if they arrive in time.
async fn ids(
    service: &str,
    limit: Duration,
    listing: impl Future<Output = Result<ModelList, ProviderError>>,
) -> Result<Vec<String>, Failure> {
    let listed = timeout(limit, listing).await.map_err(|_| Failure {
        kind: FailureKind::Connection,
        message: format!("{service} took too long to answer."),
    })?;
    let list = listed.map_err(|error| failure(service, &error))?;
    let mut ids: Vec<String> = list.data.into_iter().map(|model| model.id).collect();
    ids.sort_unstable();
    Ok(ids)
}

/// What went wrong, in words for the owner. Rig's own text can quote the request, so only the
/// service's explanation is taken over.
fn failure(service: &str, error: &ProviderError) -> Failure {
    let status = error.provider_response_status().map(|code| code.as_u16());
    let rejected = matches!(error, ProviderError::InvalidAuthentication(_));
    let (kind, message) = match status {
        // The explanation can quote a part of the key.
        _ if rejected => (
            FailureKind::KeyRejected,
            format!("{service} rejected the API key."),
        ),
        Some(401 | 403) => (
            FailureKind::KeyRejected,
            format!("{service} rejected the API key."),
        ),
        None if matches!(
            error,
            ProviderError::Http(_) | ProviderError::Truncated | ProviderError::Stalled(_)
        ) =>
        {
            let message = if service == OLLAMA {
                "Ollama could not be reached. Is it running on this Mac?".into()
            } else {
                format!("The connection to {service} failed.")
            };
            (FailureKind::Connection, message)
        }
        _ => (
            FailureKind::Service,
            match explanation(error) {
                Some(reason) => format!("{service} reported a problem: {reason}"),
                None => format!("{service} could not answer."),
            },
        ),
    };
    Failure { kind, message }
}

/// The message in a service's error reply, on one line.
fn explanation(error: &ProviderError) -> Option<String> {
    let json = error.provider_response_json().ok()??;
    let error = json.get("error")?;
    let text = error
        .get("message")
        .or(Some(error))
        .and_then(|text| text.as_str())?;
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = line.chars().take(REASON_LENGTH).collect();
    (!short.is_empty()).then_some(short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_list_of_models_that_never_comes_is_given_up() {
        let listed = ids(OPENAI, Duration::from_millis(10), std::future::pending()).await;
        let failure = listed.unwrap_err();
        assert_eq!(failure.kind, FailureKind::Connection);
        assert!(failure.message.contains("too long"), "{failure}");
    }
}
