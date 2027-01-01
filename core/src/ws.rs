//! Speech servers over WebSocket, in sherpa's two protocols.

use std::cell::Cell;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::{Either, select};
use futures_util::{SinkExt, StreamExt};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{AUTHORIZATION, HeaderValue};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, tungstenite::Message};

use crate::server_stt::CONNECT_TIMEOUT_SECS;

/// For the connection, and for the handshakes on it.
const CONNECT_LIMIT: Duration = Duration::from_secs(if cfg!(test) {
    1
} else {
    2 * CONNECT_TIMEOUT_SECS
});

/// Some servers say `is_final` at the end, but never `"Done!"`. They can
/// need a while for one more sentence, so this is not a short wait.
const LAST_WORD: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 12 });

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

/// What a computer that shares is told before the sound: the language, and
/// the dictionary words. Other servers would not understand it.
pub(crate) struct Wish<'a> {
    pub language: &'a str,
    pub prompt: Option<&'a str>,
}

pub(crate) async fn connect(url: &str, api_key: &str, wish: Wish<'_>) -> Result<Socket, String> {
    let mut request = url
        .trim()
        .into_client_request()
        .map_err(|e| format!("ws address: {e}"))?;
    if !api_key.trim().is_empty() {
        let value = HeaderValue::from_str(&format!("Bearer {}", api_key.trim()))
            .map_err(|_| "this key cannot be sent")?;
        request.headers_mut().insert(AUTHORIZATION, value);
    }
    let tls = Connector::Rustls(Arc::new(crate::tls::client_config(api_key)?));
    let connecting =
        tokio_tungstenite::connect_async_tls_with_config(request, None, true, Some(tls));
    let (mut socket, answer) = timeout(CONNECT_LIMIT, connecting)
        .await
        .map_err(|_| "ws connect: no answer")?
        .map_err(|e| format!("ws connect: {e}"))?;
    if answer
        .headers()
        .contains_key(crate::tls::sharing_tls::HEADER)
    {
        let language = Some(wish.language.trim()).filter(|code| !matches!(*code, "" | "auto"));
        let wish = serde_json::json!({"language": language, "prompt": wish.prompt});
        let sent = socket.send(Message::text(wish.to_string())).await;
        sent.map_err(|e| format!("ws send: {e}"))?;
    }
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
    let all_sent = Cell::new(None);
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
                    all_sent.set(Some(Instant::now()));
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
        let mut last_word = Instant::now();
        let mut heard = Instant::now();
        loop {
            let sent = all_sent.get().filter(|_| sentences.may_be_all());
            if sent.is_some_and(|sent| last_word.max(sent).elapsed() >= LAST_WORD) {
                break;
            }
            // Often enough to see that the last word was said.
            let look = quiet.min(LAST_WORD) / 3;
            let Ok(message) = timeout(look, arriving.next()).await else {
                if heard.elapsed() < quiet {
                    continue;
                }
                return Err("ws read: the server is gone".to_string());
            };
            heard = Instant::now();
            let all_sent = all_sent.get().is_some();
            match message {
                Some(Ok(Message::Text(t))) if t.as_str() == "Done!" => break,
                Some(Ok(Message::Text(t))) => {
                    sentences.hear(&t);
                    last_word = Instant::now();
                }
                Some(Ok(Message::Close(why))) => {
                    let normal = why.is_none_or(|why| why.code == CloseCode::Normal);
                    if all_sent && normal {
                        break;
                    }
                    return Err("ws read: closed before the end".to_string());
                }
                None if all_sent => break,
                None => return Err("ws read: closed before the end".to_string()),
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
    is_final: bool,
}

impl Sentences {
    /// Nothing is open. Servers that count segments also say `"Done!"`.
    fn may_be_all(&self) -> bool {
        self.is_final && self.segment.is_none()
    }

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
        self.is_final = reply.is_final;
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
    #[allow(
        clippy::result_large_err,
        reason = "tungstenite defines the callback error type"
    )]
    fn only_a_computer_that_shares_is_told_the_dictionary() {
        use tokio_tungstenite::tungstenite::accept_hdr;
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
        for shares in [true, false] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let hello = |_: &Request, mut answer: Response| {
                    if shares {
                        let header = crate::tls::sharing_tls::HEADER;
                        let yes = HeaderValue::from_static("1");
                        answer.headers_mut().insert(header, yes);
                    }
                    Ok(answer)
                };
                let mut socket = accept_hdr(listener.accept().unwrap().0, hello).unwrap();
                socket.read().unwrap()
            });
            block_on(async {
                let wish = Wish {
                    language: "es",
                    prompt: Some("Aarón, niri"),
                };
                let mut socket = connect(&url, "", wish).await?;
                let sent = socket.send(Message::binary(vec![0; 4])).await;
                sent.map_err(|e| e.to_string())
            })
            .unwrap();
            let first = server.join().unwrap();
            if shares {
                let wish = r#"{"language":"es","prompt":"Aarón, niri"}"#;
                assert_eq!(first.to_text().unwrap(), wish);
            } else {
                assert!(first.is_binary());
            }
        }
    }

    const PAUSE: &str = "a slow sentence";

    /// What `online` makes of a server that waits for `sound` messages (one
    /// may be "Done"), sends `answers` and closes with `code`, or not at all.
    fn told(
        messages: usize,
        answers: &'static [&str],
        code: Option<u16>,
    ) -> Result<String, String> {
        told_within(messages, answers, code, Duration::from_secs(5))
    }

    /// With more than a minute of `quiet`, the server never answers a ping.
    fn told_within(
        messages: usize,
        answers: &'static [&str],
        code: Option<u16>,
        quiet: Duration,
    ) -> Result<String, String> {
        use tokio_tungstenite::tungstenite::{accept, protocol::CloseFrame};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut socket = accept(listener.accept().unwrap().0).unwrap();
            for _ in 0..messages {
                while socket.read().unwrap().is_ping() {}
            }
            for answer in answers {
                if *answer == PAUSE {
                    std::thread::sleep(LAST_WORD * 7 / 10);
                } else {
                    socket.send(Message::text(*answer)).unwrap();
                }
            }
            if let Some(code) = code {
                let reason = Default::default();
                let _ = socket.close(Some(CloseFrame {
                    code: code.into(),
                    reason,
                }));
            }
            if quiet > Duration::from_secs(60) {
                std::thread::sleep(quiet);
            }
            while socket.read().is_ok() {}
        });
        block_on(async {
            let wish = Wish {
                language: "es",
                prompt: Some("Aarón"),
            };
            let socket = connect(&url, "", wish).await?;
            // Three pieces, and an end that takes a moment.
            let mut left = 3;
            let sound = async || {
                sleep(Duration::from_millis(100)).await;
                left -= 1;
                (left >= 0).then(|| vec![0.5; 160])
            };
            online(socket, sound, quiet).await
        })
    }

    #[test]
    fn only_the_end_makes_a_text_whole() {
        const PART: &[&str] = &[r#"{"text":"only the first"}"#];
        const LAST: &[&str] = &[r#"{"text":"all of it","is_final":true}"#];
        // Closed while the sound was still on its way.
        for code in [1000, 1011] {
            assert!(told(1, PART, Some(code)).is_err());
        }
        // After it: only a normal end is one.
        assert_eq!(told(4, LAST, Some(1000)).unwrap(), "all of it");
        assert!(told(4, PART, Some(1011)).is_err());
        // Neither "Done!" nor a goodbye.
        assert_eq!(told(4, LAST, None).unwrap(), "all of it");
        // Not even when the speaker had been silent before the end.
        assert_eq!(told(1, LAST, None).unwrap(), "all of it");
        // Nor when the whole recording is sent at once, with a long limit.
        let begun = Instant::now();
        let text = told_within(4, LAST, None, Duration::from_secs(180));
        assert_eq!(text.unwrap(), "all of it");
        assert!(begun.elapsed() < 4 * LAST_WORD);
        // A slow server says its sentences one by one.
        const SLOW: &[&str] = &[
            r#"{"text":"One.","is_final":true}"#,
            PAUSE,
            r#"{"text":"Tw","is_final":false}"#,
            PAUSE,
            PAUSE,
            r#"{"text":"Two.","is_final":true}"#,
            PAUSE,
            r#"{"text":"Three.","is_final":true}"#,
        ];
        assert_eq!(told(4, SLOW, None).unwrap(), "One. Two. Three.");
    }

    #[test]
    fn a_server_that_says_nothing_is_not_waited_for() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        // It accepts, and then does nothing at all.
        let begun = Instant::now();
        let wish = Wish {
            language: "auto",
            prompt: None,
        };
        let refused = block_on(connect(&url, "", wish));
        assert!(refused.unwrap_err().contains("no answer"));
        assert!(begun.elapsed() < 3 * CONNECT_LIMIT);
    }
}
