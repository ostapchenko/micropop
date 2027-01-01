//! The Deepgram service against a local fake server.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use micropop::audio::deepgram::Deepgram;
use micropop::audio::{AudioEvent, AudioService, Input, Running};
use micropop::secrets::ApiKey;
use micropop::services::{Failure, FailureKind};
use micropop::settings::OptionValues;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::{WebSocketStream, accept_async, accept_hdr_async};

const KEY: &str = "secret-key-123";
const CONNECT_LIMIT: Duration = Duration::from_millis(200);
/// Only so that a broken test fails instead of hanging.
const PATIENCE: Duration = Duration::from_secs(5);
const CLOSE_STREAM: &str = r#"{"type":"CloseStream"}"#;
const METADATA: &str = r#"{"type":"Metadata","request_id":"1"}"#;

type Server = WebSocketStream<TcpStream>;

/// A server that answers, so the limit is generous: a busy machine must not fail a test.
async fn listen() -> (TcpListener, Deepgram) {
    listen_within(PATIENCE).await
}

async fn listen_within(limit: Duration) -> (TcpListener, Deepgram) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("ws://{address}/v1/listen");
    let models = format!("http://{address}/v1/models");
    (listener, Deepgram::new(url, models, limit))
}

fn start(service: &Deepgram, key: &str) -> (Running, UnboundedReceiver<AudioEvent>) {
    start_with(service, key, &OptionValues::new())
}

fn start_with(
    service: &Deepgram,
    key: &str,
    options: &OptionValues,
) -> (Running, UnboundedReceiver<AudioEvent>) {
    let (events, received) = unbounded_channel();
    let running = service.start(
        &Handle::current(),
        ApiKey::new(key),
        options,
        Box::new(move |event| {
            // The test may have stopped listening already.
            let _ = events.send(event);
        }),
    );
    (running, received)
}

async fn accept(listener: &TcpListener) -> Server {
    let (stream, _) = timeout(PATIENCE, listener.accept()).await.unwrap().unwrap();
    accept_async(stream).await.unwrap()
}

/// Answers the handshake with a plain HTTP status instead of a WebSocket.
async fn refuse(listener: &TcpListener, status: &str) {
    reply(listener, status, "").await;
}

/// Answers a plain HTTP request with this, and returns what was asked.
async fn reply(listener: &TcpListener, status: &str, body: &str) -> String {
    let (mut stream, _) = timeout(PATIENCE, listener.accept()).await.unwrap().unwrap();
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(stream.read_u8().await.unwrap());
    }
    let length = body.len();
    let response = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n{body}");
    stream.write_all(response.as_bytes()).await.unwrap();
    String::from_utf8(request).unwrap()
}

async fn next(events: &mut UnboundedReceiver<AudioEvent>) -> Option<AudioEvent> {
    timeout(PATIENCE, events.recv()).await.unwrap()
}

async fn received(server: &mut Server) -> Message {
    timeout(PATIENCE, server.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

/// Waits until the client has closed or dropped the connection.
async fn gone(server: &mut Server) {
    let end = async { while let Some(Ok(_)) = server.next().await {} };
    timeout(PATIENCE, end).await.unwrap();
}

async fn say(server: &mut Server, text: &str) {
    server.send(Message::text(text)).await.unwrap();
}

fn results(is_final: bool, transcript: &str) -> String {
    format!(
        r#"{{"type":"Results","is_final":{is_final},"channel":{{"alternatives":[{{"transcript":"{transcript}"}}]}}}}"#
    )
}

fn check(failure: &Failure, kind: FailureKind) {
    assert_eq!(failure.kind, kind, "{failure}");
    assert_ne!(failure.message, "");
    assert!(!failure.message.contains(KEY), "{failure}");
}

/// Expects a failure of this kind, and nothing after it.
async fn fails(events: &mut UnboundedReceiver<AudioEvent>, kind: FailureKind) -> Failure {
    let Some(AudioEvent::Failed(failure)) = next(events).await else {
        panic!("expected a failure");
    };
    check(&failure, kind);
    assert_eq!(next(events).await, None);
    failure
}

#[tokio::test]
async fn connects_with_the_key_and_the_listen_query() {
    let (listener, service) = listen().await;
    let chosen = OptionValues::from([("languages".into(), vec!["en".into(), "uk".into()])]);
    let (_running, _events) = start_with(&service, KEY, &chosen);
    let (stream, _) = listener.accept().await.unwrap();

    let mut seen = None;
    let _server = accept_hdr_async(stream, |request: &Request, response: Response| {
        seen = Some((
            request.uri().to_string(),
            request.headers()["authorization"].clone(),
        ));
        Ok(response)
    })
    .await
    .unwrap();

    let (uri, authorization) = seen.unwrap();
    assert!(
        uri.starts_with("/v1/listen?model=nova-3&encoding=linear16"),
        "{uri}"
    );
    assert!(
        uri.contains("language=multi&language_hint=en&language_hint=uk"),
        "{uri}"
    );
    assert_eq!(authorization, format!("Token {KEY}").as_str());
}

#[tokio::test]
async fn results_arrive_as_interim_and_final_events_in_order() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);
    let mut server = accept(&listener).await;

    say(&mut server, &results(false, "hel")).await;
    say(&mut server, &results(true, "Hello.")).await;
    say(&mut server, &results(false, "the")).await;

    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Interim("hel".into()))
    );
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Final("Hello.".into()))
    );
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Interim("the".into()))
    );
}

