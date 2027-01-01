//! Text while a recording is still arriving, over HTTP and WebSocket.
//!
//! HTTP is OpenAI's: `stream=true` in the form, and the answer is a list of
//! events (`transcript.text.delta`, then `transcript.text.done` with the
//! whole text). When `stream` comes before a WAV file that is sent as it is
//! recorded, so without a size, transcription starts with its first second.
//! `language` and `prompt` have to come before that file too.
//!
//! WebSocket is sherpa's, which the apps speak: 16 kHz samples as 32-bit
//! floats, then the text `Done`. Each answer has the text so far, the last
//! one `is_final`, then `Done!`. Before the sound, `{"language": "es",
//! "prompt": "words, names"}` may come.

use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::future::{Either as First, select};
use futures_util::stream::SplitStream;
use futures_util::{SinkExt, StreamExt};
use hyper::body::Frame;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

use super::*;
use crate::live::Live;

pub(super) type Listen = Arc<dyn Fn(Wish) -> Result<Live, String> + Send + Sync>;

/// A device that sends nothing for this long is gone.
const IDLE: Duration = Duration::from_secs(30);
/// How often a device hears that this computer is still there. The phone
/// apps give up after 6 s without a word.
const BEAT: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 2000 });
/// Longest piece that is transcribed before the text so far is sent.
const PIECE: usize = 30 * ENGINE_RATE as usize;
const LOST: &str = "the audio did not arrive";

enum Sound {
    More(Vec<f32>),
    End,
    /// The whole recording.
    All(Vec<f32>),
    /// The end will not come.
    Broken,
}

/// A recording that is being heard. Dropping `sound` before its end, or
/// `text` at any time, gives the recording up.
struct Heard {
    sound: mpsc::Sender<Sound>,
    text: Text,
}

enum News {
    Text(String),
    None,
}

struct Text {
    so_far: watch::Receiver<String>,
    /// `None`: the recording was given up.
    whole: JoinHandle<Option<Result<String, String>>>,
}

impl Text {
    /// The next text so far, or no news for a while; `None` when the whole
    /// text is there.
    async fn next(&mut self) -> Option<News> {
        match tokio::time::timeout(BEAT, self.so_far.changed()).await {
            Err(_) => Some(News::None),
            Ok(changed) => {
                changed.ok()?;
                Some(News::Text(self.so_far.borrow_and_update().clone()))
            }
        }
    }

    async fn whole(self) -> Option<Result<String, String>> {
        self.whole
            .await
            .unwrap_or_else(|_| Some(Err("the request failed".into())))
    }
}

fn hear(shared: &Shared, wish: Wish) -> Heard {
    let (sound, arriving) = mpsc::channel(32);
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

/// `None`: the recording was given up. Takes a place in the line only for
/// the moments the model works, so that somebody who speaks for long blocks
/// nobody.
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
            let more = match sound {
                Sound::More(more) => more,
                Sound::All(all) => {
                    ended = true;
                    all
                }
                Sound::End => {
                    ended = true;
                    Vec::new()
                }
                Sound::Broken => return Err(LOST.into()),
            };
            total += more.len();
            waiting.extend(more);
            // The rest stays in the queue, which has a limit.
            if waiting.len() > PIECE {
                break;
            }
            match arriving.try_recv() {
                Ok(next) => sound = next,
                Err(_) => break,
            }
        }
        if total > MAX_SECONDS * ENGINE_RATE as usize {
            return Err("the audio is too long".into());
        }
        // While others are served it can wait, but not for ever. Who hangs
        // up leaves the line.
        let _slot = if ended || waiting.len() > PIECE {
            match line.block_on(select(pin!(say.closed()), pin!(slots.acquire()))) {
                First::Left(_) => return Ok(None),
                First::Right((slot, _)) => slot.map_err(|e| e.to_string())?,
            }
        } else if let Ok(slot) = slots.try_acquire() {
            slot
        } else {
            continue;
        };
        let behind = ended || !arriving.is_empty();
        let mut pieces = waiting.chunks(PIECE).peekable();
        while let Some(piece) = pieces.next() {
            if say.is_closed() {
                return Ok(None);
            }
            if let Some(text) = live.hear(piece, behind || pieces.peek().is_some())? {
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
    mut body: Incoming,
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
            // After a failure too, the rest is taken: most apps read the
            // answer only after they sent everything.
            if !samples.is_empty() {
                let _ = sound.send(Sound::More(resampler.process(&samples))).await;
            }
            if end.is_some() {
                let _ = sound.send(Sound::End).await;
                return;
            }
            match tokio::time::timeout(IDLE, body.frame()).await {
                Ok(Some(Ok(frame))) => form.extend(frame.into_data().unwrap_or_default()),
                Ok(Some(Err(_))) => return,
                Ok(None) | Err(_) => {
                    let _ = sound.send(Sound::Broken).await;
                    return;
                }
            }
        }
    });
    events(text)
}

/// Answer with events for a file that is complete.
pub(super) fn answer_file(job: Job, shared: &Shared) -> Reply {
    let Heard { sound, text } = hear(shared, job.wish);
    let _ = sound.try_send(Sound::All(job.audio));
    events(text)
}

