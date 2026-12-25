//! Text while a recording is still arriving, over HTTP and WebSocket.
//!
//! HTTP is OpenAI's: `stream=true` in the form, and the answer is a list of
//! events (`transcript.text.delta`, then `transcript.text.done` with the
//! whole text). When `stream` comes before a WAV file that is sent as it is
//! recorded, so without a size, transcription starts with its first second.
//!
//! WebSocket is sherpa's, which the apps speak: 16 kHz samples as 32-bit
//! floats, then the text `Done`. Each answer has the text so far, the last
//! one `is_final`, then `Done!`. Before the sound, `{"language": "es",
//! "prompt": "words, names"}` may come.

use futures_util::{SinkExt, StreamExt};
use http_body_util::Either;
use http_body_util::channel::Channel;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

use super::*;
use crate::live::Live;

pub(super) type Listen = Arc<dyn Fn(Wish) -> Result<Live, String> + Send + Sync>;

/// A device that sends nothing for this long is gone.
const IDLE: Duration = Duration::from_secs(30);
/// Longest piece that is transcribed before the text so far is sent.
const PIECE: usize = 30 * ENGINE_RATE as usize;

enum Sound {
    More(Vec<f32>),
    End,
}

/// A recording that is being heard. Dropping `sound` before its end gives
/// the recording up.
struct Heard {
    sound: mpsc::Sender<Sound>,
    text: Text,
}

struct Text {
    so_far: watch::Receiver<String>,
    /// `None`: the recording was given up.
    whole: JoinHandle<Option<Result<String, String>>>,
}

impl Text {
    /// The next text so far; `None` when the whole text is there.
    async fn next(&mut self) -> Option<String> {
        self.so_far.changed().await.ok()?;
        Some(self.so_far.borrow_and_update().clone())
    }

    async fn whole(self) -> Option<Result<String, String>> {
        self.whole
            .await
            .unwrap_or_else(|_| Some(Err("the request failed".into())))
    }
}

fn hear(shared: &Shared, wish: Wish) -> Heard {
    let (sound, arriving) = mpsc::channel(64);
    let (say, so_far) = watch::channel(String::new());
    let (listen, slots) = (shared.listen.clone(), shared.slots.clone());
    let whole = tokio::task::spawn_blocking(move || {
        transcribe(&listen, wish, arriving, &say, &slots).transpose()
    });
    Heard {
        sound,
        text: Text { so_far, whole },
    }
}

/// Takes a place in the line only for the moments the model works, so
/// that somebody who speaks for long blocks nobody.
fn transcribe(
    listen: &Listen,
    wish: Wish,
    mut arriving: mpsc::Receiver<Sound>,
    say: &watch::Sender<String>,
    slots: &Semaphore,
) -> Result<Option<String>, String> {
    let line = tokio::runtime::Handle::current();
    let mut live = listen(wish)?;
    let mut waiting: Vec<f32> = Vec::new();
    let (mut total, mut ended) = (0, false);
    while !ended {
        let Some(mut sound) = arriving.blocking_recv() else {
            return Ok(None);
        };
        loop {
            match sound {
                Sound::More(more) => {
                    total += more.len();
                    waiting.extend(more);
                }
                Sound::End => ended = true,
            }
            match arriving.try_recv() {
                Ok(next) => sound = next,
                Err(_) => break,
            }
        }
        if total > MAX_SECONDS * ENGINE_RATE as usize {
            return Err("the audio is too long".into());
        }
        // While others are served it can wait, but not for ever.
        let _slot = if ended || waiting.len() > PIECE {
            line.block_on(slots.acquire()).map_err(|e| e.to_string())?
        } else if let Ok(slot) = slots.try_acquire() {
            slot
        } else {
            continue;
        };
        let mut pieces = waiting.chunks(PIECE).peekable();
        while let Some(piece) = pieces.next() {
            if let Some(text) = live.hear(piece, ended || pieces.peek().is_some())? {
                say.send_if_modified(|said| {
                    let news = *said != text;
                    *said = text;
                    news
                });
            }
        }
        waiting.clear();
        if ended {
            return live.finish().map(Some);
        }
    }
    Ok(None)
}