#[tokio::test]
async fn an_empty_interim_is_skipped_and_an_empty_final_is_forwarded() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);
    let mut server = accept(&listener).await;

    say(&mut server, &results(false, "")).await;
    say(&mut server, &results(true, "")).await;

    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Final(String::new()))
    );
}

#[tokio::test]
async fn unknown_and_malformed_messages_are_ignored() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);
    let mut server = accept(&listener).await;

    for message in [
        r#"{"type":"SpeechStarted","channel":[0,1]}"#,
        r#"{"type":"Results"}"#,
        r#"{"no":"type"}"#,
        "not JSON",
    ] {
        say(&mut server, message).await;
    }
    server.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    say(&mut server, &results(true, "still here")).await;

    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Final("still here".into()))
    );
}

#[tokio::test]
async fn audio_and_finish_queued_before_connecting_arrive_complete_and_in_order() {
    let (listener, service) = listen().await;
    let (running, _events) = start(&service, KEY);
    // 10 s of 50 ms chunks can wait for the connection.
    assert_eq!(running.input.max_capacity(), 200);
    for chunk in [vec![1, -2], vec![0x0304], vec![i16::MIN, i16::MAX]] {
        running.input.try_send(Input::Audio(chunk)).unwrap();
    }
    running.input.try_send(Input::Finish).unwrap();

    let mut server = accept(&listener).await;

    assert_eq!(
        received(&mut server).await,
        Message::binary(vec![1, 0, 0xfe, 0xff])
    );
    assert_eq!(received(&mut server).await, Message::binary(vec![4, 3]));
    assert_eq!(
        received(&mut server).await,
        Message::binary(vec![0, 0x80, 0xff, 0x7f])
    );
    assert_eq!(received(&mut server).await, Message::text(CLOSE_STREAM));
}

#[tokio::test]
async fn an_empty_chunk_is_not_sent_because_deepgram_reads_it_as_the_end() {
    let (listener, service) = listen().await;
    let (running, _events) = start(&service, KEY);
    running.input.try_send(Input::Audio(Vec::new())).unwrap();
    running.input.try_send(Input::Finish).unwrap();

    let mut server = accept(&listener).await;

    assert_eq!(received(&mut server).await, Message::text(CLOSE_STREAM));
}

#[tokio::test]
async fn dropping_the_input_sender_finishes_the_session() {
    let (listener, service) = listen().await;
    let (mut running, mut events) = start(&service, KEY);
    running.input.try_send(Input::Audio(vec![1])).unwrap();
    running.input = tokio::sync::mpsc::channel(1).0;

    let mut server = accept(&listener).await;

    assert_eq!(received(&mut server).await, Message::binary(vec![1, 0]));
    assert_eq!(received(&mut server).await, Message::text(CLOSE_STREAM));
    say(&mut server, METADATA).await;
    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(next(&mut events).await, Some(AudioEvent::Finished));
}

#[tokio::test]
async fn metadata_finishes_the_session_and_nothing_follows() {
    let (listener, service) = listen().await;
    let (running, mut events) = start(&service, KEY);
    running.input.try_send(Input::Finish).unwrap();
    let mut server = accept(&listener).await;
    assert_eq!(received(&mut server).await, Message::text(CLOSE_STREAM));

    say(&mut server, &results(true, "last words")).await;
    say(&mut server, METADATA).await;
    say(&mut server, &results(true, "too late")).await;

    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Final("last words".into()))
    );
    assert_eq!(next(&mut events).await, Some(AudioEvent::Finished));
    assert_eq!(next(&mut events).await, None);
}

