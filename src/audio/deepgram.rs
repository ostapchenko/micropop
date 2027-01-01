//! Deepgram's live transcription.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::pin::pin;
use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Error, Message};

use crate::audio::{AudioEvent, AudioService, Input, Running};
use crate::config::deepgram::{CONNECT_LIMIT, LISTEN_MODEL, LISTEN_URL, MODELS_URL};
use crate::debug::debug_name_only;
use crate::deepgram::{Socket, connect, connection_lost, failure, get};
use crate::secrets::ApiKey;
use crate::services::{Choice, Failure, FailureKind, ModeText, OptionSpec};
use crate::settings::{OptionValues, chosen_model};

/// 10 s of 50 ms chunks: the audio that can wait for the connection.
const INPUT_CAPACITY: usize = 200;
const MAX_LANGUAGES: usize = 3;
const CLOSE_STREAM: &str = r#"{"type":"CloseStream"}"#;

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

const LANGUAGE: OptionSpec = OptionSpec {
    id: "languages",
    label: "Languages",
    max: MAX_LANGUAGES,
    none: ModeText {
        label: "Automatic",
        help: "Recognizes any language Deepgram knows, also mixed.",
    },
    together: Some(ModeText {
        label: "Mix up to 3",
        help: "For mixing languages in one dictation. Deepgram prefers the chosen ones but \
                   may still recognize others. With only one chosen, it recognizes nothing else.",
    }),
    one_at_a_time: ModeText {
        label: "One at a time, up to 3",
        help: "Only the language shown in the dictation pop-up is recognized. Switch it \
                   there; your last choice is remembered.",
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
    models_url: String,
    limit: Duration,
}

debug_name_only!(Deepgram);

impl Deepgram {
    /// The service that listens at `url` and lists its models at `models_url`, given up on if
    /// it does not answer within `limit`.
    #[must_use]
    pub fn new(url: String, models_url: String, limit: Duration) -> Deepgram {
        Deepgram {
            url,
            models_url,
            limit,
        }
    }
}

impl Default for Deepgram {
    fn default() -> Self {
        Self::new(LISTEN_URL.into(), MODELS_URL.into(), CONNECT_LIMIT)
    }
}

impl AudioService for Deepgram {
    fn id(&self) -> &'static str {
        "deepgram"
    }

    fn name(&self) -> &'static str {
        "Deepgram"
    }

    fn default_model(&self) -> Option<&'static str> {
        Some(LISTEN_MODEL)
    }

    fn models_help(&self) -> &'static str {
        "Suggested: nova-3, for every language below. Most others know only English. Only nova-3 \
         and nova-3-medical mix languages; the rest use your first one, or English."
    }

    fn models(&self, key: ApiKey) -> BoxFuture<'static, Result<Vec<String>, Failure>> {
        let (url, limit) = (self.models_url.clone(), self.limit);
        async move {
            let list = get(&url, &key, limit).await?;
            let list = serde_json::from_slice(&list).map_err(|_| {
                let message = "Deepgram sent a list that Micropop does not understand.";
                failure(FailureKind::Service, message)
            })?;
            Ok(listed(list))
        }
        .boxed()
    }

    fn options(&self) -> &'static [OptionSpec] {
        &[LANGUAGE]
    }

    fn listening_for(&self, options: &OptionValues, languages: &[String]) -> OptionValues {
        let code = |language: &String| {
            let wanted = match language.as_str() {
                "zh-TW" => "zh-CN",
                other => other,
            };
            LANGUAGES.iter().find(|known| known.value == wanted)
        };
        let codes: Option<Vec<String>> = languages
            .iter()
            .map(|language| code(language).map(|known| known.value.to_owned()))
            .collect();
        let mut options = options.clone();
        options.remove(&LANGUAGE.active_id());
        match codes {
            Some(codes) if (1..=MAX_LANGUAGES).contains(&codes.len()) => {
                options.insert(LANGUAGE.id.into(), codes);
            }
            // Leaving some out would make them harder to recognize than without any.
            Some(_) | None => {
                options.remove(LANGUAGE.id);
            }
        }
        options
    }

    fn check_key(&self, key: ApiKey) -> BoxFuture<'static, Result<(), Failure>> {
        let url = format!("{}?{}", self.url, listen_query(&OptionValues::new()));
        let limit = self.limit;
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
        let limit = self.limit;
        let model = model(options).to_owned();
        let (input, queued) = mpsc::channel(INPUT_CAPACITY);
        let (cancel, cancelled) = oneshot::channel();
        rt.spawn(async move {
            let session = async move {
                // Lent mutably to `transcribe`, because `on_event` is `Send` but not `Sync`.
                let mut on_event = on_event;
                let end = match connect(&url, &key, limit).await {
                    Ok(socket) => transcribe(socket, queued, &mut *on_event).await,
                    Err(failure) => Err(blame_model(failure, &model)),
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
    let model = model(options);
    let languages: Vec<&str> = LANGUAGE
        .chosen(options)
        .iter()
        .map(|language| language.value)
        .collect();
    let language = match (mixing(model), languages.as_slice()) {
        (_, [only]) | (Mixing::Never, [only, ..]) => format!("language={only}&endpointing=300"),
        (Mixing::Never, []) => "language=en&endpointing=300".to_owned(),
        (Mixing::WithHints, several @ [_, ..]) => format!(
            "language=multi&language_hint={}&endpointing=100",
            several.join("&language_hint=")
        ),
        (Mixing::WithHints | Mixing::Freely, _) => "language=multi&endpointing=100".to_owned(),
    };
    format!(
        "model={model}&encoding=linear16&sample_rate=16000&channels=1\
         &interim_results=true&smart_format=true&{language}"
    )
}

/// How a model takes the languages.
enum Mixing {
    /// Understands them mixed, and prefers the ones it is told.
    WithHints,
    /// Understands them mixed, whichever they are.
    Freely,
    /// Understands one in a session.
    Never,
}

fn mixing(model: &str) -> Mixing {
    match model {
        LISTEN_MODEL => Mixing::WithHints,
        "nova-3-medical" => Mixing::Freely,
        _ => Mixing::Never,
    }
}

/// The model to use. A typed name that could change the rest of the address is not used.
fn model(options: &OptionValues) -> &str {
    let is_safe = |model: &&str| {
        let mut characters = model.chars();
        characters.all(|one| one.is_ascii_alphanumeric() || "-_.".contains(one))
    };
    let chosen = chosen_model(options).map(short_name);
    let named = chosen.filter(|model| !model.is_empty());
    named.filter(is_safe).unwrap_or(LISTEN_MODEL)
}

/// Deepgram also knows `nova-3-general` as `nova-3`.
fn short_name(model: &str) -> &str {
    model.strip_suffix("-general").unwrap_or(model)
}

/// Adds what the owner can do if Deepgram refuses another model than the default one.
fn blame_model(mut failure: Failure, model: &str) -> Failure {
    if failure.kind == FailureKind::Service && model != LISTEN_MODEL {
        failure.message += " The model in Settings may not know your language.";
    }
    failure
}

#[derive(Deserialize)]
struct ModelsReply {
    stt: Vec<ListedModel>,
}

#[derive(Deserialize)]
struct ListedModel {
    canonical_name: String,
    architecture: String,
    streaming: bool,
}

/// The names of the models that can be used live, the newest first. Deepgram lists each one once
/// for every version and group of languages.
fn listed(reply: ModelsReply) -> Vec<String> {
    let usable = reply.stt.into_iter().filter(|model| {
        // The list also has experiments, and older models that are worse at everything.
        model.streaming && model.canonical_name.starts_with("nova-")
    });
    let names: BTreeSet<_> = usable
        .map(|model| {
            let name = short_name(&model.canonical_name).to_owned();
            (Reverse(model.architecture), name)
        })
        .collect();
    names.into_iter().map(|(_, name)| name).collect()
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
                Some(Reply::Metadata) if close_sent => return Ok(AudioEvent::Finished),
                Some(Reply::Error) => {
                    return Err(failure(FailureKind::Service, "Deepgram reported an error."));
                }
                // Before `CloseStream`, metadata is no answer to it.
                Some(Reply::Metadata | Reply::Unknown) => {}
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
    Metadata,
    Error,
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
    fn a_feature_can_listen_for_languages_of_its_own() {
        let saved = OptionValues::from([
            ("languages".into(), vec!["de".into(), "fr".into()]),
            ("languages.active".into(), vec!["de".into()]),
        ]);
        let listening = |languages: &[&str]| {
            let languages: Vec<_> = languages.iter().map(ToString::to_string).collect();
            listen_query(&Deepgram::default().listening_for(&saved, &languages))
        };
        assert!(listening(&["uk"]).contains("language=uk&"));
        assert!(listening(&["en", "uk"]).contains("hint=en&language_hint=uk&"));
        let any = query(&[]);
        assert_eq!(
            listening(&["en", "uk", "de", "fr"]),
            any,
            "too many for hints"
        );
        assert_eq!(listening(&["ka"]), any, "Deepgram does not know Georgian");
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
    fn a_model_gets_only_the_languages_it_can_take() {
        let query = |model: &str, languages: &[&str]| {
            let chosen = languages.iter().map(ToString::to_string).collect();
            let options = [
                ("model".into(), vec![model.into()]),
                ("languages".into(), chosen),
            ];
            listen_query(&OptionValues::from(options))
        };
        assert_eq!(
            query("nova-3-general", &["en", "uk"]),
            query("", &["en", "uk"])
        );
        let several = query("nova-3-medical", &["en", "de"]);
        assert!(several.starts_with("model=nova-3-medical&"), "{several}");
        assert!(several.contains("language=multi&endpointing"), "{several}");
        let first = query("nova-2", &["uk", "en"]);
        assert!(first.contains("language=uk&"), "{first}");
        assert!(query("nova-2", &[]).contains("language=en&"));
        assert_eq!(query("a&b=c", &[]), query("", &[]), "not a name");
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
    fn every_choice_is_offered_once_and_has_a_name() {
        for option in Deepgram::default().options() {
            let values: BTreeSet<_> = option.choices.iter().map(|one| one.value).collect();
            assert!(!values.is_empty(), "{}", option.id);
            assert_eq!(values.len(), option.choices.len(), "{}", option.id);
            assert!(option.choices.iter().all(|one| !one.label.is_empty()));
        }
    }
}