fn events(text: Text) -> Reply {
    let event = |kind: &str, key: &str, value: serde_json::Value| {
        format!(
            "data: {}\n\n",
            serde_json::json!({"type": kind, key: value})
        )
    };
    let delta = move |text: String| event("transcript.text.delta", "delta", text.into());
    // Dropped when the device hangs up, and the text with it.
    let events =
        futures_util::stream::unfold(Some((text, Steady::default())), move |state| async move {
            let (mut text, mut steady) = state?;
            if let Some(news) = text.next().await {
                let news = match news {
                    News::Text(so_far) => steady.more(&so_far, false),
                    News::None => None,
                };
                // Without news a comment, which apps skip.
                let event = news.map_or(":\n\n".to_string(), delta);
                return Some((event, Some((text, steady))));
            }
            let last = match text.whole().await? {
                Ok(whole) => {
                    let news = steady.more(&whole, true).map(delta).unwrap_or_default();
                    news + &event("transcript.text.done", "text", whole.into())
                }
                Err(e) => event("error", "error", serde_json::json!({"message": e})),
            };
            Some((last, None))
        });
    let events: Events = events.map(|text| Ok(Frame::data(text.into()))).boxed();
    let mut response = Response::new(Either::Right(StreamBody::new(events)));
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
            // The phone apps can send a whole recording in one frame.
            let limits = WebSocketConfig::default()
                .max_message_size(Some(MAX_BODY))
                .max_frame_size(Some(MAX_BODY));
            let socket = WebSocketStream::from_raw_socket(stream, Role::Server, Some(limits));
            talk(socket.await, &shared).await;
        }
    });
    let mut response = Response::new(Either::Left(Full::default()));
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let headers = response.headers_mut();
    let word = header::HeaderValue::from_static;
    headers.insert(header::CONNECTION, word("Upgrade"));
    headers.insert(header::UPGRADE, word("websocket"));
    headers.insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    headers.insert(crate::tls::sharing_tls::HEADER, word("1"));
    Some(response)
}

type Socket = WebSocketStream<TokioIo<hyper::upgrade::Upgraded>>;

async fn talk(socket: Socket, shared: &Shared) {
    /// Pings are answered along the way.
    async fn next(arriving: &mut SplitStream<Socket>) -> Option<Message> {
        let message = tokio::time::timeout(IDLE, arriving.next()).await;
        message.ok()??.ok()
    }
    let (mut send, mut arriving) = socket.split();
    let mut first = next(&mut arriving).await;
    let mut wish = Wish::default();
    if let Some(Message::Text(text)) = &first
        && let Ok(asked) = serde_json::from_str::<serde_json::Value>(text)
    {
        let asked = |name: &str| asked.get(name).and_then(|v| v.as_str());
        wish = Wish::new(asked("language"), asked("prompt"));
        first = next(&mut arriving).await;
    }
    let Heard { sound, mut text } = hear(shared, wish);
    // The recording came in one message: whoever sends it like that takes
    // the first text for all of it.
    let at_once = AtomicBool::new(false);
    let complete = AtomicBool::new(false);
    // Apart from each other: some apps read nothing until they sent it all.
    // Ends when the device is gone (false), or has sent everything after a
    // failure (true).
    let receive = async {
        let mut message = first;
        while let Some(now) = message {
            let end = match now {
                Message::Binary(bytes) => {
                    let (samples, whole) = samples(&bytes);
                    drop(bytes);
                    if whole {
                        at_once.store(true, Ordering::SeqCst);
                        Some(Sound::All(samples))
                    } else {
                        // Small pieces, so that the queue stays small.
                        for piece in samples.chunks(PIECE / 3) {
                            let _ = sound.send(Sound::More(piece.to_vec())).await;
                        }
                        None
                    }
                }
                Message::Text(text) if text.as_str() == "Done" => Some(Sound::End),
                Message::Close(_) => return false,
                _ => None,
            };
            if let Some(end) = end {
                if sound.send(end).await.is_err() {
                    return true;
                }
                complete.store(true, Ordering::SeqCst);
                // Nothing more comes, except its goodbye.
                while let Some(Ok(_)) = arriving.next().await {}
                return false;
            }
            message = next(&mut arriving).await;
        }
        false
    };
    let answer = async {
        let say = |text: &str, last: bool| {
            Message::text(serde_json::json!({"text": text, "is_final": last}).to_string())
        };
        while let Some(news) = text.next().await {
            let message = match news {
                News::Text(_) if at_once.load(Ordering::SeqCst) => continue,
                News::Text(so_far) => say(&so_far, false),
                News::None => Message::Ping(Bytes::new()),
            };
            if send.send(message).await.is_err() {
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
    // After a failure, an app that still sends would not see the message
    // if the connection ended under it.
    match select(pin!(receive), pin!(answer)).await {
        First::Left((true, answer)) => answer.await,
        First::Right((_, receive)) if !complete.load(Ordering::SeqCst) => {
            receive.await;
        }
        _ => {}
    }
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
