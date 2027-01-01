//! Deepgram's Flux voices.

mod voices;

use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use objc2::MainThreadMarker;
use serde::Deserialize;
use serde_json::json;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;

use super::player::{Piece, play};
use super::{OnEnd, Reading, Script, VoiceService, Voices};
use crate::config::deepgram::{CONNECT_LIMIT, SPEAK_URL};
use crate::debug::debug_name_only;
use crate::deepgram::{connect, connection_lost, failure};
use crate::languages::base;
use crate::secrets::ApiKey;
use crate::services::{Failure, FailureKind};
use crate::settings::{OptionValues, audio_account};
use voices::VOICES;

/// Samples per second.
const RATE: u32 = 24_000;
/// The longest text in one message, in characters. Deepgram has a limit but does not say which.
const LONGEST: usize = 1_000;

/// The voice for a language: the chosen one, or else the first there is.
fn voice(language: &str, options: &OptionValues) -> Option<&'static str> {
    let language = match base(language) {
        "nb" | "nn" => "no",
        other => other,
    };
    let voices = VOICES.iter().find(|known| known.language == language)?;
    Some(voices.chosen(options)?.value)
}

/// Reads with Deepgram.
pub struct DeepgramVoice {
    url: String,
    connect_limit: Duration,
}

debug_name_only!(DeepgramVoice);

impl DeepgramVoice {
    /// The service at `url`, given up on if not connected within `connect_limit`.
    #[must_use]
    pub fn new(url: String, connect_limit: Duration) -> Self {
        Self { url, connect_limit }
    }

    /// Has a text spoken by this voice, and passes on the audio as it arrives: 16-bit mono with 24,000
    /// samples per second.
    ///
    /// # Errors
    /// If Deepgram can't be reached, or stops before the end.
    pub async fn speak(
        &self,
        key: &ApiKey,
        text: &str,
        voice: &str,
        on_audio: impl Fn(Vec<i16>),
    ) -> Result<(), Failure> {
        let url = format!(
            "{}?model={voice}&encoding=linear16&sample_rate={RATE}",
            self.url
        );
        let mut socket = connect(&url, key, self.connect_limit).await?;
        let speak = parts(text).map(|part| json!({"type": "Speak", "text": part}));
        let ending = ["Flush", "Close"].map(|name| json!({"type": name}));
        for message in speak.chain(ending) {
            let message = Message::text(message.to_string());
            socket.send(message).await.map_err(|_| connection_lost())?;
        }
        while let Some(Ok(message)) = socket.next().await {
            match message {
                Message::Binary(bytes) => on_audio(samples(&bytes)),
                // What can't be understood is ignored, so that new kinds of message do no harm.
                Message::Text(text) => match serde_json::from_str(&text) {
                    Ok(Reply::SpeechMetadata | Reply::SessionMetadata) => return Ok(()),
                    Ok(Reply::Error) => {
                        return Err(failure(
                            FailureKind::Service,
                            "Deepgram could not read this text.",
                        ));
                    }
                    Ok(Reply::Unknown) | Err(_) => {}
                },
                Message::Close(_) => break,
                _ => {}
            }
        }
        Err(connection_lost())
    }
}

impl Default for DeepgramVoice {
    fn default() -> Self {
        Self::new(SPEAK_URL.into(), CONNECT_LIMIT)
    }
}

