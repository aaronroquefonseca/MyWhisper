//! The engine process: `mywhisper --engine-worker`, started by the
//! service with one end of a private socket pair as its standard input.
//! It opens no port and no file besides the model. It holds one model
//! and ends when the service closes the socket, stops it or dies.
//!
//! Frame: header length, body length (both u32, native order), JSON
//! header, body (16 kHz mono f32 samples). Requests are numbered and
//! each reply has the number of its request, so several can be under way:
//! each works in its own [`Session`] of the one model, and they take
//! [`Turns`], because the library computes one thing at a time.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::lock;

#[derive(Debug, Serialize, Deserialize)]
pub(super) enum Request {
    Load {
        library: PathBuf,
        model: PathBuf,
    },
    Run {
        language: String,
        words: Vec<String>,
        /// The text before this sound, for models that can go on from it.
        before: String,
    },
    /// `stream` is a number the service picks.
    Begin {
        stream: u64,
        language: String,
    },
    Feed {
        stream: u64,
    },
    Finish {
        stream: u64,
    },
    /// Forget a stream. The only request without a reply.
    Close {
        stream: u64,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) enum Reply {
    Loaded {
        device: String,
    },
    Text(Text),
    Failed(String),
    /// This request blocked the model. The process ends right after.
    Hung,
}

/// A transcript.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    /// The model gave up before the end of the audio.
    pub cut: bool,
}

/// A loaded model.
pub(super) trait Model: Send + Sync {
    fn session(&self) -> Result<Box<dyn Session>, String>;
}

/// Work on one recording at a time. Only used, made and dropped by who has
/// the turn; long work calls [`Turns::pass`] of [`TURNS`] on its way.
pub(super) trait Session: Send {
    fn run(
        &mut self,
        audio: &[f32],
        language: &str,
        words: &[String],
        before: &str,
    ) -> Result<Text, String>;
    fn begin(&mut self, language: &str) -> Result<(), String>;
    /// The text so far, after hearing `audio` too.
    fn feed(&mut self, audio: &[f32]) -> Result<String, String>;
    fn finish(&mut self) -> Result<String, String>;
}

/// No sign of life from the model for this long: it hangs. The longest step
/// is 40 s of speech in one go, with a big model on a slow processor.
const HANGS: Duration = Duration::from_secs(300);

const HEADER_LIMIT: usize = 16 * 1024 * 1024;

pub(super) fn write_frame(
    socket: &mut UnixStream,
    header: &impl Serialize,
    audio: &[f32],
) -> std::io::Result<()> {
    let header = serde_json::to_vec(header)?;
    let too_long = |_| std::io::Error::other("frame too long");
    let mut frame = Vec::with_capacity(8 + header.len() + audio.len() * 4);
    frame.extend(u32::try_from(header.len()).map_err(too_long)?.to_ne_bytes());
    frame.extend(
        u32::try_from(audio.len() * 4)
            .map_err(too_long)?
            .to_ne_bytes(),
    );
    frame.extend(header);
    frame.extend(audio.iter().flat_map(|sample| sample.to_ne_bytes()));
    socket.write_all(&frame)
}

pub(super) fn read_frame<T: DeserializeOwned>(
    socket: &mut UnixStream,
) -> std::io::Result<(T, Vec<f32>)> {
    let mut lengths = [0u8; 8];
    socket.read_exact(&mut lengths)?;
    let [a, b, c, d, e, f, g, h] = lengths;
    let header_len = u32::from_ne_bytes([a, b, c, d]) as usize;
    let body_len = u32::from_ne_bytes([e, f, g, h]) as usize;
    if header_len > HEADER_LIMIT || !body_len.is_multiple_of(4) {
        return Err(std::io::Error::other("malformed frame"));
    }
    let mut header = vec![0u8; header_len];
    socket.read_exact(&mut header)?;
    let mut body = vec![0u8; body_len];
    socket.read_exact(&mut body)?;
    let audio = body
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_ne_bytes(*bytes))
        .collect();
    Ok((serde_json::from_slice(&header)?, audio))
}

/// Entry point of the engine process. Never returns.
pub fn main() -> ! {
    // SAFETY: the service hands over the socket as descriptor 0; nothing
    // else in this process uses it.
    let socket = unsafe { UnixStream::from_raw_fd(0) };
    let load: Load = |library, model| {
        let (model, device) = super::library::Library::load(library, model)?;
        if !super::is_processor(&device) {
            // Its first work ever makes the card's programs, which takes
            // seconds: now, instead of in the first dictation. They depend
            // on the length, so this is as long as a usual recording. Real
            // work reports what fails.
            let silence = vec![0.0; 12 * 16_000];
            let _ = model
                .session()
                .and_then(|mut session| session.run(&silence, "en", &[]));
        }
        Ok((Box::new(model) as Box<dyn Model>, device))
    };
    serve(socket, load, HANGS)
}

/// End without exit handlers: they must not run under a decode, and the
/// graphics driver's can crash.
fn quit() -> ! {
    // SAFETY: ends the process; nothing here needs cleaning up.
    unsafe { libc::_exit(0) }
}

/// Who computes: one at a time, first come first served.
pub(super) struct Turns {
    line: Mutex<Line>,
    moved: Condvar,
}

