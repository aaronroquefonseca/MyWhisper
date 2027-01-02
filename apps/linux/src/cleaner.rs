//! The text cleanup engine: one process of ours that holds one local
//! language model and corrects transcripts with it.
//!
//! The process is this program again, with llama.cpp's server library from
//! the downloaded [pack](crate::stt::CLEANUP_PACK_ID). It listens on a
//! socket file in a directory only this user can open, never on a port, and
//! it ends with the service.
//!
//! Most of a transcript comes back as it was. So the server guesses the next
//! words from the transcript itself and the model only checks the guess,
//! many words at a time. That changes how fast the answer comes, not what
//! it says.
//!
//! Like in [`crate::engine`], a graphics card that fails is followed by the
//! processor, Stop voids the tickets of earlier work, and a model that was
//! turned off on purpose stays off until a recording needs it. That can be
//! the one being made during the Stop: its text is still cleaned up.

use std::ffi::{CStr, CString, c_char, c_int};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::card::{self, REST as CARD_REST};
use crate::engine::{Phase, Spec, Status, lock, write_status};

/// Hidden argument that makes the app binary the cleanup process. The
/// directory of the pack and the server's own arguments follow.
pub const WORKER_ARG: &str = "--cleanup-worker";
/// Where the service mirrors [`Status`], in the state directory.
pub const STATUS_FILE: &str = "cleanup.json";

const STOPPED: &str = "the text cleanup engine was stopped";
const CLOSED: &str = "the text cleanup engine closed unexpectedly";
const STUCK: &str = "the text cleanup engine took too long";

/// Big models from a slow disk.
const LOAD_TIMEOUT: Duration = Duration::from_secs(180);
/// A long dictation on a slow processor.
pub(crate) const WORK_TIMEOUT: Duration = Duration::from_secs(180);
/// Instructions, transcript and answer, in tokens: about 40 minutes of speech.
const CONTEXT: &str = "16384";
/// Most words the server guesses at once, in tokens.
const GUESS: usize = 16;
const WARMUP: &str = "<transcript>One, two, three.</transcript>";
pub(crate) const AHEAD_TIMEOUT: Duration = Duration::from_millis(300);

/// A message to the model, and its answer.
pub(crate) type Turn = (String, String);

pub struct Cleaner {
    command: fn() -> Command,
    /// Held while the process starts, works or is replaced.
    work: Mutex<()>,
    state: Mutex<State>,
    /// Counts Stops.
    stops: AtomicU64,
    status_file: OnceLock<PathBuf>,
}

struct State {
    phase: Phase,
    /// Last model started, running or not.
    spec: Option<Spec>,
    server: Option<Arc<Server>>,
    /// The graphics card failed; the model runs on the processor.
    fell_back: bool,
    used: Instant,
    /// Model to leave off until a recording needs it.
    resting: Option<Spec>,
}

struct Server {
    child: Mutex<Child>,
    /// The process ends when this closes, also when the service crashes.
    _alive: Option<ChildStdin>,
    client: reqwest::blocking::Client,
    socket: PathBuf,
    /// How far [`Cleaner::practise`] got.
    practised: AtomicUsize,
}

enum Fault {
    /// The server said no; it is fine.
    Refused(String),
    /// The process is gone, or no longer of use.
    Lost(String),
}

