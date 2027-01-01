//! Deepgram's live transcription.

use std::pin::pin;
use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::audio::{AudioEvent, AudioService, Input, Running};
use crate::secrets::ApiKey;
use crate::services::{Choice, Failure, FailureKind, ModeText, OptionKind, OptionSpec};
use crate::settings::OptionValues;

const URL: &str = "wss://api.deepgram.com/v1/listen";
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
/// 10 s of 50 ms chunks: the audio that can wait for the connection.
const INPUT_CAPACITY: usize = 200;
const MAX_LANGUAGES: usize = 3;
const CLOSE_STREAM: &str = r#"{"type":"CloseStream"}"#;

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

const MODEL: OptionSpec = OptionSpec {
    id: "model",
    label: "Model",
    kind: OptionKind::One,
    choices: &[choice("nova-3", "Nova-3")],
    help: "",
};

const LANGUAGE: OptionSpec = OptionSpec {
    id: "languages",
    label: "Languages",
    kind: OptionKind::UpTo {
        max: MAX_LANGUAGES,
        none: ModeText {
            label: "Automatic",
            help: "Recognizes any language Deepgram knows, also mixed.",
        },
        together: ModeText {
            label: "Mix up to 3",
            help: "For mixing languages in one dictation. Deepgram prefers the chosen ones but \
                   may still recognize others. With only one chosen, it recognizes nothing else.",
        },
        one_at_a_time: ModeText {
            label: "One at a time, up to 3",
            help: "Only the language shown in the dictation pop-up is recognized. Switch it \
                   there; your last choice is remembered.",
        },
    },
    choices: LANGUAGES,
    help: "",
};

// Xhosa is left out because it has no single-language mode.
const LANGUAGES: &[Choice] = &[
    choice("af", "Afrikaans"),
    choice("ar", "Arabic"),
    choice("be", "Belarusian"),
    choice("bn", "Bengali"),
    choice("bs", "Bosnian"),
    choice("bg", "Bulgarian"),
    choice("ca", "Catalan"),
    choice("zh-HK", "Chinese (Cantonese)"),
    choice("zh-CN", "Chinese (Mandarin)"),
    choice("hr", "Croatian"),
    choice("cs", "Czech"),
    choice("da", "Danish"),
    choice("nl", "Dutch"),
    choice("en", "English"),
    choice("et", "Estonian"),
    choice("fi", "Finnish"),
    choice("nl-BE", "Flemish"),
    choice("fr", "French"),
    choice("gl", "Galician"),
    choice("de", "German"),
    choice("el", "Greek"),
    choice("gu", "Gujarati"),
    choice("he", "Hebrew"),
    choice("hi", "Hindi"),
    choice("hu", "Hungarian"),
    choice("id", "Indonesian"),
    choice("it", "Italian"),
    choice("ja", "Japanese"),
    choice("kn", "Kannada"),
    choice("ko", "Korean"),
    choice("lv", "Latvian"),
    choice("lt", "Lithuanian"),
    choice("mk", "Macedonian"),
    choice("ms", "Malay"),
    choice("mr", "Marathi"),
    choice("no", "Norwegian"),
    choice("fa", "Persian"),
    choice("pl", "Polish"),
    choice("pt", "Portuguese"),
    choice("ro", "Romanian"),
    choice("ru", "Russian"),
    choice("sr", "Serbian"),
    choice("sk", "Slovak"),
    choice("sl", "Slovenian"),
    choice("es", "Spanish"),
    choice("sv", "Swedish"),
    choice("tl", "Tagalog"),
    choice("ta", "Tamil"),
    choice("te", "Telugu"),
    choice("th", "Thai"),
    choice("tr", "Turkish"),
    choice("uk", "Ukrainian"),
    choice("vi", "Vietnamese"),
    choice("zu", "Zulu"),
];

/// The Deepgram audio provider.
pub struct Deepgram {
    url: String,
    connect_limit: Duration,
}

impl Deepgram {
    /// The service at `url`, given up on if not connected within `connect_limit`.
    #[must_use]
    pub fn new(url: String, connect_limit: Duration) -> Deepgram {
        Deepgram { url, connect_limit }
    }
}

impl Default for Deepgram {
    fn default() -> Self {
        Self::new(URL.into(), CONNECT_LIMIT)
    }
}