// ----------------------------------------------------------------- HTTP

/// A WAV file that is still being recorded, in a form that asked for
/// `stream`.
#[derive(Debug, PartialEq)]
pub(super) struct Early {
    wish: Wish,
    rate: u32,
    /// Where its samples begin in the form.
    start: usize,
}

/// `None`: not enough of the form is there to tell.
pub(super) fn early(form: &[u8], boundary: &str) -> Option<Option<Early>> {
    /// Far more than what comes before the samples.
    const ENOUGH: usize = 64 * 1024;
    let undecided = (form.len() > ENOUGH).then_some(None);
    let (fields, open) = fields(form, boundary);
    if fields.iter().any(|(name, _)| name == "file") {
        return Some(None);
    }
    let Some((_, at)) = open.filter(|(name, _)| name == "file") else {
        return undecided;
    };
    if !streams(&fields) {
        return Some(None);
    }
    match wav_samples(&form[at..]) {
        Ok(Some((rate, start))) => Some(Some(Early {
            wish: wish(&fields),
            rate,
            start: at + start,
        })),
        Ok(None) => undecided,
        Err(()) => Some(None),
    }
}

/// Rate and place of the samples in a WAV file, when they are plain 16-bit
/// mono and nobody knows their number yet. `Ok(None)`: its head is not
/// complete.
fn wav_samples(file: &[u8]) -> Result<Option<(u32, usize)>, ()> {
    let number = |at: usize, len: usize| {
        let bytes = file.get(at..at + len)?;
        Some(bytes.iter().rev().fold(0, |n, b| n << 8 | u32::from(*b)))
    };
    let Some(head) = file.get(..12) else {
        return Ok(None);
    };
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Err(());
    }
    let (mut at, mut rate) = (12, None);
    while let Some(size) = number(at + 4, 4) {
        let body = at + 8;
        match &file[at..at + 4] {
            b"data" => {
                // A file with a size is complete, and arrives soon.
                let recording = matches!(size, 0 | 0x7FFF_0000..);
                return Ok(Some((rate.filter(|_| recording).ok_or(())?, body)));
            }
            b"fmt " => {
                let Some(bits) = number(body + 14, 2) else {
                    break;
                };
                let plain = (number(body, 2), number(body + 2, 2), bits) == (Some(1), Some(1), 16);
                rate = number(body + 4, 4).filter(|r| plain && (8000..=192_000).contains(r));
                if rate.is_none() {
                    return Err(());
                }
            }
            _ => {}
        }
        at = body
            .saturating_add(size as usize)
            .saturating_add(size as usize % 2);
    }
    Ok(None)
}

/// Answer with events while the rest of the file arrives.
pub(super) fn answer_early(
    early: Early,
    mut form: Vec<u8>,
    mut body: Limited<Incoming>,
    boundary: &str,
    shared: &Shared,
) -> Reply {
    let close = format!("\r\n--{boundary}").into_bytes();
    let Heard { sound, text } = hear(shared, early.wish);
    tokio::spawn(async move {
        let mut resampler = Resampler::new(early.rate);
        form.drain(..early.start);
        loop {
            let end = find(&form, &close);
            // The end may have arrived in part.
            let ready = end.unwrap_or(form.len().saturating_sub(close.len() - 1)) & !1;
            let samples: Vec<i16> = form[..ready]
                .as_chunks()
                .0
                .iter()
                .map(|bytes| i16::from_le_bytes(*bytes))
                .collect();
            form.drain(..ready);
            if !samples.is_empty()
                && sound
                    .send(Sound::More(resampler.process(&samples)))
                    .await
                    .is_err()
            {
                return;
            }
            if end.is_some() {
                let _ = sound.send(Sound::End).await;
                return;
            }
            match tokio::time::timeout(IDLE, body.frame()).await {
                Ok(Some(Ok(frame))) => form.extend(frame.into_data().unwrap_or_default()),
                // Hung up.
                _ => return,
            }
        }
    });
    events(text)
}