#[tokio::test]
async fn a_connection_lost_after_close_stream_is_cut_off() {
    let (listener, service) = listen().await;
    let (running, mut events) = start(&service, KEY);
    running.input.try_send(Input::Finish).unwrap();
    let mut server = accept(&listener).await;
    assert_eq!(received(&mut server).await, Message::text(CLOSE_STREAM));

    say(&mut server, &results(true, "last words")).await;
    drop(server);

    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Final("last words".into()))
    );
    assert_eq!(next(&mut events).await, Some(AudioEvent::CutOff));
    assert_eq!(next(&mut events).await, None);
}

#[tokio::test]
async fn a_close_frame_after_close_stream_is_cut_off() {
    let (listener, service) = listen().await;
    let (running, mut events) = start(&service, KEY);
    running.input.try_send(Input::Finish).unwrap();
    let mut server = accept(&listener).await;
    assert_eq!(received(&mut server).await, Message::text(CLOSE_STREAM));

    server.close(None).await.unwrap();

    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(next(&mut events).await, Some(AudioEvent::CutOff));
    assert_eq!(next(&mut events).await, None);
}

#[tokio::test]
async fn a_connection_lost_before_finish_is_a_connection_failure() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);
    let server = accept(&listener).await;
    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));

    drop(server);

    fails(&mut events, FailureKind::Connection).await;
}

#[tokio::test]
async fn a_close_frame_before_finish_is_a_connection_failure() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);
    let mut server = accept(&listener).await;
    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));

    server.close(None).await.unwrap();

    fails(&mut events, FailureKind::Connection).await;
}

#[tokio::test]
async fn metadata_before_finish_does_not_hide_that_the_connection_is_lost() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);
    let mut server = accept(&listener).await;
    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));

    say(&mut server, METADATA).await;
    server.close(None).await.unwrap();

    fails(&mut events, FailureKind::Connection).await;
}

#[tokio::test]
async fn results_arrive_while_audio_is_stuck_being_sent() {
    let (listener, service) = listen().await;
    let (running, mut events) = start(&service, KEY);
    // Far more than the socket buffers hold, and the server never reads it.
    for _ in 0..100 {
        running
            .input
            .try_send(Input::Audio(vec![0; 100_000]))
            .unwrap();
    }
    let mut server = accept(&listener).await;

    say(&mut server, &results(false, "hello")).await;

    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));
    assert_eq!(
        next(&mut events).await,
        Some(AudioEvent::Interim("hello".into()))
    );
}

#[tokio::test]
async fn an_error_message_is_a_service_failure_without_the_server_text() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);
    let mut server = accept(&listener).await;
    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));

    say(
        &mut server,
        r#"{"type":"Error","description":"echoed words"}"#,
    )
    .await;

    let failure = fails(&mut events, FailureKind::Service).await;
    assert!(!failure.message.contains("echoed"), "{failure}");
}

#[tokio::test]
async fn a_refused_key_is_rejected() {
    for status in ["401 Unauthorized", "403 Forbidden"] {
        let (listener, service) = listen().await;
        let (_running, mut events) = start(&service, KEY);

        refuse(&listener, status).await;

        fails(&mut events, FailureKind::KeyRejected).await;
    }
}

#[tokio::test]
async fn another_refusal_is_a_service_failure_with_the_status() {
    let (listener, service) = listen().await;
    let (_running, mut events) = start(&service, KEY);

    refuse(&listener, "503 Service Unavailable").await;

    let failure = fails(&mut events, FailureKind::Service).await;
    assert!(failure.message.contains("503"), "{failure}");
}

#[tokio::test]
async fn a_key_that_cannot_be_sent_is_rejected() {
    let (_listener, service) = listen().await;
    for key in ["line\nbreak", "clé"] {
        let (_running, mut events) = start(&service, key);

        fails(&mut events, FailureKind::KeyRejected).await;
        let failure = service.check_key(ApiKey::new(key)).await.unwrap_err();
        check(&failure, FailureKind::KeyRejected);
    }
}

#[tokio::test]
async fn a_server_that_never_answers_is_a_connection_failure() {
    // The listener is never asked to accept, so the handshake gets no answer.
    let (_listener, service) = listen_within(CONNECT_LIMIT).await;
    let (_running, mut events) = start(&service, KEY);

    fails(&mut events, FailureKind::Connection).await;
}

