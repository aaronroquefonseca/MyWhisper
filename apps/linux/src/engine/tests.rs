//! The manager against a real child process with a pretend model: this
//! test binary, re-run as [`pretend_worker`]. The model's file name says
//! how it behaves.

use super::worker::{Model, Session, TURNS, serve};
use super::*;
use std::os::fd::FromRawFd;
use std::path::Path;

const PRETEND: &str = "MYWHISPER_PRETEND_ENGINE";

#[derive(Clone)]
struct Pretend {
    name: String,
    device: String,
    heard: usize,
}

impl Model for Pretend {
    fn session(&self) -> Result<Box<dyn Session>, String> {
        Ok(Box::new(self.clone()))
    }
}

impl Session for Pretend {
    fn run(
        &mut self,
        audio: &[f32],
        language: &str,
        words: &[String],
        before: &str,
    ) -> Result<Text, String> {
        match self.name.as_str() {
            "slow" => std::thread::sleep(Duration::from_secs(30)),
            "crash" => std::process::abort(),
            "weak-card" if self.device == "gpu" => std::process::abort(),
            "steps" => {
                for step in 0..audio.len() {
                    // What the recording itself does to the engine.
                    match words.first().map(String::as_str) {
                        Some("crash") if step == 20 => std::process::abort(),
                        Some("hang") if step == 20 => std::thread::sleep(Duration::from_secs(60)),
                        _ => {}
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    TURNS.pass();
                }
            }
            "panic" => panic!("a bug"),
            "refuse" => return Err("no".to_string()),
            _ => {}
        }
        Ok(Text {
            text: format!(
                "{} {} {language} {}{before}",
                self.name,
                audio.len(),
                words.join("+")
            ),
            cut: self.name == "forgetful" && audio.len() > 30 * crate::audio::ENGINE_RATE as usize,
        })
    }
    fn begin(&mut self, _: &str) -> Result<(), String> {
        self.heard = 0;
        Ok(())
    }
    fn feed(&mut self, audio: &[f32]) -> Result<String, String> {
        if self.name == "weak-card" && self.device == "gpu" {
            std::process::abort();
        }
        self.heard += audio.len();
        Ok(format!("heard {}", self.heard))
    }
    fn finish(&mut self) -> Result<String, String> {
        Ok(format!("final {}", self.heard))
    }
}

/// Not a test of its own: the child process of the tests below.
#[test]
fn pretend_worker() {
    let Some(hangs) = std::env::var(PRETEND).ok() else {
        return;
    };
    let hangs = Duration::from_millis(hangs.parse().unwrap());
    // SAFETY: `Worker::spawn` passes its socket as descriptor 0.
    let socket = unsafe { UnixStream::from_raw_fd(0) };
    let load = |library: &Path, model: &Path| {
        let name = model.file_name().unwrap().to_str().unwrap().to_string();
        let mut device = std::env::var("TRANSCRIBE_BACKENDS").unwrap_or_else(|_| "gpu".into());
        // This card is gone once the test says so, by adding the file.
        if name == "no-card" || library.join("gone").exists() {
            device = "cpu".into();
        }
        match name.as_str() {
            "bad-driver" if device == "gpu" => std::process::abort(),
            "missing" => return Err("no such model".to_string()),
            "slow-load" => std::thread::sleep(Duration::from_secs(30)),
            _ => {}
        }
        Ok((
            Box::new(Pretend {
                name,
                device: device.clone(),
                heard: 0,
            }) as Box<dyn Model>,
            device,
        ))
    };
    serve(socket, load, hangs);
}

fn command(hangs: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "engine::tests::pretend_worker", "--nocapture"])
        .env(PRETEND, hangs)
        .stderr(Stdio::null());
    command
}

pub(super) fn pretend() -> Engine {
    Engine::new(|| command("60000"))
}

fn spec(id: &'static str) -> Spec {
    Spec {
        id,
        library: PathBuf::new(),
        model: PathBuf::from(id),
        cpu_only: false,
    }
}

fn run(engine: &Engine, id: &'static str) -> Result<String, String> {
    engine
        .transcribe(&spec(id), engine.ticket(), &[0.0; 3], "es", &[], "")
        .map(|t| t.text)
}

fn pid(engine: &Engine) -> Option<u32> {
    let state = lock(&engine.state);
    state.worker.as_ref().map(|w| lock(&w.child).id())
}

