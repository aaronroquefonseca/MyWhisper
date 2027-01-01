//! The speech engine: one process of ours that holds one local model.
//!
//! The service starts it, talks to it over a private socket pair and
//! stops it. It opens no port, so nothing else can reach it, and it dies
//! with the service. This module owns its whole life; every other part
//! asks for a transcript and never deals with processes.
//!
//! Rules:
//! - Starting and replacing happen one at a time (`changing`). Stop does
//!   not wait for them: it only needs `state`, so it acts at once.
//! - A recording takes a [`ticket`](Engine::ticket) when it begins. Stop
//!   voids all tickets, so work from before it cannot start the engine
//!   again; the next recording can.
//! - Whatever turned a model off on purpose (Stop, being idle, a
//!   failure) is remembered in `resting`, so [`tidy`](Engine::tidy) does
//!   not bring it back by itself.
//! - Several recordings can be under way at once. They share the model and
//!   take turns in the engine process, so a short one never waits for a
//!   long one to end.
//! - When the process dies under several of them, nobody knows whose fault
//!   it was. Each is tried again alone, and only one that ends the process
//!   alone fails.
//! - A model that fell back to the processor returns to the graphics card
//!   after a while without use, at a growing distance if that fails.

mod library;
mod speed;
mod worker;

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::card::{self, REST as CARD_REST};
use worker::{Reply, Request, read_frame, write_frame};
pub use worker::{Text, main as worker_main};

/// Hidden argument that makes the app binary the engine process.
pub const WORKER_ARG: &str = "--engine-worker";
/// Where the service mirrors [`Status`], in the state directory.
pub const STATUS_FILE: &str = "engine.json";
/// Error of work that Stop interrupted.
pub const STOPPED: &str = "the speech engine was stopped";

const STUCK: &str = "the speech engine took too long";
const CLOSED: &str = "the speech engine closed unexpectedly";

/// Big models from a slow disk.
const LOAD_TIMEOUT: Duration = Duration::from_secs(180);

/// What to run: replacing any part of it needs a new process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    /// Registry id of the model.
    pub id: &'static str,
    /// Directory of the engine pack.
    pub library: PathBuf,
    pub model: PathBuf,
    /// Never touch the graphics card.
    pub cpu_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Off,
    Starting,
    Ready,
    Busy,
    Stopping,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub phase: Phase,
    /// Registry id of the model the phase is about.
    pub model: Option<String>,
    /// Device the model runs on, as the engine names it.
    pub device: Option<String>,
}

pub struct Engine {
    command: fn() -> Command,
    /// Held while starting or replacing the process.
    changing: Mutex<()>,
    state: Mutex<State>,
    /// Held for writing by a recording that has to run alone. Everything
    /// else waits for all of those, but only after a crash.
    lane: RwLock<()>,
    /// Counts Stops. Changed under `state`; read without it, because the
    /// key press that takes a ticket must never wait.
    stops: AtomicU64,
    status_file: OnceLock<PathBuf>,
}

struct State {
    phase: Phase,
    /// Last model started, running or not.
    spec: Option<Spec>,
    worker: Option<Arc<Worker>>,
    device: Option<String>,
    /// The card held this model at least once.
    card_seen: bool,
    /// Falls back to the processor since the card last did its work.
    card_failures: u32,
    /// When to try the card again after those.
    card_retry: Instant,
    used: Instant,
    /// Model to leave off until something asks for it.
    resting: Option<Spec>,
    streams: u64,
}

struct Worker {
    /// To send requests; held for one at a time.
    link: Mutex<UnixStream>,
    /// Second handle, to hang up while `link` is held.
    hangup: UnixStream,
    calls: Arc<Calls>,
    child: Mutex<Child>,
    jobs: AtomicUsize,
}

/// Requests that wait for their reply, by number.
#[derive(Default)]
struct Calls {
    /// `None` once the process is gone.
    open: Mutex<Option<HashMap<u64, mpsc::Sender<Reply>>>>,
    last: AtomicU64,
    closed: Condvar,
    /// The process ended under more than one request, or one that hung was
    /// named: the ones still open are not to blame.
    shared_end: AtomicBool,
    /// The process ends on purpose: nobody is to blame.
    replaced: AtomicBool,
}

