//! The connection to Deepgram, for everything it is asked.

use std::time::Duration;

use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Error;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::http::{self, NoReply};
use crate::secrets::ApiKey;
use crate::services::{Failure, FailureKind};

/// An open connection.
pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Opens the connection, within `limit` for everything up to the WebSocket handshake.
pub(crate) async fn connect(url: &str, key: &ApiKey, limit: Duration) -> Result<Socket, Failure> {
    let mut request = url
        .into_client_request()
        .map_err(|_| unreachable_service())?;
    let mut authorization = authorization(key)?;
    authorization.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, authorization);

    match tokio::time::timeout(limit, connect_async(request)).await {
        Ok(Ok((socket, _))) => Ok(socket),
        Ok(Err(Error::Http(response))) => Err(refused(response.status().as_u16())),
        Ok(Err(_)) => Err(unreachable_service()),
        Err(_) => Err(too_slow()),
    }
}

/// Gets what is at `url`, within `limit`.
pub(crate) async fn get(url: &str, key: &ApiKey, limit: Duration) -> Result<Vec<u8>, Failure> {
    let authorization = authorization(key)?;
    let authorization = authorization.to_str().map_err(|_| key_rejected())?;
    match http::get(url, authorization, limit).await {
        Ok(reply) if reply.status == 200 => Ok(reply.body),
        Ok(reply) => Err(refused(reply.status)),
        Err(NoReply::TimedOut) => Err(too_slow()),
        Err(NoReply::Unreachable) => Err(unreachable_service()),
    }
}

/// The header with the key.
fn authorization(key: &ApiKey) -> Result<HeaderValue, Failure> {
    // `to_str` refuses what the handshake could not send.
    HeaderValue::from_str(&format!("Token {}", key.as_str()))
        .ok()
        .filter(|value| value.to_str().is_ok())
        .ok_or_else(key_rejected)
}

/// Why Deepgram answered with this HTTP status.
fn refused(status: u16) -> Failure {
    match status {
        401 | 403 => key_rejected(),
        status => failure(
            FailureKind::Service,
            format!("Deepgram refused the connection (HTTP {status})."),
        ),
    }
}

fn too_slow() -> Failure {
    failure(FailureKind::Connection, "Deepgram did not answer in time.")
}

pub(crate) fn failure(kind: FailureKind, message: impl Into<String>) -> Failure {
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

pub(crate) fn connection_lost() -> Failure {
    failure(
        FailureKind::Connection,
        "The connection to Deepgram was lost.",
    )
}
