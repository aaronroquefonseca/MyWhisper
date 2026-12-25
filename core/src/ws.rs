//! Speech servers over WebSocket, in sherpa's two protocols.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::{Either, select};
use futures_util::{SinkExt, StreamExt};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{AUTHORIZATION, HeaderValue};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, tungstenite::Message};

use crate::server_stt::CONNECT_TIMEOUT_SECS;

/// For the connection, and for the handshakes on it.
const CONNECT_LIMIT: Duration = Duration::from_secs(if cfg!(test) {
    1
} else {
    2 * CONNECT_TIMEOUT_SECS
});

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Runs `work` on this thread. What it opened is closed when it ends.
pub(crate) fn block_on<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("runtime: {e}"))?;
    let done = runtime.block_on(work);
    // Looking up a name cannot be stopped: do not wait for it.
    runtime.shutdown_background();
    done
}

pub(crate) async fn connect(url: &str, api_key: &str) -> Result<Socket, String> {
    let mut request = url
        .trim()
        .into_client_request()
        .map_err(|e| format!("ws address: {e}"))?;
    if !api_key.trim().is_empty() {
        let value = HeaderValue::from_str(&format!("Bearer {}", api_key.trim()))
            .map_err(|_| "this key cannot be sent")?;
        request.headers_mut().insert(AUTHORIZATION, value);
    }
    let tls = Connector::Rustls(Arc::new(crate::tls::client_config()?));
    let connecting =
        tokio_tungstenite::connect_async_tls_with_config(request, None, true, Some(tls));
    let (socket, _) = timeout(CONNECT_LIMIT, connecting)
        .await
        .map_err(|_| "ws connect: no answer")?
        .map_err(|e| format!("ws connect: {e}"))?;
    Ok(socket)
}

fn f32le(samples: &[f32]) -> impl Iterator<Item = u8> {
    samples.iter().flat_map(|s| s.to_le_bytes())
}

/// Sherpa-online (streaming) protocol: binary f32LE chunks, `"Done"`,
/// JSON with the text so far, then `"Done!"`. `sound` gives the next chunk
/// and must lose none when it is dropped before that. A server that says
/// nothing for `quiet`, not even that it is there, is gone.
pub(crate) async fn online(
    socket: Socket,
    mut sound: impl AsyncFnMut() -> Option<Vec<f32>>,
    quiet: Duration,
) -> Result<String, String> {
    let (mut send, mut arriving) = socket.split();
    let beat = quiet / 3;
    let sending = async {
        let mut asked = Instant::now();
        let mut ended = false;
        loop {
            let next = if ended {
                sleep(beat).await;
                None
            } else {
                timeout(beat, sound()).await.ok()
            };
            match next {
                Some(Some(samples)) => {
                    let bytes: Vec<u8> = f32le(&samples).collect();
                    send.send(Message::binary(bytes)).await?;
                }
                Some(None) => {
                    ended = true;
                    send.send(Message::text("Done")).await?;
                }
                None => {}
            }
            if asked.elapsed() >= beat {
                asked = Instant::now();
                send.send(Message::Ping(Default::default())).await?;
            }
        }
    };
    let hearing = async {
        let mut sentences = Sentences::default();
        loop {
            let message = timeout(quiet, arriving.next()).await;
            match message.map_err(|_| "ws read: the server is gone")? {
                Some(Ok(Message::Text(t))) if t.as_str() == "Done!" => break,
                Some(Ok(Message::Text(t))) => sentences.hear(&t),
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(format!("ws read: {e}")),
            }
        }
        Ok(sentences.whole())
    };
    match select(std::pin::pin!(hearing), std::pin::pin!(sending)).await {
        Either::Left((text, _)) => text,
        Either::Right((stopped, _)) => {
            let stopped: Result<(), tokio_tungstenite::tungstenite::Error> = stopped;
            Err(format!("ws send: {:?}", stopped.err()))
        }
    }
}