struct Line {
    /// The next number to give out, and the one whose turn it is.
    next: u64,
    now: u64,
    /// The request that computes, and its last sign of life.
    request: u64,
    alive: Option<Instant>,
}

pub(super) static TURNS: Turns = Turns {
    line: Mutex::new(Line {
        next: 0,
        now: 0,
        request: 0,
        alive: None,
    }),
    moved: Condvar::new(),
};

struct Turn<'a>(&'a Turns);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.end();
    }
}

impl Turns {
    fn wait(&self, request: u64) -> Turn<'_> {
        self.begin(request);
        Turn(self)
    }

    fn begin(&self, request: u64) {
        let mut line = lock(&self.line);
        let number = line.next;
        line.next += 1;
        let mut line = self
            .moved
            .wait_while(line, |line| line.now != number)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        line.request = request;
        line.alive = Some(Instant::now());
    }

    fn end(&self) {
        let mut line = lock(&self.line);
        line.now += 1;
        line.alive = None;
        self.moved.notify_all();
    }

    /// Whoever has the turn lets the others go first, then goes on.
    pub(super) fn pass(&self) {
        let (request, others) = {
            let mut line = lock(&self.line);
            line.alive = Some(Instant::now());
            (line.request, line.next - line.now > 1)
        };
        if others {
            self.end();
            self.begin(request);
        }
    }

    /// The request that computes without a sign of life for `limit`.
    fn hung(&self, limit: Duration) -> Option<u64> {
        let line = lock(&self.line);
        let alive = line.alive.filter(|alive| alive.elapsed() >= limit)?;
        eprintln!("[engine] no progress for {:?}", alive.elapsed());
        Some(line.request)
    }
}

type Loaded = Result<(Box<dyn Model>, String), String>;
type Load = fn(&Path, &Path) -> Loaded;

struct Desk {
    load: Load,
    model: OnceLock<Box<dyn Model>>,
    /// Sessions between recordings; as many as ever worked at once.
    idle: Mutex<Vec<Box<dyn Session>>>,
    streams: Mutex<HashMap<u64, Box<dyn Session>>>,
}

/// Runs on the main thread, so losing the service ends any work at once.
pub(super) fn serve(mut requests: UnixStream, load: Load, hangs: Duration) -> ! {
    let replies = Arc::new(Mutex::new(requests.try_clone().expect("engine socket")));
    let desk = Arc::new(Desk {
        load,
        model: OnceLock::new(),
        idle: Mutex::default(),
        streams: Mutex::default(),
    });
    let answers = replies.clone();
    let watch = move || {
        loop {
            std::thread::sleep(hangs / 10);
            if let Some(id) = TURNS.hung(hangs) {
                let _ = write_frame(&mut lock(&answers), &(id, Reply::Hung), &[]);
                quit()
            }
        }
    };
    if std::thread::Builder::new().spawn(watch).is_err() {
        quit()
    }
    while let Ok(((id, request), audio)) = read_frame::<(u64, Request)>(&mut requests) {
        let (desk, replies) = (desk.clone(), replies.clone());
        let work = move || {
            let silent = matches!(request, Request::Close { .. });
            let answer = || {
                desk.answer(id, request, &audio)
                    .unwrap_or_else(Reply::Failed)
            };
            // Without an answer the service would wait for a long time.
            let Ok(reply) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(answer)) else {
                quit()
            };
            if !silent && write_frame(&mut lock(&replies), &(id, reply), &[]).is_err() {
                quit()
            }
        };
        if std::thread::Builder::new().spawn(work).is_err() {
            break;
        }
    }
    quit()
}

impl Desk {
    fn answer(&self, id: u64, request: Request, audio: &[f32]) -> Result<Reply, String> {
        let text = |text| {
            Reply::Text(Text {
                text,
                ..Text::default()
            })
        };
        let _turn = TURNS.wait(id);
        if let Request::Load { library, model } = &request {
            let (model, device) = (self.load)(library, model)?;
            let _ = self.model.set(model);
            return Ok(Reply::Loaded { device });
        }
        let model = self.model.get().ok_or("no model is loaded")?;
        let open = |stream| {
            let session = lock(&self.streams).remove(&stream);
            session.ok_or_else(|| "this stream is not open".to_string())
        };
        match request {
            Request::Load { .. } => unreachable!("handled above"),
            Request::Run {
                language,
                words,
                before,
            } => {
                let idle = lock(&self.idle).pop();
                let mut session = idle.map_or_else(|| model.session(), Ok)?;
                let result = session.run(audio, &language, &words, &before);
                lock(&self.idle).push(session);
                result.map(Reply::Text)
            }
            Request::Begin { stream, language } => {
                let mut session = model.session()?;
                session.begin(&language)?;
                lock(&self.streams).insert(stream, session);
                Ok(text(String::new()))
            }
            Request::Feed { stream } => {
                let mut session = open(stream)?;
                let heard = session.feed(audio);
                lock(&self.streams).insert(stream, session);
                heard.map(text)
            }
            Request::Finish { stream } => {
                let mut session = open(stream)?;
                session.feed(audio)?;
                session.finish().map(text)
            }
            Request::Close { stream } => {
                let _ = open(stream);
                Ok(text(String::new()))
            }
        }
    }
}
