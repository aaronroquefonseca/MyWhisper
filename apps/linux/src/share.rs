//! Sharing: other devices transcribe with this computer's speech model.
//!
//! One HTTP server on the one port the user picks, only while sharing is
//! on. The speech engine itself has no port; this is the only way in.
//! On the network every request needs the password.
//!
//! It answers at the address the phone apps use (OpenAI's transcription
//! format) and at `/inference`, whisper-server's, for proxies set up for
//! earlier versions.

use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request, Response, StatusCode, header};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, oneshot};

use crate::audio::{ENGINE_RATE, Resampler};
use crate::settings::SharingSettings;
use crate::store::Store;

/// Where the service reports [`Status`], in the state directory.
pub const STATUS_FILE: &str = "share.json";
/// Shorter passwords are not accepted for the network.
pub const MIN_PASSWORD: usize = 8;

/// Half an hour of plain 16 kHz audio.
const MAX_BODY: usize = 64 * 1024 * 1024;
/// Compressed audio grows when it is unpacked.
const MAX_SECONDS: usize = 60 * 60;
const MAX_CONNECTIONS: usize = 16;
const HEAD_TIMEOUT: Duration = Duration::from_secs(15);
const BODY_TIMEOUT: Duration = Duration::from_secs(120);
/// Makes guessing passwords slow.
const REFUSAL_DELAY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    #[default]
    Off,
    On {
        port: u16,
        network: bool,
    },
    Failed {
        port: u16,
        /// Another program uses the port.
        taken: bool,
    },
}

/// What to transcribe, as another device sent it.
#[derive(Debug, PartialEq)]
pub struct Job {
    pub audio: Vec<f32>,
    pub language: Option<String>,
    pub words: Vec<String>,
}

type Transcribe = Arc<dyn Fn(Job) -> Result<String, String> + Send + Sync>;

/// A new password: 80 random bits, without letters that look alike.
pub fn new_password() -> String {
    const LETTERS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).expect("rng");
    let letters: Vec<u8> = raw.iter().map(|b| LETTERS[(b % 32) as usize]).collect();
    letters
        .chunks(4)
        .map(String::from_utf8_lossy)
        .collect::<Vec<_>>()
        .join("-")
}

/// Whether these settings may be served: never to the network without a
/// password.
pub fn allowed(s: &SharingSettings) -> bool {
    s.enabled && s.port != 0 && (!s.network || s.password.trim().len() >= MIN_PASSWORD)
}