/// Sherpa-offline protocol: `[rate u32 LE][frames u32 LE][f32 LE…]`,
/// single JSON reply with `text`.
pub(crate) async fn offline(mut socket: Socket, pcm_f32: &[f32]) -> Result<String, String> {
    let mut raw = Vec::with_capacity(8 + pcm_f32.len() * 4);
    raw.extend_from_slice(&16000u32.to_le_bytes());
    raw.extend_from_slice(&(pcm_f32.len() as u32).to_le_bytes());
    raw.extend(f32le(pcm_f32));
    socket
        .send(Message::binary(raw))
        .await
        .map_err(|e| format!("ws send: {e}"))?;
    while let Some(message) = socket.next().await {
        match message.map_err(|e| format!("ws read: {e}"))? {
            Message::Text(t) => match Reply::read(&t) {
                Some(reply) if reply.is_final || !reply.text.is_empty() => return Ok(reply.text),
                None if !t.trim().is_empty() => return Ok(t.to_string()),
                _ => {}
            },
            Message::Close(_) => break,
            _ => {}
        }
    }
    Ok(String::new())
}

struct Reply {
    text: String,
    is_final: bool,
    segment: Option<i64>,
}

impl Reply {
    fn read(message: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(message).ok()?;
        Some(Self {
            text: v["text"].as_str().unwrap_or_default().to_string(),
            is_final: v["is_final"].as_bool().unwrap_or(false),
            segment: v["segment"].as_i64(),
        })
    }
}

/// A server may close one sentence after another, and each answer covers
/// only its own. Some say `is_final`, others only count `segment` up.
#[derive(Default)]
struct Sentences {
    closed: Vec<String>,
    open: String,
    segment: Option<i64>,
}

impl Sentences {
    fn hear(&mut self, message: &str) {
        let Some(reply) = Reply::read(message) else {
            return;
        };
        if reply.segment != self.segment {
            self.closed.push(std::mem::take(&mut self.open));
            self.segment = reply.segment;
        }
        if !reply.text.is_empty() {
            self.open = reply.text;
        }
        if reply.is_final {
            self.closed.push(std::mem::take(&mut self.open));
        }
    }

    fn whole(mut self) -> String {
        self.closed.push(self.open);
        let words = self.closed.iter().flat_map(|text| text.split_whitespace());
        words.collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_joined_and_silence_takes_nothing_back() {
        let whole = |messages: &[&str]| {
            let mut sentences = Sentences::default();
            for message in messages {
                sentences.hear(message);
            }
            sentences.whole()
        };
        // One text that grows.
        assert_eq!(whole(&[r#"{"text":"Ho"}"#, r#"{"text":"Hola"}"#]), "Hola");
        // Closed with `is_final`.
        let text = whole(&[
            r#"{"text":"Ho","is_final":false}"#,
            r#"{"text":"Hola.","is_final":true}"#,
            r#"{"text":"¿Qué tal?","is_final":true}"#,
            r#"{"text":"","is_final":true}"#,
        ]);
        assert_eq!(text, "Hola. ¿Qué tal?");
        // Only counted, with a pause at the end.
        let text = whole(&[
            r#"{"text":"HOLA","segment":0}"#,
            r#"{"text":"HOLA QUE TAL","segment":0}"#,
            r#"{"text":"BIEN","segment":1}"#,
            r#"{"text":"","segment":2}"#,
        ]);
        assert_eq!(text, "HOLA QUE TAL BIEN");
        // Both.
        let text = whole(&[
            r#"{"text":"One","segment":0,"is_final":true}"#,
            r#"{"text":"two","segment":1,"is_final":true}"#,
            r#"{"text":"","segment":1,"is_final":true}"#,
        ]);
        assert_eq!(text, "One two");
    }

    #[test]
    fn a_server_that_says_nothing_is_not_waited_for() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        // It accepts, and then does nothing at all.
        let begun = Instant::now();
        let refused = block_on(connect(&url, ""));
        assert!(refused.unwrap_err().contains("no answer"));
        assert!(begun.elapsed() < 3 * CONNECT_LIMIT);
    }
}