impl VoiceService for DeepgramVoice {
    fn id(&self) -> &'static str {
        "deepgram"
    }

    fn name(&self) -> &'static str {
        "Deepgram"
    }

    fn help(&self) -> &'static str {
        "Sounds more natural. Each text you listen to is sent to Deepgram, which charges for it. \
         To save its key, choose Deepgram under Speech to Text for a moment. macOS reads the \
         languages that Deepgram has no voice for."
    }

    fn account(&self) -> Option<String> {
        // The same key as for listening.
        Some(audio_account("deepgram"))
    }

    fn speaks(&self, language: &str) -> bool {
        voice(language, &OptionValues::new()).is_some()
    }

    fn voices(&self) -> &'static [Voices] {
        VOICES
    }

    fn read(
        &self,
        _mtm: MainThreadMarker,
        rt: &Handle,
        key: ApiKey,
        script: Script,
        on_end: OnEnd,
    ) -> Reading {
        let (sender, pieces) = channel();
        let (cancel, cancelled) = oneshot::channel::<()>();
        let (failed, failure) = channel();
        thread::spawn(move || {
            let heard = play(&pieces, RATE);
            // Sent before the end, if at all.
            if let Some(result) = heard {
                on_end(failure.try_recv().map_or(result, Err));
            }
        });
        let service = Self::new(self.url.clone(), self.connect_limit);
        let (audio, voice) = (sender.clone(), voice(&script.language, &script.options));
        rt.spawn(async move {
            // The player is gone only if nobody listens any more.
            let on_audio = |samples| drop(audio.send(Piece::Samples(samples)));
            let speaking = async {
                let voice = voice.ok_or_else(|| {
                    let message = "Deepgram has no voice for this language.";
                    Failure {
                        kind: FailureKind::Service,
                        message: message.into(),
                    }
                })?;
                service.speak(&key, &script.text, voice, on_audio).await
            };
            tokio::select! {
                biased;
                _ = cancelled => {}
                spoken = speaking => {
                    if let Err(reason) = spoken {
                        let _ = failed.send(reason);
                    }
                    let _ = audio.send(Piece::End);
                }
            }
        });
        Reading::new(Playing {
            pieces: sender,
            _cancel: cancel,
        })
    }
}

struct Playing {
    pieces: Sender<Piece>,
    /// Never sent to: the request stops when this is dropped.
    _cancel: oneshot::Sender<()>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        // Fails only if everything has been played.
        let _ = self.pieces.send(Piece::Stop);
    }
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Reply {
    SpeechMetadata,
    SessionMetadata,
    Error,
    #[serde(other)]
    Unknown,
}

fn samples(bytes: &[u8]) -> Vec<i16> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect()
}

/// A text in parts that are short enough, split after spaces where there are any.
fn parts(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = rest
            .char_indices()
            .nth(LONGEST)
            .map_or(rest.len(), |(limit, _)| {
                let within = rest.get(..limit).unwrap_or(rest);
                within
                    .char_indices()
                    .rev()
                    .find(|(_, character)| character.is_whitespace())
                    .map_or(limit, |(place, space)| place + space.len_utf8())
            });
        let (part, left) = rest.split_at(end);
        rest = left;
        Some(part)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_split_after_a_space_and_nothing_is_lost() {
        let text = "слово ".repeat(700);
        let split: Vec<_> = parts(&text).collect();
        assert!(split.len() > 1);
        assert_eq!(split.concat(), text);
        for part in &split {
            assert!(part.chars().count() <= LONGEST && part.ends_with(' '));
        }
        let unbroken = "字".repeat(LONGEST + 1);
        assert_eq!(parts(&unbroken).count(), 2);
        assert_eq!(parts("").count(), 0);
    }

    #[test]
    fn regions_and_other_names_of_a_language_have_its_voice() {
        let voice = |language| voice(language, &OptionValues::new());
        assert_eq!(voice("uk"), Some("flux-denys-uk"));
        assert_eq!(voice("en-GB"), voice("en"));
        assert_eq!(voice("nb"), voice("no"));
        assert_eq!(voice("zh-Hans"), voice("zh"));
        assert_eq!(voice("he"), None);
    }

    #[test]
    fn a_language_is_read_by_the_voice_chosen_for_it() {
        let chosen = |voice: &str| OptionValues::from([("es".into(), vec![voice.into()])]);
        let options = chosen("flux-martin-es");
        assert_eq!(voice("es-MX", &options), Some("flux-martin-es"));
        assert_eq!(voice("en", &options), Some("flux-sienna-en"));
        assert_eq!(voice("es", &chosen("gone")), Some("flux-aina-es"));
    }

    #[test]
    fn every_voice_speaks_the_language_it_is_listed_for() {
        for voices in VOICES {
            assert!(!voices.choices.is_empty(), "{}", voices.name);
            for voice in voices.choices {
                let ending = format!("-{}", voices.language);
                assert!(voice.value.ends_with(&ending), "{}", voice.value);
            }
        }
    }
}