impl AudioService for Deepgram {
    fn id(&self) -> &'static str {
        "deepgram"
    }

    fn name(&self) -> &'static str {
        "Deepgram"
    }

    fn options(&self) -> &'static [OptionSpec] {
        &[MODEL, LANGUAGE]
    }

    fn check_key(&self, key: ApiKey) -> BoxFuture<'static, Result<(), Failure>> {
        let url = format!("{}?{}", self.url, listen_query(&OptionValues::new()));
        let limit = self.connect_limit;
        async move { connect(&url, &key, limit).await.map(drop) }.boxed()
    }

    fn start(
        &self,
        rt: &tokio::runtime::Handle,
        key: ApiKey,
        options: &OptionValues,
        on_event: Box<dyn Fn(AudioEvent) + Send>,
    ) -> Running {
        let url = format!("{}?{}", self.url, listen_query(options));
        let limit = self.connect_limit;
        let (input, queued) = mpsc::channel(INPUT_CAPACITY);
        let (cancel, cancelled) = oneshot::channel();
        rt.spawn(async move {
            let session = async move {
                // Lent mutably to `transcribe`, because `on_event` is `Send` but not `Sync`.
                let mut on_event = on_event;
                let end = match connect(&url, &key, limit).await {
                    Ok(socket) => transcribe(socket, queued, &mut *on_event).await,
                    Err(failure) => Err(failure),
                };
                on_event(end.unwrap_or_else(AudioEvent::Failed));
            };
            tokio::select! {
                // Cancellation first, so that a cancelled session reports nothing more.
                biased;
                _ = cancelled => {}
                () = session => {}
            }
        });
        Running::new(input, cancel)
    }
}

fn listen_query(options: &OptionValues) -> String {
    let languages: Vec<&str> = LANGUAGE
        .chosen(options)
        .iter()
        .map(|language| language.value)
        .collect();
    let language = match languages.as_slice() {
        [] => "language=multi&endpointing=100".to_owned(),
        [only] => format!("language={only}&endpointing=300"),
        several => format!(
            "language=multi&language_hint={}&endpointing=100",
            several.join("&language_hint=")
        ),
    };
    format!(
        "model=nova-3&encoding=linear16&sample_rate=16000&channels=1\
         &interim_results=true&smart_format=true&{language}"
    )
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Opens the connection, within `limit` for everything up to the WebSocket handshake.
async fn connect(url: &str, key: &ApiKey, limit: Duration) -> Result<Socket, Failure> {
    let mut request = url
        .into_client_request()
        .map_err(|_| unreachable_service())?;
    // `to_str` refuses what the handshake could not send.
    let mut authorization = HeaderValue::from_str(&format!("Token {}", key.as_str()))
        .ok()
        .filter(|value| value.to_str().is_ok())
        .ok_or_else(key_rejected)?;
    authorization.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, authorization);

    match tokio::time::timeout(limit, connect_async(request)).await {
        Ok(Ok((socket, _))) => Ok(socket),
        Ok(Err(Error::Http(response))) => Err(match response.status().as_u16() {
            401 | 403 => key_rejected(),
            status => failure(
                FailureKind::Service,
                format!("Deepgram refused the connection (HTTP {status})."),
            ),
        }),
        Ok(Err(_)) => Err(unreachable_service()),
        Err(_) => Err(failure(
            FailureKind::Connection,
            "Deepgram did not answer in time.",
        )),
    }
}

/// Sends the audio and reports the results until the session is over. Returns the last event.
async fn transcribe(
    socket: Socket,
    input: mpsc::Receiver<Input>,
    on_event: &mut (dyn Fn(AudioEvent) + Send),
) -> Result<AudioEvent, Failure> {
    on_event(AudioEvent::Ready);
    let (sink, mut stream) = socket.split();
    let mut sending = pin!(send_audio(sink, input));
    let mut close_sent = false;
    loop {
        tokio::select! {
            // Sending first, so that `close_sent` is set before the answer to it is read.
            biased;
            sent = &mut sending, if !close_sent => {
                sent.map_err(|_| connection_lost())?;
                close_sent = true;
            }
            reply = next_reply(&mut stream) => match reply {
                Some(Reply::Results { is_final, channel }) => {
                    if let Some(event) = transcript_event(is_final, channel) {
                        on_event(event);
                    }
                }
                Some(Reply::Metadata {}) if close_sent => return Ok(AudioEvent::Finished),
                Some(Reply::Error {}) => {
                    return Err(failure(FailureKind::Service, "Deepgram reported an error."));
                }
                // Before `CloseStream`, metadata is no answer to it.
                Some(Reply::Metadata {} | Reply::Unknown) => {}
                None if close_sent => return Ok(AudioEvent::CutOff),
                None => return Err(connection_lost()),
            }
        }
    }
}