/// Run `during` once the engine shows `phase`, while `work` runs.
fn while_in<T: Send>(
    engine: &Engine,
    phase: Phase,
    work: impl FnOnce() -> T + Send,
    during: impl FnOnce(),
) -> T {
    std::thread::scope(|scope| {
        let work = scope.spawn(work);
        let deadline = Instant::now() + Duration::from_secs(20);
        while engine.status().phase != phase {
            assert!(Instant::now() < deadline, "never reached {phase:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        during();
        work.join().unwrap()
    })
}

#[test]
fn starts_on_demand_keeps_the_process_and_replaces_it_for_another_model() {
    let engine = pretend();
    assert_eq!(engine.status().phase, Phase::Off);
    let words = ["Aarón".to_string(), "niri".to_string()];
    let text = engine
        .transcribe(&spec("a"), 0, &[0.5; 4], "es", &words, "")
        .unwrap();
    assert_eq!(text.text, "a 4 es Aarón+niri");
    assert_eq!(
        engine.status(),
        Status {
            phase: Phase::Ready,
            model: Some("a".into()),
            device: Some("gpu".into()),
        }
    );
    let first = pid(&engine);
    run(&engine, "a").unwrap();
    assert_eq!(pid(&engine), first);
    run(&engine, "b").unwrap();
    assert_ne!(pid(&engine), first);
    // A model error leaves the engine running.
    assert_eq!(run(&engine, "refuse"), Err("no".to_string()));
    assert_eq!(engine.status().phase, Phase::Ready);
}

#[test]
fn stop_interrupts_work_and_loading_and_voids_older_recordings() {
    let engine = pretend();
    for (id, phase) in [("slow", Phase::Busy), ("slow-load", Phase::Starting)] {
        let begun = Instant::now();
        let ticket = engine.ticket();
        let result = while_in(&engine, phase, || run(&engine, id), || engine.stop());
        assert_eq!(result, Err(STOPPED.to_string()));
        assert!(begun.elapsed() < Duration::from_secs(15));
        assert_eq!(engine.status().phase, Phase::Off);
        assert_eq!(pid(&engine), None);
        // A recording from before Stop may not start it again.
        assert_eq!(engine.start(&spec(id), ticket), Err(STOPPED.to_string()));
        assert_eq!(engine.status().phase, Phase::Off);
    }
    // The next one may.
    run(&engine, "a").unwrap();
    assert_eq!(engine.status().phase, Phase::Ready);
}

#[test]
fn tidy_warms_replaces_and_leaves_a_stopped_or_idle_model_off() {
    let engine = pretend();
    let (a, b) = (spec("a"), spec("b"));
    engine.tidy(Some(&a), false, None);
    assert_eq!(engine.status().phase, Phase::Off);
    engine.tidy(Some(&a), true, None);
    assert_eq!(engine.status().phase, Phase::Ready);
    engine.stop();
    engine.tidy(Some(&a), true, None);
    assert_eq!(engine.status().phase, Phase::Off, "Stop must hold");
    // Choosing another model, or turning warm-up off and on, starts it.
    engine.tidy(Some(&b), true, None);
    assert_eq!(engine.status().model.as_deref(), Some("b"));
    engine.stop();
    engine.tidy(Some(&b), false, None);
    engine.tidy(Some(&b), true, None);
    assert_eq!(engine.status().phase, Phase::Ready);
    // Idle for longer than allowed.
    engine.tidy(Some(&b), true, Some(Duration::ZERO));
    assert_eq!(engine.status().phase, Phase::Off);
    engine.tidy(Some(&b), true, None);
    assert_eq!(engine.status().phase, Phase::Off, "idle must hold");
    // No local model wanted any more.
    run(&engine, "b").unwrap();
    engine.tidy(None, true, None);
    assert_eq!(pid(&engine), None);
}

#[test]
fn tidy_never_touches_an_engine_in_use() {
    let engine = pretend();
    let stream = engine.stream(&spec("a"), 0, "auto").unwrap();
    let before = pid(&engine);
    engine.tidy(None, true, Some(Duration::ZERO));
    assert_eq!(pid(&engine), before);
    assert_eq!(engine.status().phase, Phase::Busy);
    drop(stream);
    engine.tidy(None, true, None);
    assert_eq!(pid(&engine), None);
}

#[test]
fn a_failing_graphics_card_falls_back_to_the_processor() {
    let engine = pretend();
    // While loading, and in the middle of a transcript.
    for model in ["bad-driver", "weak-card"] {
        run(&engine, model).unwrap();
        assert_eq!(engine.status().device.as_deref(), Some("cpu"));
    }
}

#[test]
fn a_new_start_does_not_disturb_a_card_that_rests() {
    let engine = pretend();
    let failing = spec("bad-driver");
    run(&engine, "bad-driver").unwrap();
    let retry = lock(&engine.state).card_retry;
    // Unloaded and needed again: straight to the processor.
    lock(&engine.state).unload();
    run(&engine, "bad-driver").unwrap();
    assert_eq!(engine.status().device.as_deref(), Some("cpu"));
    assert_eq!(lock(&engine.state).card_failures, 1);
    assert_eq!(lock(&engine.state).card_retry, retry);
    // The user's Start button tries it.
    engine.stop();
    engine.try_card(&failing);
    engine.start(&failing, engine.ticket()).unwrap();
    assert!(lock(&engine.state).card_retry > retry);
}

#[test]
fn asking_for_the_processor_replaces_a_process_on_the_card() {
    let engine = pretend();
    run(&engine, "a").unwrap();
    assert_eq!(engine.status().device.as_deref(), Some("gpu"));
    drop(engine.acquire(&spec("a"), 0, true).unwrap());
    assert_eq!(engine.status().device.as_deref(), Some("cpu"));
    // One that is there already is kept.
    let before = pid(&engine);
    drop(engine.acquire(&spec("a"), 0, true).unwrap());
    assert_eq!(pid(&engine), before);
}

#[test]
fn a_model_on_the_processor_returns_to_the_card_after_a_rest() {
    let engine = pretend();
    // One look of the service, `rest` after the last use and failure.
    // True when it started the model again.
    let retried = |rest: Duration| {
        let wanted = {
            let mut state = lock(&engine.state);
            state.used -= rest;
            state.card_retry -= rest;
            state.spec.clone()
        };
        let before = pid(&engine);
        engine.tidy(wanted.as_ref(), true, None);
        pid(&engine) != before
    };
    let failures = || lock(&engine.state).card_failures;

    // The card fails for good: each wait is twice as long, up to a limit.
    run(&engine, "bad-driver").unwrap();
    assert!(!retried(CARD_REST / 2));
    assert!(retried(CARD_REST / 2));
    assert!(!retried(CARD_REST));
    assert!(retried(CARD_REST));
    for _ in 0..7 {
        assert!(retried(CARD_REST * 64));
        assert!(!retried(Duration::ZERO));
    }
    // Nobody used it, so it still leaves the memory on time.
    assert!(lock(&engine.state).used.elapsed() >= CARD_REST * 64);

    // Loading on the card, or opening a stream, is not enough if it then
    // fails at work.
    run(&engine, "weak-card").unwrap();
    assert!(retried(CARD_REST));
    assert_eq!(engine.status().device.as_deref(), Some("gpu"));
    assert!(!retried(CARD_REST * 100));
    let mut stream = engine.stream(&spec("weak-card"), 0, "auto").unwrap();
    assert!(stream.feed(&[0.0; 5]).is_err());
    drop(stream);
    run(&engine, "weak-card").unwrap();
    assert_eq!(failures(), 2);
    assert!(!retried(CARD_REST));

    // It works again: the model stays there.
    drop(engine.acquire(&spec("a"), 0, true).unwrap());
    assert!(retried(CARD_REST));
    assert_eq!(engine.status().device.as_deref(), Some("gpu"));
    run(&engine, "a").unwrap();
    assert_eq!(failures(), 0);

    // Without a card there is nothing to return to, unless there was one:
    // a new process may not find it right after a driver reset.
    run(&engine, "no-card").unwrap();
    assert_eq!(failures(), 0);
    engine.stop();
    lock(&engine.state).card_seen = true;
    run(&engine, "no-card").unwrap();
    assert_eq!(failures(), 1);

    // A card that failed and is then gone: one try each time, not a loop.
    let library = tempfile::tempdir().unwrap();
    let vanishing = Spec {
        library: library.path().to_path_buf(),
        ..spec("bad-driver")
    };
    engine.start(&vanishing, engine.ticket()).unwrap();
    std::fs::write(library.path().join("gone"), "").unwrap();
    assert!(retried(CARD_REST));
    assert!(!retried(Duration::ZERO));
    // The model was to stay loaded, also without loading at startup.
    lock(&engine.state).card_retry -= CARD_REST * 64;
    let before = pid(&engine);
    engine.tidy(Some(&vanishing), false, None);
    assert!(pid(&engine).is_some() && pid(&engine) != before);

    // Chosen by the user, the processor is not a failure.
    let chosen = Spec {
        cpu_only: true,
        ..spec("a")
    };
    engine.start(&chosen, engine.ticket()).unwrap();
    assert!(!retried(CARD_REST * 100));
}

#[test]
fn failures_are_reported_and_not_retried_until_asked() {
    let engine = pretend();
    assert_eq!(run(&engine, "missing"), Err("no such model".to_string()));
    let failed = Phase::Failed("no such model".to_string());
    assert_eq!(engine.status().phase, failed);
    engine.tidy(Some(&spec("missing")), true, None);
    assert_eq!(engine.status().phase, failed);

    let error = run(&engine, "crash").unwrap_err();
    assert_eq!(engine.status().phase, Phase::Failed(error));
    assert_eq!(pid(&engine), None);

    // Dying while idle is noticed too.
    run(&engine, "a").unwrap();
    let child = pid(&engine).unwrap() as i32;
    // SAFETY: our own child, still held by the engine.
    unsafe { libc::kill(child, libc::SIGKILL) };
    std::thread::sleep(Duration::from_millis(100));
    engine.tidy(Some(&spec("a")), true, None);
    assert!(matches!(engine.status().phase, Phase::Failed(_)));
}

#[test]
fn streams_report_text_as_it_comes_next_to_other_work() {
    let engine = pretend();
    let mut first = engine.stream(&spec("a"), 0, "auto").unwrap();
    assert_eq!(first.feed(&[0.0; 5]).unwrap(), "heard 5");
    // Neither a recording nor another stream disturbs it.
    assert_eq!(run(&engine, "a").unwrap(), "a 3 es ");
    let mut second = engine.stream(&spec("a"), 0, "auto").unwrap();
    assert_eq!(second.feed(&[0.0; 1]).unwrap(), "heard 1");
    assert_eq!(first.feed(&[0.0; 5]).unwrap(), "heard 10");
    drop(first);
    assert_eq!(second.finish().unwrap(), "final 1");
}

#[test]
fn a_short_recording_does_not_wait_for_a_long_one() {
    let engine = pretend();
    let steps = |n: usize| {
        let ticket = engine.ticket();
        let text = engine.transcribe(&spec("steps"), ticket, &vec![0.0; n], "es", &[], "");
        assert_eq!(text.unwrap().text, format!("steps {n} es "));
        Instant::now()
    };
    steps(1);
    std::thread::scope(|scope| {
        let long = scope.spawn(|| steps(1000));
        while engine.status().phase != Phase::Busy {
            std::thread::yield_now();
        }
        let short: Vec<_> = (0..3).map(|_| scope.spawn(|| steps(20))).collect();
        let short = short.into_iter().map(|s| s.join().unwrap()).max();
        assert!(short.unwrap() + Duration::from_millis(500) < long.join().unwrap());
    });
}

#[test]
fn a_lost_process_does_not_lose_the_other_recordings() {
    let engine = &pretend();
    // On the processor, where nothing else is tried again.
    let spec = &Spec {
        cpu_only: true,
        ..spec("steps")
    };
    engine.start(spec, engine.ticket()).unwrap();
    std::thread::scope(|scope| {
        let ticket = engine.ticket();
        let long = move || engine.transcribe(spec, ticket, &[0.0; 300], "es", &[], "");
        let both = [scope.spawn(long), scope.spawn(long)];
        let worker = lock(&engine.state).worker.clone().unwrap();
        while lock(&worker.calls.open).as_ref().unwrap().len() < 2 {
            std::thread::yield_now();
        }
        let child = pid(engine).unwrap() as i32;
        // SAFETY: our own child, still held by the engine.
        unsafe { libc::kill(child, libc::SIGKILL) };
        for long in both {
            assert_eq!(long.join().unwrap().unwrap().text, "steps 300 es ");
        }
    });
    // A bug in the engine process is reported at once.
    assert!(run(engine, "panic").unwrap_err().contains("unexpectedly"));
}

#[test]
fn only_the_recording_that_breaks_the_engine_fails() {
    let check = |bad: &str, cpu_only, error: &str| {
        let engine = &Engine::new(|| command("1000"));
        let spec = &Spec {
            cpu_only,
            ..spec("steps")
        };
        let run = |steps: usize, word: &str| {
            let (ticket, words) = (engine.ticket(), [word.to_string()]);
            let text = engine.transcribe(spec, ticket, &vec![0.0; steps], "es", &words, "");
            text.map(|t| t.text)
        };
        // Work that takes long is no hang.
        run(1500, "").unwrap();
        std::thread::scope(|scope| {
            let broken = scope.spawn(|| run(200, bad));
            // Longer than the limit, also because they wait for each other.
            let fine: Vec<_> = (0..3).map(|_| scope.spawn(|| run(500, "ok"))).collect();
            assert_eq!(broken.join().unwrap(), Err(error.to_string()));
            for fine in fine {
                assert_eq!(fine.join().unwrap().unwrap(), "steps 500 es ok");
            }
        });
        // Also with only one other.
        std::thread::scope(|scope| {
            let fine = scope.spawn(|| run(1500, "ok"));
            assert_eq!(run(200, bad), Err(error.to_string()));
            assert_eq!(fine.join().unwrap().unwrap(), "steps 1500 es ok");
        });
    };
    std::thread::scope(|scope| {
        scope.spawn(|| check("crash", true, CLOSED));
        scope.spawn(|| check("crash", false, CLOSED));
        scope.spawn(|| check("hang", true, STUCK));
    });
}

#[test]
fn a_recording_that_meets_a_replacement_asks_the_new_process() {
    let engine = &pretend();
    let ticket = engine.ticket();
    let chosen = Spec {
        cpu_only: true,
        ..spec("a")
    };
    engine.start(&chosen, ticket).unwrap();
    // It waits for its turn while the process is replaced under it.
    let lane = engine.lane.write().unwrap();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| engine.transcribe(&chosen, ticket, &[0.0; 3], "es", &[], ""));
        let worker = lock(&engine.state).worker.clone().unwrap();
        while worker.jobs.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        worker.calls.replaced.store(true, Ordering::SeqCst);
        // SAFETY: our own child, still held by the engine.
        unsafe { libc::kill(pid(engine).unwrap() as i32, libc::SIGSTOP) };
        drop(lane);
        while lock(&worker.calls.open).as_ref().unwrap().is_empty() {
            std::thread::yield_now();
        }
        lock(&engine.state).unload();
        assert_eq!(waiting.join().unwrap().unwrap().text, "a 3 es ");
    });
}

