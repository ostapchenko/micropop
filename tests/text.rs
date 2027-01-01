//! The text providers against a local fake server.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "helpers of a test binary may fail the test, like the tests themselves"
)]

use std::time::Duration;

use micropop::secrets::ApiKey;
use micropop::services::{Failure, FailureKind};
use micropop::text::{
    Claude, Message, Ollama, OpenAi, Request, Role, Sending, TextEvent, TextService,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;

const KEY: &str = "secret-key-123";
/// Only so that a broken test fails instead of hanging.
const PATIENCE: Duration = Duration::from_secs(5);

/// What the service asked for.
struct Asked {
    /// The request line and headers, in lower case.
    head: String,
    body: Value,
}

async fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    (listener, address)
}

async fn accept(listener: &TcpListener) -> (TcpStream, Asked) {
    let (mut stream, _) = timeout(PATIENCE, listener.accept()).await.unwrap().unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    let head = String::from_utf8(head).unwrap().to_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (stream, Asked { head, body })
}

/// Starts an answer of unknown length, which ends with the connection.
async fn begin(stream: &mut TcpStream, kind: &str) {
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
}

async fn say(stream: &mut TcpStream, event: &Value) {
    let name = event["type"].as_str().unwrap();
    let text = format!("event: {name}\ndata: {event}\n\n");
    stream.write_all(text.as_bytes()).await.unwrap();
}

async fn reply(stream: &mut TcpStream, status: &str, body: &Value) {
    let body = body.to_string();
    let length = body.len();
    let text = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    );
    stream.write_all(text.as_bytes()).await.unwrap();
}

fn message(role: Role, text: &str) -> Message {
    Message {
        role,
        text: text.into(),
        complete: true,
    }
}

fn send(service: &dyn TextService, model: &str) -> (Sending, UnboundedReceiver<TextEvent>) {
    let (events, received) = unbounded_channel();
    let request = Request {
        model: model.into(),
        instructions: "Be brief.".into(),
        messages: vec![
            message(Role::User, "first"),
            message(Role::Assistant, "edited answer"),
            message(Role::User, "second"),
        ],
    };
    let sending = service.send(
        &Handle::current(),
        ApiKey::new(KEY),
        request,
        Box::new(move |event| {
            // The test may have stopped listening already.
            let _ = events.send(event);
        }),
    );
    (sending, received)
}

async fn next(events: &mut UnboundedReceiver<TextEvent>) -> Option<TextEvent> {
    timeout(PATIENCE, events.recv()).await.unwrap()
}

/// All the text up to the end, and how it ended.
async fn whole(events: &mut UnboundedReceiver<TextEvent>) -> (String, TextEvent) {
    let mut text = String::new();
    loop {
        match next(events).await.unwrap() {
            TextEvent::Piece(piece) => text += &piece,
            end => {
                assert_eq!(next(events).await, None, "nothing follows the end");
                return (text, end);
            }
        }
    }
}

fn check(failure: &Failure, kind: FailureKind) {
    assert_eq!(failure.kind, kind, "{failure}");
    assert!(!failure.message.contains(KEY), "{failure}");
    assert!(!failure.message.contains("edited answer"), "{failure}");
}

fn expect_failure(end: TextEvent, kind: FailureKind) -> Failure {
    let TextEvent::Failed(failure) = end else {
        panic!("expected a failure, got {end:?}");
    };
    check(&failure, kind);
    failure
}

fn claude_start() -> [Value; 2] {
    [
        json!({"type": "message_start", "message": {
            "id": "msg_1", "type": "message", "role": "assistant", "content": [],
            "model": "claude-opus-5-6", "stop_reason": null, "stop_sequence": null,
            "usage": {"input_tokens": 1, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0,
            "content_block": {"type": "text", "text": ""}}),
    ]
}

fn claude_text(text: &str) -> Value {
    json!({"type": "content_block_delta", "index": 0,
        "delta": {"type": "text_delta", "text": text}})
}

fn claude_end(reason: &str) -> [Value; 3] {
    [
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": reason, "stop_sequence": null},
            "usage": {"output_tokens": 5}}),
        json!({"type": "message_stop"}),
    ]
}

/// What Claude answers with this text and this reason to stop.
async fn claude_answers(text: &str, reason: &str) -> (String, TextEvent, Asked) {
    let (listener, address) = listen().await;
    let (_sending, mut events) = send(&Claude::new(address), "claude-opus-5-6");
    let (mut stream, asked) = accept(&listener).await;
    begin(&mut stream, "text/event-stream").await;
    let pieces = text.split_inclusive(' ').map(claude_text);
    for event in claude_start()
        .into_iter()
        .chain(pieces)
        .chain(claude_end(reason))
    {
        say(&mut stream, &event).await;
    }
    drop(stream);
    let (text, end) = whole(&mut events).await;
    (text, end, asked)
}