/// Answer with events for a file that is complete.
pub(super) fn answer_file(job: Job, shared: &Shared) -> Reply {
    let Heard { sound, text } = hear(shared, job.wish);
    tokio::spawn(async move {
        let _ = sound.send(Sound::More(job.audio)).await;
        let _ = sound.send(Sound::End).await;
    });
    events(text)
}

fn events(mut text: Text) -> Reply {
    let (mut send, body) = Channel::new(16);
    tokio::spawn(async move {
        let event = |kind: &str, key: &str, value: serde_json::Value| {
            Bytes::from(format!(
                "data: {}\n\n",
                serde_json::json!({"type": kind, key: value})
            ))
        };
        let mut steady = Steady::default();
        while let Some(so_far) = text.next().await {
            if let Some(delta) = steady.more(&so_far, false) {
                let delta = event("transcript.text.delta", "delta", delta.into());
                if send.send_data(delta).await.is_err() {
                    return;
                }
            }
        }
        let last = match text.whole().await {
            None => return,
            Some(Ok(whole)) => {
                if let Some(delta) = steady.more(&whole, true) {
                    let delta = event("transcript.text.delta", "delta", delta.into());
                    let _ = send.send_data(delta).await;
                }
                event("transcript.text.done", "text", whole.into())
            }
            Some(Err(e)) => event("error", "error", serde_json::json!({"message": e})),
        };
        let _ = send.send_data(last).await;
    });
    let mut response = Response::new(Either::Right(body));
    for (name, value) in [
        ("content-type", "text/event-stream"),
        ("cache-control", "no-cache"),
        // nginx: pass each event on at once.
        ("x-accel-buffering", "no"),
    ] {
        let value = header::HeaderValue::from_static(value);
        response.headers_mut().insert(name, value);
    }
    response
}

/// Events cannot take words back: only words that two texts in a row agree
/// on are sent. If one changes later, the rest goes on after it, and the
/// last event has it right.
#[derive(Default)]
struct Steady {
    /// Words sent so far.
    sent: usize,
    last: String,
}

impl Steady {
    /// What to send now that the text is `text`, `whole` or so far.
    fn more(&mut self, text: &str, whole: bool) -> Option<String> {
        let last = std::mem::replace(&mut self.last, text.to_string());
        let (ends, last) = (words(text), words(&last));
        let start = |i: usize| if i == 0 { 0 } else { ends[i - 1].0 };
        let agreed = match whole {
            true => ends.len(),
            false => ends
                .iter()
                .zip(&last)
                .take_while(|(a, b)| a.1 == b.1)
                .count(),
        };
        if agreed <= self.sent {
            return None;
        }
        let delta = text[start(self.sent)..start(agreed)].to_string();
        self.sent = agreed;
        Some(delta)
    }
}

/// Each word and where it ends. Chinese and Japanese have no spaces: there,
/// each character counts.
fn words(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split_inclusive(|c: char| c.is_whitespace() || ('\u{3000}'..'\u{a000}').contains(&c))
        .filter_map(|word| {
            let start = at;
            at += word.len();
            let end = start + word.trim_end().len();
            (!word.trim().is_empty()).then_some((end, word.trim()))
        })
        .collect()
}

// ------------------------------------------------------------ WebSocket