/// Runs until dropped. Dropping frees the port and cuts connections.
struct Server {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Everything a request needs.
struct Shared {
    /// Hash of the password; `None` for this computer only.
    password: Option<[u8; 32]>,
    transcribe: Transcribe,
    /// For the recordings that are transcribed at once.
    slots: Arc<Semaphore>,
}

fn serve(settings: &SharingSettings, transcribe: Transcribe) -> std::io::Result<Server> {
    let host = if settings.network {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    let listener = TcpListener::bind(SocketAddr::from((host, settings.port)))?;
    listener.set_nonblocking(true)?;
    let shared = Arc::new(Shared {
        password: settings
            .network
            .then(|| Sha256::digest(settings.password.trim()).into()),
        transcribe,
        slots: Arc::new(Semaphore::new(settings.at_once.clamp(1, 4))),
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stop, stopped) = oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("share".into())
        .spawn(move || {
            runtime.block_on(async {
                match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => {
                        tokio::spawn(accept(listener, shared));
                        let _ = stopped.await;
                    }
                    Err(e) => eprintln!("[share] {e}"),
                }
            });
            // A transcript nobody waits for may finish on its own.
            runtime.shutdown_background();
        })?;
    Ok(Server {
        stop: Some(stop),
        thread: Some(thread),
    })
}

async fn accept(listener: tokio::net::TcpListener, shared: Arc<Shared>) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                // Out of file handles, for example: do not spin.
                eprintln!("[share] accept: {e}");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let shared = shared.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let service = hyper::service::service_fn(move |request| {
                let shared = shared.clone();
                async move { Ok::<_, Infallible>(answer(request, &shared).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEAD_TIMEOUT)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

type Reply = Response<Full<Bytes>>;

fn reply(status: StatusCode, body: serde_json::Value) -> Reply {
    let mut response = Response::new(Full::new(Bytes::from(body.to_string())));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}

fn refuse(status: StatusCode, message: &str) -> Reply {
    reply(status, serde_json::json!({"error": {"message": message}}))
}

fn admitted(request: &Request<Incoming>, password: Option<&[u8; 32]>) -> bool {
    // Bytes, not text: passwords can have accents.
    let header = |name| request.headers().get(name).map(|value| value.as_bytes());
    let Some(password) = password else {
        // This computer only: keep web pages in its browser out.
        return header(header::ORIGIN).is_none();
    };
    header(header::AUTHORIZATION)
        .and_then(|value| value.split_at_checked(7))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case(b"bearer "))
        // Comparing hashes tells nothing about the password by its timing.
        .is_some_and(|(_, given)| Sha256::digest(given.trim_ascii())[..] == password[..])
}

async fn answer(request: Request<Incoming>, shared: &Shared) -> Reply {
    if !admitted(&request, shared.password.as_ref()) {
        tokio::time::sleep(REFUSAL_DELAY).await;
        // Most apps read the answer only after they sent everything.
        let mut body = request.into_body();
        let _ = tokio::time::timeout(HEAD_TIMEOUT, async {
            while let Some(Ok(_)) = body.frame().await {}
        })
        .await;
        return refuse(StatusCode::UNAUTHORIZED, "wrong or missing password");
    }
    match (request.method(), request.uri().path()) {
        (&Method::POST, "/v1/audio/transcriptions" | "/inference") => {}
        (&Method::GET, "/v1/models") => {
            // Apps check the connection with it. Any name works.
            return reply(
                StatusCode::OK,
                serde_json::json!({"object": "list", "data": [{"id": "mywhisper", "object": "model"}]}),
            );
        }
        _ => return refuse(StatusCode::NOT_FOUND, "nothing here"),
    }
    let boundary = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(boundary);
    let Some(boundary) = boundary else {
        return refuse(StatusCode::BAD_REQUEST, "expected multipart/form-data");
    };
    let body = Limited::new(request.into_body(), MAX_BODY).collect();
    let body = match tokio::time::timeout(BODY_TIMEOUT, body).await {
        Ok(Ok(body)) => body.to_bytes(),
        Ok(Err(e)) if e.is::<http_body_util::LengthLimitError>() => {
            return refuse(StatusCode::PAYLOAD_TOO_LARGE, "the audio is too long");
        }
        _ => return refuse(StatusCode::BAD_REQUEST, "the audio did not arrive"),
    };
    // First come, first served. Who hangs up leaves the line.
    let slot = shared.slots.clone().acquire_owned().await;
    let transcribe = shared.transcribe.clone();
    // shortcut: a transcript goes on after its device hangs up; cancel it
    // when that turns out to block people.
    let work = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let job = read_job(&body, &boundary).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        drop(body);
        transcribe(job).map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e))
    });
    match work.await {
        Ok(Ok(text)) => reply(StatusCode::OK, serde_json::json!({ "text": text })),
        Ok(Err((status, error))) => refuse(status, &error),
        Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "the request failed"),
    }
}

fn boundary(content_type: &str) -> Option<String> {
    let (kind, rest) = content_type.split_once(';')?;
    kind.trim()
        .eq_ignore_ascii_case("multipart/form-data")
        .then(|| parameter(rest, "boundary"))
        .flatten()
}

/// `name="value"` in a header's list of parameters.
fn parameter(list: &str, name: &str) -> Option<String> {
    list.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().trim_matches('"').to_string())
            .filter(|value| !value.is_empty())
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The fields of a multipart/form-data body, in order.
fn fields<'a>(body: &'a [u8], boundary: &str) -> Vec<(String, &'a [u8])> {
    let open = format!("--{boundary}");
    let close = format!("\r\n--{boundary}");
    let mut fields = Vec::new();
    let Some(start) = find(body, open.as_bytes()) else {
        return fields;
    };
    let mut rest = &body[start + open.len()..];
    // The last boundary ends with `--` instead of a line break.
    while let Some(part) = rest.strip_prefix(b"\r\n") {
        let (Some(head), Some(end)) = (find(part, b"\r\n\r\n"), find(part, close.as_bytes()))
        else {
            break;
        };
        let name = String::from_utf8_lossy(&part[..head])
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case("content-disposition"))
            .and_then(|(_, value)| parameter(value, "name"));
        if let (Some(name), Some(value)) = (name, part.get(head + 4..end)) {
            fields.push((name, value));
        }
        rest = &part[end + close.len()..];
    }
    fields
}

fn read_job(body: &[u8], boundary: &str) -> Result<Job, String> {
    let fields = fields(body, boundary);
    let field = |name: &str| fields.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
    let text = |name: &str| {
        field(name)
            .map(|value| String::from_utf8_lossy(value).trim().to_string())
            .filter(|value| !value.is_empty())
    };
    Ok(Job {
        audio: decode(field("file").ok_or("the file field is missing")?.to_vec())?,
        // "es-ES" is "es" to the models.
        language: text("language")
            .and_then(|code| Some(code.split(['-', '_']).next()?.to_lowercase())),
        // The apps send their dictionary words here, separated by commas.
        words: text("prompt")
            .map(|words| words.split(',').map(|w| w.trim().to_string()).collect())
            .unwrap_or_default(),
    })
}