/// Sends audio until told to finish, or until nothing can send any more, then `CloseStream`.
async fn send_audio(
    mut sink: impl Sink<Message, Error = Error> + Unpin,
    mut input: mpsc::Receiver<Input>,
) -> Result<(), Error> {
    while let Some(Input::Audio(samples)) = input.recv().await {
        // Deepgram takes an empty frame to mean the end of the audio.
        if !samples.is_empty() {
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            sink.send(Message::binary(bytes)).await?;
        }
    }
    sink.send(Message::text(CLOSE_STREAM)).await
}

/// The next message from Deepgram, or `None` once the connection is over.
async fn next_reply(
    stream: &mut (impl Stream<Item = Result<Message, Error>> + Unpin),
) -> Option<Reply> {
    loop {
        match stream.next().await? {
            // What can't be understood is ignored, so that new kinds of message do no harm.
            Ok(Message::Text(text)) => {
                return Some(serde_json::from_str(&text).unwrap_or(Reply::Unknown));
            }
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Reply {
    Results {
        is_final: bool,
        channel: Channel,
    },
    Metadata {},
    Error {},
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct Channel {
    alternatives: Vec<Alternative>,
}

#[derive(Deserialize)]
struct Alternative {
    transcript: String,
}

fn transcript_event(is_final: bool, channel: Channel) -> Option<AudioEvent> {
    let text = channel.alternatives.into_iter().next()?.transcript;
    if is_final {
        // Even when empty: it clears the interim text.
        Some(AudioEvent::Final(text))
    } else {
        (!text.is_empty()).then_some(AudioEvent::Interim(text))
    }
}

fn failure(kind: FailureKind, message: impl Into<String>) -> Failure {
    Failure {
        kind,
        message: message.into(),
    }
}

fn key_rejected() -> Failure {
    failure(
        FailureKind::KeyRejected,
        "Deepgram did not accept the API key.",
    )
}

fn unreachable_service() -> Failure {
    failure(FailureKind::Connection, "Could not connect to Deepgram.")
}

fn connection_lost() -> Failure {
    failure(
        FailureKind::Connection,
        "The connection to Deepgram was lost.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMON: &str = "model=nova-3&encoding=linear16&sample_rate=16000&channels=1\
                          &interim_results=true&smart_format=true";

    fn query(languages: &[&str]) -> String {
        let chosen = languages.iter().map(ToString::to_string).collect();
        listen_query(&OptionValues::from([("languages".into(), chosen)]))
    }

    #[test]
    fn no_chosen_language_means_multi() {
        let expected = format!("{COMMON}&language=multi&endpointing=100");

        assert_eq!(listen_query(&OptionValues::new()), expected);
        assert_eq!(query(&[]), expected);
    }

    #[test]
    fn one_language_is_the_only_one_expected() {
        assert_eq!(
            query(&["uk"]),
            format!("{COMMON}&language=uk&endpointing=300")
        );
    }

    #[test]
    fn several_languages_are_hints() {
        assert_eq!(
            query(&["en", "uk"]),
            format!("{COMMON}&language=multi&language_hint=en&language_hint=uk&endpointing=100")
        );
    }

    #[test]
    fn unknown_saved_languages_are_dropped() {
        assert_eq!(query(&["xh", "uk", "a&b"]), query(&["uk"]));
        assert_eq!(query(&["xh"]), query(&[]));
    }

    #[test]
    fn a_language_saved_twice_is_sent_once() {
        assert_eq!(query(&["uk", "uk"]), query(&["uk"]));
        assert_eq!(query(&["en", "uk", "en"]), query(&["en", "uk"]));
    }

    #[test]
    fn only_the_first_three_known_languages_are_used() {
        assert_eq!(
            query(&["xh", "en", "uk", "de", "fr"]),
            query(&["en", "uk", "de"])
        );
    }

    #[test]
    fn options_offer_one_model_and_up_to_three_of_54_languages() {
        let options = Deepgram::default().options();

        let [model, languages] = options else {
            panic!("expected two options");
        };
        assert_eq!((model.id, model.kind), ("model", OptionKind::One));
        assert_eq!(
            model.choices,
            [Choice {
                value: "nova-3",
                label: "Nova-3"
            }]
        );
        assert_eq!(languages.id, "languages");
        assert!(matches!(languages.kind, OptionKind::UpTo { max: 3, .. }));
        let codes: std::collections::BTreeSet<_> = languages
            .choices
            .iter()
            .map(|choice| choice.value)
            .collect();
        assert_eq!((languages.choices.len(), codes.len()), (54, 54));
    }

    #[test]
    fn the_app_connects_to_deepgram_with_a_ten_second_limit() {
        let deepgram = Deepgram::default();

        assert_eq!(deepgram.url, "wss://api.deepgram.com/v1/listen");
        assert_eq!(deepgram.connect_limit, Duration::from_secs(10));
    }
}