impl Server {
    fn spawn(mut command: Command, spec: &Spec, cpu_only: bool) -> Result<Self, String> {
        static STARTED: AtomicU64 = AtomicU64::new(0);
        let failed = |e: &dyn std::fmt::Display| format!("the engine did not start: {e}");
        let socket = socket_dir().map_err(|e| failed(&e))?.join(format!(
            "{}-{}.sock",
            std::process::id(),
            STARTED.fetch_add(1, Ordering::SeqCst)
        ));
        // The limit of the system, with the final NUL.
        if socket.as_os_str().len() >= 108 {
            return Err(failed(&"the path of its socket is too long"));
        }
        let _ = std::fs::remove_file(&socket);
        // Settings for other llama.cpp programs of this user.
        for (name, _) in std::env::vars_os() {
            if name.as_bytes().starts_with(b"LLAMA_") || name.as_bytes().starts_with(b"GGML_") {
                command.env_remove(name);
            }
        }
        command
            .arg(&spec.library)
            .arg("-m")
            .arg(&spec.model)
            .arg("--host")
            .arg(&socket)
            .args(["--offline", "--no-ui", "--reasoning", "off"])
            .args(["-c", CONTEXT, "-np", "1", "--cache-ram", "0"])
            // The transcript is the draft of the answer.
            .args(["--spec-type", "ngram-simple"])
            .args(["--spec-ngram-simple-size-n", "2"])
            .args(["--spec-ngram-simple-size-m", &GUESS.to_string()])
            // Errors only: the rest could quote a transcript.
            .args(["-lv", "1"]);
        if cpu_only {
            command.args(["--device", "none"]);
        }
        let client = connect(socket.clone()).map_err(|e| failed(&e))?;
        let mut child = command
            .env_remove("MYWHISPER_DB_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| failed(&e))?;
        Ok(Self {
            _alive: child.stdin.take(),
            child: Mutex::new(child),
            client,
            socket,
            practised: AtomicUsize::new(0),
        })
    }

    fn alive(&self) -> bool {
        matches!(lock(&self.child).try_wait(), Ok(None))
    }

    fn kill(&self) {
        let mut child = lock(&self.child);
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }

    /// Wait until the model is loaded and has read the instructions, so the
    /// first transcript only waits for itself.
    fn warm_up(&self, system: &str) -> Result<(), Fault> {
        let deadline = Instant::now() + LOAD_TIMEOUT;
        let up = || {
            let ask = self.client.get("http://cleanup/health");
            ask.timeout(Duration::from_secs(5))
                .send()
                .is_ok_and(|answer| answer.status().is_success())
        };
        while !up() {
            if !self.alive() {
                return Err(Fault::Lost(CLOSED.to_string()));
            }
            if Instant::now() >= deadline {
                return Err(Fault::Lost(STUCK.to_string()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // Exercise decoding and the transcript-copy path as well as prompt
        // ingestion. A one-token reply never runs the next decode step.
        match self.ask(system, &[], WARMUP, 8) {
            // Instructions that are too long fail with the transcript too,
            // and no other way to run the model would change that.
            Ok(_) | Err(Fault::Refused(_)) => Ok(()),
            Err(lost) => Err(lost),
        }
    }

    /// Make the server guess exactly `size` tokens at once: that is how far
    /// back a pattern of this length repeats. Any tokens do.
    fn guess(&self, size: usize) -> Result<serde_json::Value, Fault> {
        let pattern = (5000..5000 + size).cycle().take((6 * size).max(24));
        let body = serde_json::json!({
            "prompt": pattern.collect::<Vec<_>>(),
            "n_predict": 2 * size + 20,
            "temperature": 0,
            "ignore_eos": true,
            "cache_prompt": false,
        });
        post(&self.client, "/completion", &body, WORK_TIMEOUT)
    }

    fn ask(
        &self,
        system: &str,
        before: &[Turn],
        user: &str,
        limit: usize,
    ) -> Result<serde_json::Value, Fault> {
        ask(&self.client, system, before, user, limit, WORK_TIMEOUT)
    }
}

fn connect(socket: PathBuf) -> reqwest::Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .unix_socket(socket)
        .no_proxy()
        // The server closes idle connections; a request that meets that
        // moment would look like a dead process.
        .pool_max_idle_per_host(0)
        .build()
}

fn ask(
    client: &reqwest::blocking::Client,
    system: &str,
    before: &[Turn],
    user: &str,
    limit: usize,
    timeout: Duration,
) -> Result<serde_json::Value, Fault> {
    let message = |role: &str, content: &str| serde_json::json!({"role": role, "content": content});
    let mut messages = vec![message("system", system)];
    for (user, answer) in before {
        messages.extend([message("user", user), message("assistant", answer)]);
    }
    messages.push(message("user", user));
    let body = serde_json::json!({
        "messages": messages,
        "temperature": 0,
        "cache_prompt": true,
        "max_tokens": limit,
    });
    post(client, "/v1/chat/completions", &body, timeout)
}

fn post(
    client: &reqwest::blocking::Client,
    path: &str,
    body: &serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, Fault> {
    let lost =
        |e: reqwest::Error| Fault::Lost(if e.is_timeout() { STUCK } else { CLOSED }.to_string());
    let answer = client
        .post(format!("http://cleanup{path}"))
        .timeout(timeout)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .map_err(lost)?;
    let status = answer.status();
    let text = answer.text().map_err(lost)?;
    if status.is_server_error() {
        // A card that failed at work; the process may live on.
        return Err(Fault::Lost(format!("the engine answered {status}")));
    }
    if !status.is_success() {
        return Err(Fault::Refused(format!("the engine answered {status}")));
    }
    serde_json::from_str(&text)
        .map_err(|e| Fault::Refused(format!("answer: {}", crate::diagnostics::json(&e))))
}

/// An answer much longer than the transcript is not a correction.
fn longest_answer(text: &str) -> usize {
    text.len() / 2 + 256
}

/// `text` corrected by the engine the service has running, asked from the
/// settings window. `None` when there is no such engine.
pub fn ask_service(system: &str, text: &str) -> Option<Result<String, String>> {
    let own = std::process::id().to_string();
    let newest = std::fs::read_dir(socket_dir().ok()?)
        .ok()?
        .flatten()
        .filter(|socket| {
            // Named after the process it belongs to.
            let name = socket.file_name();
            let owner = name.to_str().and_then(|name| name.split_once('-'));
            owner.is_some_and(|(pid, _)| pid != own && Path::new("/proc").join(pid).exists())
        })
        .max_by_key(|socket| socket.metadata().and_then(|m| m.modified()).ok())?;
    let answer = connect(newest.path())
        .map_err(|e| e.to_string())
        .and_then(|client| {
            ask(
                &client,
                system,
                &[],
                text,
                longest_answer(text),
                WORK_TIMEOUT,
            )
            .map_err(|fault| match fault {
                Fault::Refused(e) | Fault::Lost(e) => e,
            })
        });
    Some(answer.and_then(|answer| crate::provider_contract::chat_answer(&answer)))
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Short paths only fit a socket's name, so not in the data directory.
fn socket_dir() -> std::io::Result<PathBuf> {
    let base = match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => crate::paths::AppPaths::create()?.state_dir,
    };
    let dir = base.join("mywhisper-cleanup");
    crate::private_fs::directory(&dir)?;
    Ok(dir)
}

impl State {
    fn unload(&mut self) {
        self.fell_back = false;
        if let Some(server) = self.server.take() {
            server.kill();
        }
    }
}

impl Cleaner {
    fn new(command: fn() -> Command) -> Self {
        Self {
            command,
            work: Mutex::new(()),
            state: Mutex::new(State {
                phase: Phase::Off,
                spec: None,
                server: None,
                fell_back: false,
                used: Instant::now(),
                resting: None,
            }),
            stops: AtomicU64::new(0),
            status_file: OnceLock::new(),
        }
    }

    /// Mirror every status change to `path`, for the settings window. For
    /// the start of the service: sockets of one that crashed are removed.
    pub fn publish_to(&self, path: PathBuf) {
        let left = socket_dir().and_then(std::fs::read_dir);
        for socket in left.into_iter().flatten().flatten() {
            // Named after its service, which may be another one that runs.
            let name = socket.file_name();
            let owner = name.to_str().and_then(|name| name.split_once('-'));
            if owner.is_some_and(|(pid, _)| !Path::new("/proc").join(pid).exists()) {
                let _ = std::fs::remove_file(socket.path());
            }
        }
        let _ = self.status_file.set(path);
        let mut state = lock(&self.state);
        let phase = state.phase.clone();
        self.enter(&mut state, phase);
    }

    fn enter(&self, state: &mut State, phase: Phase) {
        state.phase = phase;
        let status = Status {
            phase: state.phase.clone(),
            model: state.spec.as_ref().map(|spec| spec.id.to_string()),
            device: state.fell_back.then(|| "CPU".to_string()),
        };
        if let Some(path) = self.status_file.get()
            && let Ok(json) = serde_json::to_vec(&status)
        {
            write_status(path, &json);
        }
    }

    fn fail(&self, state: &mut State, error: &str) {
        eprintln!("[cleanup] {error}");
        state.unload();
        state.resting = state.spec.clone();
        self.enter(state, Phase::Failed(error.to_string()));
    }

    /// Permission to start the engine, valid until the next Stop.
    pub fn ticket(&self) -> u64 {
        self.stops.load(Ordering::SeqCst)
    }

    /// Turn the engine off now, whatever it is doing, and free its memory.
    pub fn stop(&self) {
        let mut state = lock(&self.state);
        self.stops.fetch_add(1, Ordering::SeqCst);
        state.resting = state.spec.clone();
        state.unload();
        self.enter(&mut state, Phase::Off);
    }

    /// Load `spec` ahead of the transcript that will need it, unless the
    /// engine is at work: the transcript waits for that anyway. `before` runs
    /// only when it is not, so many calls don't wait there together.
    pub fn prepare(
        &self,
        spec: &Spec,
        ticket: u64,
        system: &str,
        before: impl FnOnce(),
    ) -> Result<(), String> {
        let Ok(_work) = self.work.try_lock() else {
            return Ok(());
        };
        before();
        self.running(spec, ticket, system, false).map(drop)
    }

    /// Unload a model that is idle or no longer `wanted`, and with `warm`
    /// load the wanted one ahead of time.
    pub fn tidy(&self, wanted: Option<&Spec>, warm: bool, idle: Option<Duration>, system: &str) {
        let Ok(_work) = self.work.try_lock() else {
            return;
        };
        let ticket = {
            let mut state = lock(&self.state);
            if let Some(server) = state.server.clone() {
                let unused = state.used.elapsed();
                let expired = idle.is_some_and(|limit| unused >= limit)
                    || (state.fell_back
                        && unused >= CARD_REST
                        && state
                            .spec
                            .as_ref()
                            .is_none_or(|spec| card::failures(spec.id).1.is_zero()));
                if !server.alive() {
                    self.fail(&mut state, CLOSED);
                } else if expired || state.spec.as_ref() != wanted {
                    if expired {
                        state.resting = state.spec.clone();
                    }
                    state.unload();
                    self.enter(&mut state, Phase::Off);
                }
            }
            if !warm {
                // Turning it back on is a new request to start.
                state.resting = None;
                return;
            }
            if state.server.is_some() || state.resting.as_ref() == wanted {
                return;
            }
            self.ticket()
        };
        if let Some(spec) = wanted {
            // It reports its own errors.
            let _ = self.running(spec, ticket, system, false);
        }
    }

    /// The server, if it is ready on the graphics card.
    fn on_card(&self) -> Option<Arc<Server>> {
        let state = lock(&self.state);
        let on_card = state.spec.as_ref().is_some_and(|spec| !spec.cpu_only);
        let ready = state.phase == Phase::Ready && !state.fell_back && on_card;
        state.server.clone().filter(|_| ready)
    }

    /// A graphics card compiles a program for each number of tokens it works
    /// on at once, when that number first comes up. That takes up to 10 s, so
    /// it is done here while nobody waits. One size at a time: a transcript
    /// goes first, and the rest follows on the next call.
    pub fn practise(&self, system: &str, busy: impl Fn() -> bool) {
        loop {
            let Ok(_work) = self.work.try_lock() else {
                return;
            };
            let Some(server) = self.on_card().filter(|_| !busy()) else {
                return;
            };
            let size = server.practised.load(Ordering::SeqCst) + 1;
            if size > GUESS + 1 {
                return;
            }
            server.practised.store(size, Ordering::SeqCst);
            let done = if size <= GUESS {
                server.guess(size)
            } else {
                // It has to have the instructions at hand again.
                server.ask(system, &[], WARMUP, 1)
            };
            // The next transcript, or `tidy`, deals with a server that is gone.
            if done.is_err() {
                return;
            }
        }
    }

    /// The running server, or a new one, on the `processor` if asked. The
    /// caller holds `work`.
    fn running(
        &self,
        spec: &Spec,
        ticket: u64,
        system: &str,
        processor: bool,
    ) -> Result<Arc<Server>, String> {
        {
            let mut state = lock(&self.state);
            if self.ticket() != ticket {
                return Err(STOPPED.to_string());
            }
            if let Some(server) = state.server.clone()
                && state.spec.as_ref() == Some(spec)
                && server.alive()
            {
                state.used = Instant::now();
                return Ok(server);
            }
            state.unload();
            state.spec = Some(spec.clone());
        }
        let (failures, rest) = card::failures(spec.id);
        let rests = !spec.cpu_only && !processor && !rest.is_zero();
        let attempts: &[bool] = if spec.cpu_only || processor || rests {
            &[true]
        } else {
            &[false, true]
        };
        let mut error = String::new();
        for &cpu_only in attempts {
            let server = {
                let mut state = lock(&self.state);
                if self.ticket() != ticket {
                    return Err(STOPPED.to_string());
                }
                match Server::spawn((self.command)(), spec, cpu_only) {
                    Ok(server) => {
                        let server = Arc::new(server);
                        state.server = Some(server.clone());
                        self.enter(&mut state, Phase::Starting);
                        server
                    }
                    Err(e) => {
                        error = e;
                        continue;
                    }
                }
            };
            let result = server.warm_up(system);
            let mut state = lock(&self.state);
            if self.ticket() != ticket {
                return Err(STOPPED.to_string());
            }
            match result {
                Ok(()) => {
                    eprintln!("[cleanup] {} ready (processor only: {cpu_only})", spec.id);
                    state.fell_back = cpu_only && !spec.cpu_only;
                    if state.fell_back && !rests {
                        card::failed(spec.id, failures + 1);
                    }
                    state.resting = None;
                    state.used = Instant::now();
                    self.enter(&mut state, Phase::Ready);
                    return Ok(server);
                }
                Err(Fault::Refused(e) | Fault::Lost(e)) => error = e,
            }
            eprintln!(
                "[cleanup] {} (processor only: {cpu_only}): {error}",
                spec.id
            );
            state.unload();
        }
        self.fail(&mut lock(&self.state), &error);
        Err(error)
    }

    /// A pause may end before the answer is needed. Only borrow an idle,
    /// already loaded GPU model, never start a worker or retry on CPU.
    pub(crate) fn try_ahead(
        &self,
        spec: &Spec,
        ticket: u64,
        system: &str,
        before: &[Turn],
        user: &str,
        limit: Duration,
    ) -> Option<String> {
        // A short try is of no use after a wait.
        let _work = match limit {
            AHEAD_TIMEOUT => self.work.try_lock().ok()?,
            _ => lock(&self.work),
        };
        let server = {
            let state = lock(&self.state);
            if self.ticket() != ticket
                || state.phase != Phase::Ready
                || state.fell_back
                || spec.cpu_only
                || state.spec.as_ref() != Some(spec)
            {
                return None;
            }
            state.server.clone()?
        };
        let answer = ask(
            &server.client,
            system,
            before,
            user,
            longest_answer(user),
            limit,
        )
        .ok()?;
        let text = crate::provider_contract::chat_answer(&answer).ok()?;
        (self.ticket() == ticket && !text.trim().is_empty()).then(|| text.trim().to_owned())
    }

    /// `text` corrected as `system` says, loading `spec` first when needed.
    /// It goes on from what was asked `before`.
    pub fn clean(
        &self,
        spec: &Spec,
        ticket: u64,
        system: &str,
        before: &[Turn],
        text: &str,
    ) -> Result<String, String> {
        let limit = longest_answer(text);
        let _work = lock(&self.work);
        let mut processor = spec.cpu_only;
        loop {
            let server = self.running(spec, ticket, system, processor)?;
            {
                let mut state = lock(&self.state);
                if self.ticket() == ticket {
                    self.enter(&mut state, Phase::Busy);
                }
            }
            let started = Instant::now();
            let answer = server.ask(system, before, text, limit);
            eprintln!(
                "[cleanup] model request took {} ms",
                started.elapsed().as_millis()
            );
            let mut state = lock(&self.state);
            if self.ticket() != ticket {
                return Err(STOPPED.to_string());
            }
            state.used = Instant::now();
            let error = match answer {
                Ok(answer) => {
                    self.enter(&mut state, Phase::Ready);
                    if !processor && !state.fell_back {
                        card::forget(spec.id);
                    }
                    return crate::provider_contract::chat_answer(&answer);
                }
                Err(Fault::Refused(error)) => {
                    self.enter(&mut state, Phase::Ready);
                    return Err(error);
                }
                Err(Fault::Lost(error)) => error,
            };
            let on_card = !processor && !state.fell_back;
            self.fail(&mut state, &error);
            if !on_card || error == STUCK {
                return Err(error);
            }
            processor = true;
        }
    }
}

/// The service's cleanup engine.
pub fn cleaner() -> &'static Cleaner {
    static CLEANER: OnceLock<Cleaner> = OnceLock::new();
    CLEANER.get_or_init(|| {
        Cleaner::new(|| {
            use std::os::unix::process::CommandExt;
            let mut command = Command::new("/proc/self/exe");
            command.arg0("mywhisper-cleanup").arg(WORKER_ARG);
            command
        })
    })
}

/// Entry point of the cleanup process: becomes llama.cpp's server. Never
/// returns.
pub fn worker_main() -> ! {
    let mut args = std::env::args_os().skip(2);
    let error = match args.next() {
        Some(library) => serve(Path::new(&library), args.map(OsStringExt::into_vec)),
        None => "no engine given".to_string(),
    };
    eprintln!("[cleanup] {error}");
    quit(1)
}

/// End without exit handlers: the graphics driver's can crash.
fn quit(code: c_int) -> ! {
    // SAFETY: ends the process; nothing here needs cleaning up.
    unsafe { libc::_exit(code) }
}

/// Only returns when it could not start.
fn serve(dir: &Path, args: impl Iterator<Item = Vec<u8>>) -> String {
    let watch = std::thread::Builder::new().spawn(|| {
        // Nothing is ever written: this ends when the service does.
        let _ = std::io::stdin().read(&mut [0]);
        quit(0)
    });
    if let Err(e) = watch {
        return e.to_string();
    }
    // The server looks for the pack's other libraries here.
    if let Err(e) = std::env::set_current_dir(dir) {
        return e.to_string();
    }
    let path = dir.join("libllama-server-impl.so");
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return "path contains NUL".to_string();
    };
    let args: Result<Vec<CString>, _> = std::iter::once(b"llama-server".to_vec())
        .chain(args)
        .map(CString::new)
        .collect();
    let Ok(args) = args else {
        return "argument contains NUL".to_string();
    };
    let mut argv: Vec<*mut c_char> = args.iter().map(|arg| arg.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    // SAFETY: a NUL-terminated path; the pack is a verified download and
    // finds its own libraries next to itself.
    let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    // `int llama_server(int, char **)`, as the pinned release exports it.
    // SAFETY: only used when the library loaded.
    let main = (!handle.is_null())
        .then(|| unsafe { libc::dlsym(handle, c"_Z12llama_serveriPPc".as_ptr()) })
        .filter(|main| !main.is_null());
    let Some(main) = main else {
        // SAFETY: describes the failure above, as a NUL-terminated string.
        let reason = unsafe { libc::dlerror() };
        if reason.is_null() {
            return "the text cleanup engine did not load".to_string();
        }
        // SAFETY: checked above.
        return unsafe { CStr::from_ptr(reason) }
            .to_string_lossy()
            .into_owned();
    };
    // SAFETY: the signature above; `argv` outlives the call.
    let code = unsafe {
        let main: extern "C" fn(c_int, *mut *mut c_char) -> c_int = std::mem::transmute(main);
        main(args.len() as c_int, argv.as_mut_ptr())
    };
    quit(code)
}

#[cfg(test)]
mod tests;