enum Fault {
    /// The model answered with an error; the process is fine.
    Refused(String),
    /// The process is gone. `blamed`: this request ended it.
    Lost { error: String, blamed: bool },
}

/// The settings window reads these files at any moment, so they are
/// replaced whole.
pub(crate) fn write_status(path: &Path, json: &[u8]) {
    let fresh = path.with_extension("tmp");
    let _ = std::fs::write(&fresh, json).and_then(|()| std::fs::rename(&fresh, path));
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Worker {
    /// For requests without a reply.
    fn tell(&self, request: Request) {
        let _ = write_frame(&mut lock(&self.link), &(0u64, request), &[]);
    }

    fn spawn(mut command: Command, cpu_only: bool) -> std::io::Result<Self> {
        let (ours, theirs) = UnixStream::pair()?;
        if cpu_only {
            command.env("TRANSCRIBE_BACKENDS", "cpu");
        }
        let child = command
            .env_remove("MYWHISPER_DB_KEY")
            // For programs that compute all day. [`speed`] asks only when needed.
            .env_remove("CUDA_DISABLE_PERF_BOOST")
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .stdout(Stdio::null())
            .spawn()?;
        let calls = Arc::new(Calls::default());
        *lock(&calls.open) = Some(HashMap::new());
        let (mut replies, waiting) = (ours.try_clone()?, calls.clone());
        std::thread::Builder::new().spawn(move || {
            let mut hung = false;
            while let Ok(((number, reply), _)) = read_frame::<(u64, Reply)>(&mut replies) {
                hung |= matches!(reply, Reply::Hung);
                if let Some(caller) = waiting.close(number) {
                    let _ = caller.send(reply);
                }
            }
            // Every caller still waiting learns that the process is gone.
            let mut open = lock(&waiting.open);
            let several = open.as_ref().is_some_and(|open| open.len() > 1);
            waiting.shared_end.store(hung || several, Ordering::SeqCst);
            *open = None;
            drop(open);
            waiting.closed.notify_all();
        })?;
        Ok(Self {
            hangup: ours.try_clone()?,
            link: Mutex::new(ours),
            calls,
            child: Mutex::new(child),
            jobs: AtomicUsize::new(0),
        })
    }

    fn call(&self, request: &Request, audio: &[f32], limit: Duration) -> Result<Reply, Fault> {
        let lost = |error: &str, blamed| Fault::Lost {
            error: error.to_string(),
            blamed,
        };
        let number = self.calls.last.fetch_add(1, Ordering::SeqCst);
        let (caller, reply) = mpsc::channel();
        match &mut *lock(&self.calls.open) {
            Some(open) => open.insert(number, caller),
            None => return Err(lost(CLOSED, false)),
        };
        let sent = write_frame(&mut lock(&self.link), &(number, request), audio);
        if sent.is_err() {
            // Its end tells who is to blame.
            self.kill();
        }
        let reply = reply.recv_timeout(limit).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => lost(STUCK, true),
            mpsc::RecvTimeoutError::Disconnected => {
                let Calls {
                    shared_end,
                    replaced,
                    ..
                } = &*self.calls;
                let excused = shared_end.load(Ordering::SeqCst) || replaced.load(Ordering::SeqCst);
                lost(CLOSED, !excused)
            }
        });
        self.calls.close(number);
        match reply? {
            Reply::Failed(error) => Err(Fault::Refused(error)),
            Reply::Hung => Err(lost(STUCK, true)),
            reply => Ok(reply),
        }
    }

    /// However long it takes: the process ends itself when it hangs.
    fn text(&self, request: &Request, audio: &[f32]) -> Result<Text, Fault> {
        match self.call(request, audio, Duration::MAX)? {
            Reply::Text(text) => Ok(text),
            reply => Err(Fault::Lost {
                error: format!("unexpected engine reply {reply:?}"),
                blamed: true,
            }),
        }
    }

    fn alive(&self) -> bool {
        matches!(lock(&self.child).try_wait(), Ok(None))
    }

    fn kill(&self) {
        let _ = self.hangup.shutdown(std::net::Shutdown::Both);
        let mut child = lock(&self.child);
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Calls {
    fn close(&self, number: u64) -> Option<mpsc::Sender<Reply>> {
        let caller = lock(&self.open).as_mut()?.remove(&number);
        self.closed.notify_all();
        caller
    }

    /// Wait until nobody waits for a reply.
    fn finish(&self) {
        let busy = |open: &mut Option<HashMap<_, _>>| open.as_ref().is_some_and(|o| !o.is_empty());
        let _open = self
            .closed
            .wait_while(lock(&self.open), busy)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// Keeps the engine in use: idle time does not count and `tidy` waits.
struct Job<'a> {
    engine: &'a Engine,
    worker: Arc<Worker>,
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        let mut state = lock(&self.engine.state);
        self.worker.jobs.fetch_sub(1, Ordering::SeqCst);
        state.used = Instant::now();
        self.engine.publish(&state);
    }
}

impl State {
    fn is_current(&self, worker: &Arc<Worker>) -> bool {
        self.worker.as_ref().is_some_and(|w| Arc::ptr_eq(w, worker))
    }

    fn on_processor(&self) -> bool {
        self.device
            .as_deref()
            .is_some_and(|device| device.eq_ignore_ascii_case("cpu"))
    }

    /// Fell back to the processor, the card had time to recover, and
    /// nobody needs the model at the moment.
    fn card_is_due(&self) -> bool {
        self.card_failures > 0
            && self.on_processor()
            && self.card_retry <= Instant::now()
            && self.used.elapsed() >= CARD_REST
    }

    /// The card failed with this model and is not to be tried yet.
    fn card_rests(&self) -> bool {
        self.card_failures > 0 && self.card_retry > Instant::now()
    }

    fn unload(&mut self) {
        self.device = None;
        if let Some(worker) = self.worker.take() {
            worker.kill();
        }
    }

    fn status(&self) -> Status {
        let busy = self
            .worker
            .as_ref()
            .is_some_and(|w| w.jobs.load(Ordering::SeqCst) > 0);
        Status {
            phase: match &self.phase {
                Phase::Ready if busy => Phase::Busy,
                phase => phase.clone(),
            },
            model: self.spec.as_ref().map(|spec| spec.id.to_string()),
            device: self.device.clone(),
        }
    }
}

impl Engine {
    fn new(command: fn() -> Command) -> Self {
        Self {
            command,
            changing: Mutex::new(()),
            state: Mutex::new(State {
                phase: Phase::Off,
                spec: None,
                worker: None,
                device: None,
                card_seen: false,
                card_failures: 0,
                card_retry: Instant::now(),
                used: Instant::now(),
                resting: None,
                streams: 0,
            }),
            lane: RwLock::new(()),
            stops: AtomicU64::new(0),
            status_file: OnceLock::new(),
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.state).status()
    }

    /// Mirror every status change to `path`, for the settings window,
    /// which is another process.
    pub fn publish_to(&self, path: PathBuf) {
        let _ = self.status_file.set(path);
        self.publish(&lock(&self.state));
    }

    fn publish(&self, state: &State) {
        if let Some(path) = self.status_file.get()
            && let Ok(json) = serde_json::to_vec(&state.status())
        {
            write_status(path, &json);
        }
    }

    fn enter(&self, state: &mut State, phase: Phase) {
        state.phase = phase;
        self.publish(state);
    }

    /// Permission to start the engine, valid until the next Stop.
    pub fn ticket(&self) -> u64 {
        self.stops.load(Ordering::SeqCst)
    }

    /// Load `spec` unless it is loaded. Blocks until it can transcribe.
    pub fn start(&self, spec: &Spec, ticket: u64) -> Result<(), String> {
        self.acquire(spec, ticket, false).map(drop)
    }

    /// [`start`](Self::start) for a recording that has begun, unless a
    /// load is under way: its transcript waits for that one anyway.
    pub fn head_start(&self, spec: &Spec, ticket: u64) -> Result<(), String> {
        let loading = self.changing.try_lock().is_err();
        if loading {
            return Ok(());
        }
        self.start(spec, ticket)
    }

    /// Keep the graphics card at full speed until this is dropped, if the
    /// model is ready there. See [`speed`].
    pub fn hold(&self) -> Option<Hold> {
        let state = lock(&self.state);
        let ready = matches!(state.phase, Phase::Ready | Phase::Busy);
        let worker = state.worker.clone();
        let worker = worker.filter(|_| ready && !state.on_processor())?;
        drop(state);
        worker.tell(Request::Hold { on: true });
        Some(Hold(worker))
    }

    /// Turn the engine off now, whatever it is doing, and free its memory.
    pub fn stop(&self) {
        let mut state = lock(&self.state);
        self.stops.fetch_add(1, Ordering::SeqCst);
        state.resting = state.spec.clone();
        if state.worker.is_some() {
            self.enter(&mut state, Phase::Stopping);
            state.unload();
        }
        self.enter(&mut state, Phase::Off);
    }

    /// Bring the engine in line with the settings while nothing uses it:
    /// unload a model that is idle, no longer `wanted` or due to return to
    /// the graphics card, and with `warm` load the wanted one ahead of time.
    pub fn tidy(&self, wanted: Option<&Spec>, warm: bool, idle: Option<Duration>) {
        let Ok(_changing) = self.changing.try_lock() else {
            return;
        };
        let (ticket, unused_since) = {
            let mut state = lock(&self.state);
            let mut unused_since = None;
            if let Some(worker) = state.worker.clone() {
                if worker.jobs.load(Ordering::SeqCst) > 0 {
                    return;
                }
                let expired = idle.is_some_and(|limit| state.used.elapsed() >= limit);
                if !worker.alive() {
                    self.fail(&mut state, CLOSED);
                } else if expired || state.spec.as_ref() != wanted || state.card_is_due() {
                    if expired {
                        state.resting = state.spec.clone();
                    } else if state.spec.as_ref() == wanted {
                        unused_since = Some(state.used);
                    }
                    self.enter(&mut state, Phase::Stopping);
                    state.unload();
                    self.enter(&mut state, Phase::Off);
                }
            }
            // A model that only tries the card again was loaded already.
            if !warm && unused_since.is_none() {
                // Turning it back on is a new request to start.
                state.resting = None;
                return;
            }
            if state.worker.is_some() || state.resting.as_ref() == wanted {
                return;
            }
            (self.ticket(), unused_since)
        };
        if let Some(spec) = wanted
            && let Err(e) = self.load(spec, ticket, false, warm && unused_since.is_none())
        {
            eprintln!("[engine] {}: {e}", spec.id);
        }
        if let Some(used) = unused_since {
            // Trying the card again is not use of the model.
            lock(&self.state).used = used;
        }
    }

    fn fail(&self, state: &mut State, error: &str) {
        state.unload();
        state.resting = state.spec.clone();
        self.enter(state, Phase::Failed(error.to_string()));
    }

    /// The running engine, or a new one, on the `processor` if asked.
    fn acquire(&self, spec: &Spec, ticket: u64, processor: bool) -> Result<Job<'_>, String> {
        let _changing = lock(&self.changing);
        {
            let state = lock(&self.state);
            if self.ticket() != ticket {
                return Err(STOPPED.to_string());
            }
            if state.spec.as_ref() == Some(spec)
                && let Some(worker) = &state.worker
                && worker.alive()
                && (!processor || state.on_processor())
            {
                return Ok(self.job(&state, worker));
            }
        }
        self.load(spec, ticket, processor, false)
    }

    fn job<'a>(&'a self, state: &State, worker: &Arc<Worker>) -> Job<'a> {
        worker.jobs.fetch_add(1, Ordering::SeqCst);
        self.publish(state);
        Job {
            engine: self,
            worker: worker.clone(),
        }
    }

    /// Replace the process by one that holds `spec`. The caller holds
    /// `changing`. A graphics card that fails (driver, memory) is retried
    /// on the processor.
    fn load(
        &self,
        spec: &Spec,
        ticket: u64,
        processor: bool,
        preload: bool,
    ) -> Result<Job<'_>, String> {
        let old = lock(&self.state).worker.clone();
        if let Some(old) = old {
            // Let the requests that are running finish first.
            old.calls.finish();
            // One that is gone already ended by itself.
            old.calls.replaced.store(old.alive(), Ordering::SeqCst);
            lock(&self.state).unload();
        }
        let rests = {
            let mut state = lock(&self.state);
            if self.ticket() != ticket {
                return Err(STOPPED.to_string());
            }
            if state.spec.as_ref() != Some(spec) {
                let (failures, rest) = card::failures(spec.id);
                state.card_seen = false;
                state.card_failures = failures;
                state.card_retry = Instant::now() + rest;
                state.spec = Some(spec.clone());
            }
            !spec.cpu_only && !processor && state.card_rests()
        };
        let attempts: &[bool] = if spec.cpu_only || processor || rests {
            &[true]
        } else {
            &[false, true]
        };
        let mut error = String::new();
        for &cpu_only in attempts {
            let worker = {
                let mut state = lock(&self.state);
                if self.ticket() != ticket {
                    return Err(STOPPED.to_string());
                }
                match Worker::spawn((self.command)(), cpu_only) {
                    Ok(worker) => {
                        let worker = Arc::new(worker);
                        state.worker = Some(worker.clone());
                        self.enter(&mut state, Phase::Starting);
                        worker
                    }
                    Err(e) => {
                        error = format!("the speech engine did not start: {e}");
                        continue;
                    }
                }
            };
            let request = Request::Load {
                library: spec.library.clone(),
                model: spec.model.clone(),
            };
            let reply = worker.call(&request, &[], LOAD_TIMEOUT).and_then(|reply| {
                // Vulkan compiles kernels at the first decode. Pay that cost
                // once during automatic preload, never on a recording's own
                // load, CPU fallback, or a retry of a failed card. Discard
                // any guessed words, including for card recovery accounting.
                if preload
                    && spec.id == "turbo"
                    && !cpu_only
                    && let Reply::Loaded { device } = &reply
                    && !device.eq_ignore_ascii_case("cpu")
                {
                    let warm = Request::Run {
                        language: "auto".into(),
                        words: Vec::new(),
                        before: String::new(),
                    };
                    let silence = vec![0.0; crate::audio::ENGINE_RATE as usize];
                    if let Err(lost @ Fault::Lost { .. }) =
                        worker.call(&warm, &silence, LOAD_TIMEOUT)
                    {
                        return Err(lost);
                    }
                }
                Ok(reply)
            });
            let mut state = lock(&self.state);
            if !state.is_current(&worker) {
                return Err(STOPPED.to_string());
            }
            match reply {
                Ok(Reply::Loaded { device }) => {
                    eprintln!("[engine] {} ready on {device}", spec.id);
                    state.device = Some(device);
                    // Loading on the card proves little: it can still fail
                    // at work, so only `worked` clears the count.
                    if !state.on_processor() {
                        state.card_seen = true;
                    } else if !spec.cpu_only
                        && !rests
                        && (cpu_only || state.card_seen || state.card_failures > 0)
                    {
                        state.card_failures += 1;
                        state.card_retry = Instant::now() + card::rest(state.card_failures);
                        card::failed(spec.id, state.card_failures);
                    }
                    state.resting = None;
                    state.used = Instant::now();
                    state.phase = Phase::Ready;
                    return Ok(self.job(&state, &worker));
                }
                Ok(reply) => error = format!("unexpected engine reply {reply:?}"),
                Err(Fault::Refused(e) | Fault::Lost { error: e, .. }) => error = e,
            }
            eprintln!("[engine] {} (processor only: {cpu_only}): {error}", spec.id);
            state.unload();
        }
        let mut state = lock(&self.state);
        if self.ticket() != ticket {
            return Err(STOPPED.to_string());
        }
        self.fail(&mut state, &error);
        Err(error)
    }

    /// `worker` answered with `text`. Nothing heard proves nothing.
    fn worked(&self, worker: &Arc<Worker>, text: &Text) {
        let mut state = lock(&self.state);
        if !text.text.is_empty() && state.is_current(worker) && !state.on_processor() {
            state.card_failures = 0;
            if let Some(spec) = &state.spec {
                card::forget(spec.id);
            }
        }
    }

    /// The next start of `spec` uses the graphics card, whatever happened
    /// before.
    pub fn try_card(&self, spec: &Spec) {
        lock(&self.state).card_failures = 0;
        card::forget(spec.id);
    }

    /// `worker` stopped answering; nothing to report if it was replaced or
    /// stopped on purpose.
    fn lost(&self, worker: &Arc<Worker>, error: &str) {
        let mut state = lock(&self.state);
        if state.is_current(worker) {
            self.fail(&mut state, error);
        }
    }

    /// Transcribe 16 kHz audio, loading `spec` first when needed.
    /// `language` is a code or "auto"; `words` bias the spelling; `before` is
    /// the text that came before, for models that can go on from it.
    pub fn transcribe(
        &self,
        spec: &Spec,
        ticket: u64,
        audio: &[f32],
        language: &str,
        words: &[String],
        before: &str,
    ) -> Result<Text, String> {
        let request = Request::Run {
            language: language.to_string(),
            words: words.to_vec(),
            before: before.to_string(),
        };
        let (mut losses, mut alone) = (0, false);
        loop {
            let job = self.acquire(spec, ticket, losses == 2)?;
            let on_card = !lock(&self.state).on_processor();
            let answer = if alone {
                let _lane = self.lane.write().unwrap_or_else(PoisonError::into_inner);
                job.worker.text(&request, audio)
            } else {
                let _lane = self.lane.read().unwrap_or_else(PoisonError::into_inner);
                job.worker.text(&request, audio)
            };
            match answer {
                Ok(text) => {
                    self.worked(&job.worker, &text);
                    return Ok(text);
                }
                Err(Fault::Refused(e)) => return Err(e),
                Err(Fault::Lost { error, blamed }) => {
                    self.lost(&job.worker, &error);
                    if self.ticket() != ticket {
                        return Err(STOPPED.to_string());
                    }
                    if !blamed {
                        alone = true;
                        continue;
                    }
                    // A graphics card may work again in a new process;
                    // after that the processor has to do.
                    if !on_card || losses == 2 || error == STUCK {
                        return Err(error);
                    }
                    losses += 1;
                }
            }
        }
    }

    /// Start a live transcript. Only for models that can stream.
    pub fn stream(&self, spec: &Spec, ticket: u64, language: &str) -> Result<Stream<'_>, String> {
        let job = self.acquire(spec, ticket, false)?;
        let id = {
            let mut state = lock(&self.state);
            state.streams += 1;
            state.streams
        };
        let stream = Stream {
            job,
            id,
            _full_speed: self.hold(),
        };
        let language = language.to_string();
        stream.ask(
            &Request::Begin {
                stream: id,
                language,
            },
            &[],
        )?;
        Ok(stream)
    }
}