#[tokio::test]
async fn dropping_running_closes_the_connection_and_reports_nothing() {
    let (listener, service) = listen().await;
    let (running, mut events) = start(&service, KEY);
    let mut server = accept(&listener).await;
    assert_eq!(next(&mut events).await, Some(AudioEvent::Ready));

    drop(running);

    gone(&mut server).await;
    assert_eq!(next(&mut events).await, None);
}

#[tokio::test]
async fn a_key_check_succeeds_once_connected() {
    let (listener, service) = listen().await;
    let server = tokio::spawn(async move { accept(&listener).await });

    assert_eq!(service.check_key(ApiKey::new(KEY)).await, Ok(()));
    server.await.unwrap();
}

#[tokio::test]
async fn a_key_check_reports_a_rejected_key() {
    let (listener, service) = listen().await;
    let server = tokio::spawn(async move { refuse(&listener, "401 Unauthorized").await });

    let failure = service.check_key(ApiKey::new(KEY)).await.unwrap_err();

    check(&failure, FailureKind::KeyRejected);
    server.await.unwrap();
}

#[tokio::test]
async fn a_key_check_gives_up_at_the_connect_limit() {
    let (_listener, service) = listen_within(CONNECT_LIMIT).await;

    let failure = timeout(PATIENCE, service.check_key(ApiKey::new(KEY)))
        .await
        .unwrap()
        .unwrap_err();

    check(&failure, FailureKind::Connection);
}

#[tokio::test]
async fn live_models_are_listed_once_with_the_newest_first() {
    let (listener, service) = listen().await;
    let model = |name: &str, family: &str, streaming: bool| {
        format!(
            r#"{{"name":"x","canonical_name":"{name}","architecture":"{family}","languages":["en"],"streaming":{streaming}}}"#
        )
    };
    let models = [
        model("nova-2-meeting", "nova-2", true),
        model("nova-3-medical", "nova-3", true),
        model("nova-3-general", "nova-3", true),
        model("nova-3-general", "nova-3", true),
        model("nova-3-recorded", "nova-3", false),
        model("phoneme", "unknown", true),
    ];
    let body = format!(r#"{{"stt":[{}],"tts":[]}}"#, models.join(","));

    let asked = service.models(ApiKey::new(KEY));
    let (found, request) = tokio::join!(asked, reply(&listener, "200 OK", &body));

    assert_eq!(
        found.unwrap(),
        ["nova-3", "nova-3-medical", "nova-2-meeting"]
    );
    assert!(request.starts_with("GET /v1/models HTTP/1.1\r\n"));
    let header = format!("Authorization: Token {KEY}\r\n");
    assert!(request.contains(&header), "the key is sent");
}

#[tokio::test]
async fn models_that_cannot_be_listed_are_explained() {
    for (status, body, kind) in [
        ("401 Unauthorized", "", FailureKind::KeyRejected),
        ("503 Service Unavailable", "", FailureKind::Service),
        ("200 OK", "<html>", FailureKind::Service),
    ] {
        let (listener, service) = listen().await;
        let asked = service.models(ApiKey::new(KEY));
        let (found, _) = tokio::join!(asked, reply(&listener, status, body));
        check(&found.unwrap_err(), kind);
    }

    let (listener, service) = listen_within(CONNECT_LIMIT).await;
    let asked = timeout(PATIENCE, service.models(ApiKey::new(KEY)));
    let failure = asked.await.unwrap().unwrap_err();
    check(&failure, FailureKind::Connection);
    assert!(failure.message.contains("in time"), "{failure}");
    drop(listener);

    let (_, service) = listen().await;
    let failure = service.models(ApiKey::new(KEY)).await.unwrap_err();
    check(&failure, FailureKind::Connection);
}

#[tokio::test]
async fn a_refusal_points_to_the_model_if_it_is_not_the_default_one() {
    for (model, points) in [("nova-3", false), ("nova-2-medical", true)] {
        let (listener, service) = listen().await;
        let options = OptionValues::from([("model".into(), vec![model.into()])]);
        let (_running, mut events) = start_with(&service, KEY, &options);

        refuse(&listener, "400 Bad Request").await;

        let failure = fails(&mut events, FailureKind::Service).await;
        assert_eq!(failure.message.contains("model"), points, "{failure}");
    }
}