#[test]
fn the_status_file_follows_every_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("engine.json");
    let read = || serde_json::from_slice::<Status>(&std::fs::read(&path).unwrap()).unwrap();
    let engine = pretend();
    engine.publish_to(path.clone());
    assert_eq!(read().phase, Phase::Off);
    while_in(
        &engine,
        Phase::Busy,
        || run(&engine, "slow"),
        || {
            assert_eq!(read().phase, Phase::Busy);
            engine.stop();
        },
    )
    .unwrap_err();
    assert_eq!(read().phase, Phase::Off);
}

#[test]
fn turbo_preload_exercises_the_card_but_a_recording_load_does_not() {
    // Loads on the GPU but fails on the very first decode.
    let mut turbo = spec("weak-card");
    turbo.id = "turbo";
    let engine = pretend();
    engine.tidy(Some(&turbo), true, None);
    assert_eq!(engine.status().device.as_deref(), Some("cpu"));
    engine.stop();
    engine.try_card(&turbo);
    engine.start(&turbo, engine.ticket()).unwrap();
    assert_eq!(engine.status().device.as_deref(), Some("gpu"));
}

#[test]
fn full_speed_is_only_asked_of_a_card_that_is_ready() {
    let engine = pretend();
    assert!(engine.hold().is_none());
    assert_eq!(engine.status().phase, Phase::Off, "it starts nothing");
    run(&engine, "no-card").unwrap();
    assert!(engine.hold().is_none());
    run(&engine, "a").unwrap();
    let (first, second) = (engine.hold(), engine.hold());
    assert!(first.is_some() && second.is_some());
    drop(first);
    // No answers come that a transcript could take for its own.
    assert_eq!(run(&engine, "a").unwrap(), "a 3 es ");
}