/// Accept a WebSocket; `None` if the request is not for one.
pub(super) fn upgrade(
    request: &mut Request<Incoming>,
    shared: &Arc<Shared>,
    connection: &Arc<OwnedSemaphorePermit>,
) -> Option<Reply> {
    let header = |name| request.headers().get(name);
    let wanted = header(header::UPGRADE)?.as_bytes();
    let key = header(header::SEC_WEBSOCKET_KEY)?.as_bytes();
    if !wanted.eq_ignore_ascii_case(b"websocket") {
        return None;
    }
    let accept = header::HeaderValue::from_str(&derive_accept_key(key)).ok()?;
    let upgraded = hyper::upgrade::on(request);
    let (shared, connection) = (shared.clone(), connection.clone());
    tokio::spawn(async move {
        let _connection = connection;
        if let Ok(stream) = upgraded.await {
            let stream = TokioIo::new(stream);
            let socket = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
            talk(socket, &shared).await;
        }
    });
    let mut response = Response::new(Either::Left(Full::default()));
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let headers = response.headers_mut();
    let word = header::HeaderValue::from_static;
    headers.insert(header::CONNECTION, word("Upgrade"));
    headers.insert(header::UPGRADE, word("websocket"));
    headers.insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    Some(response)
}

type Socket = WebSocketStream<TokioIo<hyper::upgrade::Upgraded>>;

async fn talk(socket: Socket, shared: &Shared) {
    let (mut send, mut arriving) = socket.split();
    // Pings are answered along the way.
    let mut next = async || match tokio::time::timeout(IDLE, arriving.next()).await {
        Ok(Some(Ok(message))) => Some(message),
        _ => None,
    };
    let mut first = next().await;
    let mut wish = Wish::default();
    if let Some(Message::Text(text)) = &first
        && let Ok(asked) = serde_json::from_str::<serde_json::Value>(text)
    {
        let asked = |name: &str| asked.get(name).and_then(|v| v.as_str());
        wish = Wish::new(asked("language"), asked("prompt"));
        first = next().await;
    }
    let Heard { sound, mut text } = hear(shared, wish);
    // Apart from each other: some apps read nothing until they sent it all.
    let receive = async move {
        let mut message = first;
        while let Some(now) = message {
            let (samples, end) = match now {
                Message::Binary(bytes) => samples(&bytes),
                Message::Text(text) if text.as_str() == "Done" => (Vec::new(), true),
                Message::Close(_) => return,
                _ => (Vec::new(), false),
            };
            if !samples.is_empty() && sound.send(Sound::More(samples)).await.is_err() {
                return;
            }
            if end {
                let _ = sound.send(Sound::End).await;
                return;
            }
            message = next().await;
        }
    };
    let answer = async move {
        let say = |text: &str, last: bool| {
            Message::text(serde_json::json!({"text": text, "is_final": last}).to_string())
        };
        while let Some(so_far) = text.next().await {
            if send.send(say(&so_far, false)).await.is_err() {
                return;
            }
        }
        match text.whole().await {
            Some(Ok(whole)) => {
                let _ = send.send(say(&whole, true)).await;
                let _ = send
                    .send(Message::Text(Utf8Bytes::from_static("Done!")))
                    .await;
                let _ = send.close().await;
            }
            // Cut without a goodbye, so that no app takes the text so far
            // for all of it.
            Some(Err(e)) => {
                let error = serde_json::json!({"error": {"message": e}});
                let _ = send.send(Message::text(error.to_string())).await;
            }
            None => {}
        }
    };
    futures_util::future::join(receive, answer).await;
}

/// The samples in a message, and whether they are the whole recording: with
/// streaming off, the phone apps send it at once behind its rate and length.
fn samples(bytes: &[u8]) -> (Vec<f32>, bool) {
    let words = bytes.as_chunks::<4>().0;
    let whole = words.len() >= 2
        && u32::from_le_bytes(words[0]) == ENGINE_RATE
        && u32::from_le_bytes(words[1]) as usize == words.len() - 2;
    let samples = &words[if whole { 2 } else { 0 }..];
    // A broken number would reach the model as one.
    let sample = |bytes: &[u8; 4]| Some(f32::from_le_bytes(*bytes)).filter(|s| s.is_finite());
    let samples = samples.iter().map(|b| sample(b).unwrap_or(0.0)).collect();
    (samples, whole)
}

#[cfg(test)]
mod tests;