/// See [`Engine::hold`].
pub struct Hold(Arc<Worker>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.tell(Request::Hold { on: false });
    }
}

pub struct Stream<'a> {
    job: Job<'a>,
    id: u64,
    _full_speed: Option<Hold>,
}

impl Drop for Stream<'_> {
    fn drop(&mut self) {
        // No reply comes, so nobody waits.
        let close = Request::Close { stream: self.id };
        self.job.worker.tell(close);
    }
}

impl Stream<'_> {
    fn ask(&self, request: &Request, audio: &[f32]) -> Result<String, String> {
        let Job { engine, worker } = &self.job;
        let _lane = engine.lane.read().unwrap_or_else(PoisonError::into_inner);
        match worker.text(request, audio) {
            Ok(text) => {
                engine.worked(worker, &text);
                Ok(text.text)
            }
            Err(Fault::Refused(e)) => Err(e),
            Err(Fault::Lost { error, .. }) => {
                engine.lost(worker, &error);
                Err(error)
            }
        }
    }

    /// The text so far, after hearing `audio` (16 kHz) too.
    pub fn feed(&mut self, audio: &[f32]) -> Result<String, String> {
        self.ask(&Request::Feed { stream: self.id }, audio)
    }

    pub fn finish(self) -> Result<String, String> {
        self.ask(&Request::Finish { stream: self.id }, &[])
    }
}

/// The service's engine.
pub fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        #[cfg(test)]
        return tests::pretend();
        #[cfg(not(test))]
        Engine::new(|| {
            use std::os::unix::process::CommandExt;
            let mut command = Command::new("/proc/self/exe");
            command.arg0("mywhisper-engine").arg(WORKER_ARG);
            command
        })
    })
}

#[cfg(test)]
mod tests;