#[tokio::test]
async fn claude_gets_the_whole_conversation_and_streams_its_answer() {
    let (text, end, asked) = claude_answers("Hello there", "end_turn").await;

    assert_eq!((text.as_str(), end), ("Hello there", TextEvent::Finished));
    assert!(asked.head.starts_with("post /v1/messages "));
    assert!(asked.head.contains(&format!("x-api-key: {KEY}")));
    assert_eq!(asked.body["model"], "claude-opus-5-6");
    assert_eq!(asked.body["max_tokens"], 32_000);
    assert_eq!(asked.body["stream"], true);
    assert!(asked.body["system"].to_string().contains("Be brief."));
    let messages = asked.body["messages"].as_array().unwrap();
    let roles: Vec<_> = messages.iter().map(|one| &one["role"]).collect();
    assert_eq!(roles, ["user", "assistant", "user"]);
    assert!(messages[1].to_string().contains("edited answer"));
    assert!(messages[2].to_string().contains("second"));
    assert_eq!(asked.body.get("tools"), None);
}

#[tokio::test]
async fn an_answer_cut_short_by_its_length_is_a_failure_that_says_so() {
    let (text, end, _) = claude_answers("Hello there", "max_tokens").await;
    assert_eq!(text, "Hello there");
    let failure = expect_failure(end, FailureKind::Service);
    assert!(failure.message.contains("too long"), "{failure}");
}

#[tokio::test]
async fn a_refusal_is_a_failure_that_says_so() {
    let (_, end, _) = claude_answers("", "refusal").await;
    let failure = expect_failure(end, FailureKind::Service);
    assert!(failure.message.contains("declined"), "{failure}");
}

#[tokio::test]
async fn a_dropped_connection_is_a_failure_and_the_text_before_it_arrives() {
    let (listener, address) = listen().await;
    let (_sending, mut events) = send(&Claude::new(address), "claude-opus-5-6");
    let (mut stream, _) = accept(&listener).await;
    begin(&mut stream, "text/event-stream").await;
    for event in claude_start() {
        say(&mut stream, &event).await;
    }
    say(&mut stream, &claude_text("Hello")).await;
    drop(stream);

    let (text, end) = whole(&mut events).await;

    assert_eq!(text, "Hello");
    expect_failure(end, FailureKind::Connection);
}

#[tokio::test]
async fn dropping_the_handle_closes_the_connection_and_reports_nothing_more() {
    let (listener, address) = listen().await;
    let (sending, mut events) = send(&Claude::new(address), "claude-opus-5-6");
    let (mut stream, _) = accept(&listener).await;
    begin(&mut stream, "text/event-stream").await;
    for event in claude_start() {
        say(&mut stream, &event).await;
    }
    say(&mut stream, &claude_text("Hello")).await;
    assert_eq!(
        next(&mut events).await,
        Some(TextEvent::Piece("Hello".into()))
    );

    drop(sending);

    assert_eq!(next(&mut events).await, None);
    let closed = timeout(PATIENCE, stream.read(&mut [0; 1])).await.unwrap();
    assert!(matches!(closed, Ok(0) | Err(_)));
}

#[tokio::test]
async fn a_rejected_key_is_told_apart_and_not_repeated() {
    let body = json!({"type": "error", "error": {
        "type": "authentication_error", "message": format!("invalid key {KEY}")}});
    for claude in [true, false] {
        let (listener, address) = listen().await;
        let service: Box<dyn TextService> = if claude {
            Box::new(Claude::new(address))
        } else {
            Box::new(OpenAi::new(address))
        };
        let (_sending, mut events) = send(&*service, "any");
        let (mut stream, _) = accept(&listener).await;
        reply(&mut stream, "401 Unauthorized", &body).await;
        let (_, end) = whole(&mut events).await;
        expect_failure(end, FailureKind::KeyRejected);

        let key = service.check_key(ApiKey::new(KEY));
        let (checked, ()) = tokio::join!(key, async {
            let (mut stream, _) = accept(&listener).await;
            reply(&mut stream, "401 Unauthorized", &body).await;
        });
        check(&checked.unwrap_err(), FailureKind::KeyRejected);
    }
}

#[tokio::test]
async fn a_service_s_own_explanation_is_shown_and_nothing_is_sent_again() {
    let (listener, address) = listen().await;
    let (_sending, mut events) = send(&Claude::new(address), "any");
    let (mut stream, _) = accept(&listener).await;
    let body = json!({"type": "error", "error": {
        "type": "overloaded_error", "message": "Overloaded"}});
    reply(&mut stream, "529 Overloaded", &body).await;

    let (_, end) = whole(&mut events).await;

    let failure = expect_failure(end, FailureKind::Service);
    assert!(failure.message.contains("Overloaded"), "{failure}");
    let again = timeout(Duration::from_millis(200), listener.accept()).await;
    assert!(again.is_err(), "sent again by itself");
}