/// Any format the sound library reads, as 16 kHz mono.
fn decode(file: Vec<u8>) -> Result<Vec<f32>, String> {
    use rodio::Source;
    let sound = rodio::Decoder::new(std::io::Cursor::new(file))
        .map_err(|_| "the audio format is not supported")?;
    let channels = usize::from(sound.channels().get());
    let rate = sound.sample_rate().get();
    let limit = MAX_SECONDS * rate as usize;
    let mut mono: Vec<i16> = Vec::new();
    let mut frame = Vec::with_capacity(channels);
    for sample in sound {
        frame.push(sample);
        if frame.len() == channels {
            if mono.len() == limit {
                return Err("the audio is too long".into());
            }
            let mixed = frame.iter().sum::<f32>() / channels as f32;
            mono.push((mixed.clamp(-1.0, 1.0) * 32767.0) as i16);
            frame.clear();
        }
    }
    if mono.is_empty() {
        return Err("the audio is empty".into());
    }
    let mut audio = Resampler::resample_all(rate, &mono);
    // Models want at least a moment of sound.
    audio.resize(audio.len().max(ENGINE_RATE as usize / 2), 0.0);
    Ok(audio)
}

/// Woken when the settings window changed something.
static CHANGED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Apply the saved settings now instead of at the next look.
pub fn refresh() {
    *CHANGED.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    CHANGED.1.notify_all();
}

fn wait_for_change(limit: Duration) {
    let changed = CHANGED.0.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut changed, _) = CHANGED
        .1
        .wait_timeout_while(changed, limit, |changed| !*changed)
        .unwrap_or_else(PoisonError::into_inner);
    *changed = false;
}

/// Earlier versions could open their speech servers to the network. Keep
/// that working for the people who chose it, now with a password.
fn adopt_old_setting(store: &Store) {
    let mut settings = store.load_settings();
    if !std::mem::take(&mut settings.stt.lan_expose) {
        return;
    }
    let port = settings.stt.server_port.trim().parse().unwrap_or(0);
    settings.sharing = SharingSettings {
        enabled: true,
        network: true,
        port: if port == 0 {
            settings.sharing.port
        } else {
            port
        },
        password: new_password(),
        ..settings.sharing
    };
    match store.save_settings(&settings) {
        Ok(()) => eprintln!("[share] taken over from the earlier network setting"),
        Err(e) => eprintln!("[share] settings: {e}"),
    }
}

/// Keep the server in line with the settings. Engine owner only: call
/// from the service.
pub fn spawn_watcher(db_path: PathBuf, state_dir: &Path) {
    let status_file = state_dir.join(STATUS_FILE);
    let publish = move |status: Status| {
        if let Ok(json) = serde_json::to_vec(&status) {
            crate::engine::write_status(&status_file, &json);
        }
    };
    let data_dir = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let transcribe: Transcribe = {
        let db_path = db_path.clone();
        Arc::new(move |job| {
            let stt = Store::open(&db_path)
                .map_err(|e| e.to_string())?
                .load_settings()
                .stt;
            crate::transcribe::shared_transcribe(&stt, &data_dir, &job)
        })
    };
    let spawned = crate::runtime::spawn_dedicated("share-watcher", move || {
        /// A port another program holds may come free.
        const RETRY: Duration = Duration::from_secs(10);
        publish(Status::Off);
        if let Ok(store) = Store::open(&db_path) {
            adopt_old_setting(&store);
        }
        let mut applied: Option<SharingSettings> = None;
        let mut server: Option<Server> = None;
        let mut failed: Option<Instant> = None;
        loop {
            if let Ok(store) = Store::open(&db_path) {
                let wanted = store.load_settings().sharing;
                if applied.as_ref() != Some(&wanted)
                    || failed.is_some_and(|at| at.elapsed() >= RETRY)
                {
                    // Frees the port before it is taken again.
                    drop(server.take());
                    failed = None;
                    publish(if !allowed(&wanted) {
                        Status::Off
                    } else {
                        let port = wanted.port;
                        match serve(&wanted, transcribe.clone()) {
                            Ok(running) => {
                                server = Some(running);
                                Status::On {
                                    port,
                                    network: wanted.network,
                                }
                            }
                            Err(e) => {
                                eprintln!("[share] port {port}: {e}");
                                failed = Some(Instant::now());
                                Status::Failed {
                                    port,
                                    taken: e.kind() == std::io::ErrorKind::AddrInUse,
                                }
                            }
                        }
                    });
                    applied = Some(wanted);
                }
            }
            wait_for_change(Duration::from_secs(2));
        }
    });
    if let Err(e) = spawned {
        eprintln!("[share] {e}");
    }
}

#[cfg(test)]
mod tests;
