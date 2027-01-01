//! Deepgram's voices against a local fake server.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

use std::sync::Mutex;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use micropop::secrets::ApiKey;
use micropop::services::{Failure, FailureKind};
use micropop::voice::deepgram::DeepgramVoice;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::{WebSocketStream, accept_hdr_async};

/// Only so that a broken test fails instead of hanging.
const PATIENCE: Duration = Duration::from_secs(5);
const END: &str = r#"{"type":"SpeechMetadata","speech_id":"dg_sp_1","audio_duration_ms":1}"#;

/// Has "Привіт" read by a server that says this, once it has been told to close. Returns what
/// the server was asked, what was heard, and how it ended.
async fn speak(replies: Vec<Message>) -> (Vec<String>, Vec<i16>, Result<(), Failure>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v2/speak", listener.local_addr().unwrap());
    let voice = DeepgramVoice::new(url, PATIENCE);
    let heard = Mutex::new(Vec::new());
    let key = ApiKey::new("secret");
    let speaking = voice.speak(&key, "Привіт", "flux-denys-uk", |samples| {
        heard.lock().unwrap().extend(samples);
    });
    let both = async { tokio::join!(speaking, serve(listener, replies)) };
    let (ended, asked) = timeout(PATIENCE, both).await.unwrap();
    (asked, heard.into_inner().unwrap(), ended)
}

#[allow(
    clippy::result_large_err,
    reason = "the handshake's callback has to return this type"
)]
async fn serve(listener: TcpListener, replies: Vec<Message>) -> Vec<String> {
    let (stream, _) = listener.accept().await.unwrap();
    let mut asked = Vec::new();
    let mut socket: WebSocketStream<TcpStream> =
        accept_hdr_async(stream, |request: &Request, response: Response| {
            let key = request.headers()["authorization"].to_str().unwrap();
            asked.push(format!("{} {key}", request.uri()));
            Ok(response)
        })
        .await
        .unwrap();
    while let Some(Ok(Message::Text(text))) = socket.next().await {
        asked.push(text.to_string());
        if text.contains("Close") {
            break;
        }
    }
    for reply in replies {
        socket.send(reply).await.unwrap();
    }
    asked
}

#[tokio::test]
async fn a_text_is_sent_and_its_audio_passed_on_in_order() {
    let (asked, heard, ended) = speak(vec![
        Message::text(r#"{"type":"Connected"}"#),
        Message::binary(vec![1, 0, 2, 0]),
        Message::text(r#"{"type":"SomethingNew"}"#),
        Message::binary(vec![255, 255]),
        Message::text(END),
    ])
    .await;
    assert_eq!(
        asked,
        [
            "/v2/speak?model=flux-denys-uk&encoding=linear16&sample_rate=24000 Token secret",
            r#"{"text":"Привіт","type":"Speak"}"#,
            r#"{"type":"Flush"}"#,
            r#"{"type":"Close"}"#,
        ]
    );
    assert_eq!(heard, [1, 2, -1]);
    assert_eq!(ended, Ok(()));
}

#[tokio::test]
async fn an_error_of_the_service_is_reported_without_the_text() {
    let error = r#"{"type":"Error","code":"DATA-0000","description":"Привіт"}"#;
    let (_, _, ended) = speak(vec![Message::text(error)]).await;
    let failure = ended.unwrap_err();
    assert_eq!(failure.kind, FailureKind::Service);
    assert!(!failure.message.contains("Привіт"));
}

#[tokio::test]
async fn a_connection_that_ends_early_is_no_end_of_the_text() {
    let (_, heard, ended) = speak(vec![Message::binary(vec![1, 0])]).await;
    assert_eq!(heard, [1]);
    assert_eq!(ended.unwrap_err().kind, FailureKind::Connection);
}