#[tokio::test]
async fn an_unreachable_service_is_a_connection_failure() {
    // Nothing listens on this port.
    let address = || "http://127.0.0.1:1".to_owned();
    let (_sending, mut events) = send(&Claude::new(address()), "any");
    expect_failure(whole(&mut events).await.1, FailureKind::Connection);

    let (_sending, mut events) = send(&Ollama::new(address()), "any");
    let failure = expect_failure(whole(&mut events).await.1, FailureKind::Connection);
    assert!(failure.message.contains("running"), "{failure}");
}

#[tokio::test]
async fn openai_is_asked_not_to_keep_the_answer() {
    let (listener, address) = listen().await;
    let (_sending, mut events) = send(&OpenAi::new(address), "gpt-5.6");
    let (mut stream, asked) = accept(&listener).await;
    begin(&mut stream, "text/event-stream").await;
    let item = json!({"type": "message", "id": "m", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": "Hello", "annotations": []}]});
    let response = |status: &str, output: Value| {
        json!({"id": "r", "object": "response", "created_at": 1, "status": status,
            "model": "gpt-5.6", "output": output,
            "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}})
    };
    for event in [
        json!({"type": "response.created", "sequence_number": 0,
            "response": response("in_progress", json!([]))}),
        json!({"type": "response.output_item.added", "sequence_number": 1, "output_index": 0,
            "item": {"type": "message", "id": "m", "role": "assistant",
                "status": "in_progress", "content": []}}),
        json!({"type": "response.content_part.added", "sequence_number": 2, "item_id": "m",
            "output_index": 0, "content_index": 0,
            "part": {"type": "output_text", "text": "", "annotations": []}}),
        json!({"type": "response.output_text.delta", "sequence_number": 3, "item_id": "m",
            "output_index": 0, "content_index": 0, "delta": "Hello"}),
        json!({"type": "response.output_text.done", "sequence_number": 4, "item_id": "m",
            "output_index": 0, "content_index": 0, "text": "Hello"}),
        json!({"type": "response.output_item.done", "sequence_number": 5, "output_index": 0,
            "item": item.clone()}),
        json!({"type": "response.completed", "sequence_number": 6,
            "response": response("completed", json!([item]))}),
    ] {
        say(&mut stream, &event).await;
    }
    drop(stream);

    let (text, end) = whole(&mut events).await;

    assert_eq!((text.as_str(), end), ("Hello", TextEvent::Finished));
    assert!(asked.head.starts_with("post /responses "));
    assert!(asked.head.contains(&format!("authorization: bearer {KEY}")));
    assert_eq!(asked.body["store"], false);
    assert!(asked.body.to_string().contains("Be brief."));
    assert!(asked.body["input"].to_string().contains("edited answer"));
}

#[tokio::test]
async fn ollama_answers_without_a_key() {
    let (listener, address) = listen().await;
    let (_sending, mut events) = send(&Ollama::new(address), "gemma4");
    let (mut stream, asked) = accept(&listener).await;
    begin(&mut stream, "application/x-ndjson").await;
    for (text, done) in [("Hel", false), ("lo", false), ("", true)] {
        let mut line = json!({"model": "gemma4", "created_at": "2027-01-01T00:00:00Z",
            "message": {"role": "assistant", "content": text}, "done": done});
        if done {
            line["done_reason"] = "stop".into();
        }
        let line = format!("{line}\n");
        stream.write_all(line.as_bytes()).await.unwrap();
    }
    drop(stream);

    let (text, end) = whole(&mut events).await;

    assert_eq!((text.as_str(), end), ("Hello", TextEvent::Finished));
    assert!(asked.head.starts_with("post /api/chat "));
    assert!(!asked.head.contains(KEY));
    assert!(!asked.head.contains("authorization"));
}

#[tokio::test]
async fn models_are_listed_by_id() {
    let (listener, address) = listen().await;
    let service = Ollama::new(address);
    let (listed, ()) = tokio::join!(service.models(ApiKey::new("")), async {
        let (mut stream, asked) = accept(&listener).await;
        assert!(asked.head.starts_with("get /api/tags "));
        let body = json!({"models": [
            {"name": "qwen3:4b", "model": "qwen3:4b"}, {"name": "gemma4", "model": "gemma4"}]});
        reply(&mut stream, "200 OK", &body).await;
    });
    assert_eq!(listed.unwrap(), ["gemma4", "qwen3:4b"]);

    let (listener, address) = listen().await;
    let service = Claude::new(address);
    let (listed, ()) = tokio::join!(service.models(ApiKey::new(KEY)), async {
        let (mut stream, asked) = accept(&listener).await;
        assert!(asked.head.starts_with("get /v1/models"));
        let body = json!({"data": [{"type": "model", "id": "claude-opus-5-6",
            "display_name": "Claude Opus 5.6", "created_at": "2026-12-01T00:00:00Z"}],
            "has_more": false, "first_id": null, "last_id": null});
        reply(&mut stream, "200 OK", &body).await;
    });
    assert_eq!(listed.unwrap(), ["claude-opus-5-6"]);
}
