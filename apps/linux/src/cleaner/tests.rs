//! The manager against a real child process that pretends to be the server:
//! this test binary, re-run as [`pretend_server`]. The model's file name
//! says how it behaves.

use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

const PRETEND: &str = "MYWHISPER_PRETEND_CLEANUP";

/// Not a test of its own: the child process of the tests below.
#[test]
fn pretend_server() {
    if std::env::var_os(PRETEND).is_none() {
        return;
    }
    std::thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0]);
        quit(0)
    });
    let args: Vec<String> = std::env::args().collect();
    let after = |name: &str| {
        let place = args.iter().position(|arg| arg == name)?;
        args.get(place + 1).cloned()
    };
    assert!(args.iter().any(|arg| arg == "--offline"));
    assert!(std::env::vars().all(|(name, _)| !name.starts_with("LLAMA_")));
    let model = after("-m").unwrap();
    let on_card = after("--device").is_none();
    if model == "no-memory" && on_card {
        quit(1);
    }
    let socket = UnixListener::bind(after("--host").unwrap()).unwrap();
    // Too long instructions are refused like a too long transcript.
    let mut asked = usize::from(model == "small");
    for stream in socket.incoming() {
        let mut stream = stream.unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        while let Some((path, body)) = request(&mut reader) {
            if path == "/health" {
                answer(&mut stream, 200, "{}");
                continue;
            }
            if path == "/completion" {
                // A pattern of this length makes it guess as far.
                let pattern: Vec<u64> = serde_json::from_value(body["prompt"].clone()).unwrap();
                let first = pattern
                    .iter()
                    .skip(1)
                    .position(|token| *token == pattern[0]);
                assert!(first.unwrap() < GUESS);
                answer(&mut stream, 200, "{}");
                continue;
            }
            // The first one only makes it read the instructions.
            asked += 1;
            match model.as_str() {
                "weak-card" if asked > 1 && on_card => quit(1),
                "sick-card" if asked > 1 && on_card => {
                    answer(&mut stream, 500, "{}");
                    continue;
                }
                "slow" if asked > 1 => std::thread::sleep(Duration::from_secs(30)),
                "small" if asked > 1 => {
                    answer(&mut stream, 400, "{}");
                    continue;
                }
                _ => {}
            }
            let system = body["messages"][0]["content"].as_str().unwrap();
            let user = body["messages"][1]["content"].as_str().unwrap();
            let device = if on_card { "card" } else { "processor" };
            let text = format!("{system} {user} {device} {asked}");
            let message = serde_json::json!({"content": text});
            let choice = serde_json::json!({"finish_reason": "stop", "message": message});
            let reply = serde_json::json!({"choices": [choice]});
            answer(&mut stream, 200, &reply.to_string());
        }
    }
}

fn request(reader: &mut impl BufRead) -> Option<(String, serde_json::Value)> {
    let (mut path, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim().to_lowercase();
        if path.is_empty() {
            path = line.split(' ').nth(1)?.to_string();
        }
        if let Some(size) = line.strip_prefix("content-length:") {
            length = size.trim().parse().unwrap();
        }
        if line.is_empty() {
            break;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((path, serde_json::from_slice(&body).unwrap_or_default()))
}

fn answer(stream: &mut impl Write, status: u16, body: &str) {
    let length = body.len();
    let reply = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}\r\n\r\n{body}");
    // A client that only wanted the status is gone already.
    let _ = stream.write_all(reply.as_bytes());
}

fn pretend() -> Cleaner {
    Cleaner::new(|| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "cleaner::tests::pretend_server", "--nocapture"])
            // What follows is not for the test runner.
            .arg("--")
            .env(PRETEND, "1")
            .stderr(Stdio::null());
        command
    })
}

fn spec(model: &'static str) -> Spec {
    Spec {
        id: model,
        library: PathBuf::new(),
        model: PathBuf::from(model),
        cpu_only: false,
    }
}

fn phase(cleaner: &Cleaner) -> Phase {
    lock(&cleaner.state).phase.clone()
}

fn clean(cleaner: &Cleaner, model: &'static str) -> Result<String, String> {
    cleaner.clean(&spec(model), cleaner.ticket(), "fix", "hola")
}

#[test]
fn one_model_is_loaded_once_and_replaced() {
    let cleaner = pretend();
    cleaner
        .prepare(&spec("good"), cleaner.ticket(), "fix", || {})
        .unwrap();
    assert_eq!(phase(&cleaner), Phase::Ready);
    assert_eq!(clean(&cleaner, "good").unwrap(), "fix hola card 2");
    assert_eq!(clean(&cleaner, "good").unwrap(), "fix hola card 3");
    let first = lock(&cleaner.state).server.clone().unwrap();
    assert!(first.socket.exists());
    assert_eq!(clean(&cleaner, "other").unwrap(), "fix hola card 2");
    assert!(!first.alive() && !first.socket.exists());
}

#[test]
fn a_card_that_fails_is_followed_by_the_processor() {
    // While loading, by ending the process, and by saying so.
    for (model, asked) in [("no-memory", 2), ("weak-card", 2), ("sick-card", 2)] {
        let cleaner = pretend();
        let text = clean(&cleaner, model).unwrap();
        assert_eq!(text, format!("fix hola processor {asked}"), "{model}");
        // The next one does not try the card again at once.
        assert!(clean(&cleaner, model).unwrap().contains("processor 3"));
        // After a rest it does, but not by itself.
        lock(&cleaner.state).used -= CARD_REST;
        let (wanted, idle) = (spec(model), None);
        for _ in 0..2 {
            cleaner.tidy(Some(&wanted), true, idle, "fix");
            assert_eq!(phase(&cleaner), Phase::Off);
        }
    }
}

#[test]
fn what_the_server_refuses_is_not_tried_again() {
    let cleaner = pretend();
    let ticket = cleaner.ticket();
    cleaner
        .prepare(&spec("small"), ticket, "fix", || {})
        .unwrap();
    assert!(!lock(&cleaner.state).fell_back);
    assert!(clean(&cleaner, "small").unwrap_err().contains("400"));
    assert_eq!(phase(&cleaner), Phase::Ready);
}

/// Key presses while a model loads must not wait for it one by one.
#[test]
fn only_one_waits_to_prepare() {
    let cleaner = pretend();
    let ticket = cleaner.ticket();
    cleaner
        .prepare(&spec("good"), ticket, "fix", || {
            let again = std::thread::scope(|scope| {
                let next = || cleaner.prepare(&spec("good"), ticket, "fix", || panic!("waits"));
                scope.spawn(next).join().unwrap()
            });
            assert!(again.is_ok());
        })
        .unwrap();
    assert_eq!(phase(&cleaner), Phase::Ready);
}

#[test]
fn stop_ends_the_work_and_voids_what_was_waiting() {
    let cleaner = pretend();
    let ticket = cleaner.ticket();
    let begun = Instant::now();
    std::thread::scope(|scope| {
        let work = scope.spawn(|| clean(&cleaner, "slow"));
        while phase(&cleaner) != Phase::Busy && !work.is_finished() {
            std::thread::sleep(Duration::from_millis(5));
        }
        cleaner.stop();
        assert_eq!(work.join().unwrap().unwrap_err(), STOPPED);
    });
    assert!(begun.elapsed() < Duration::from_secs(20));
    assert_eq!(phase(&cleaner), Phase::Off);
    let late = cleaner.clean(&spec("good"), ticket, "fix", "hola");
    assert_eq!(late.unwrap_err(), STOPPED);
    // Stopped on purpose: only a recording brings it back.
    cleaner.tidy(Some(&spec("slow")), true, None, "fix");
    assert_eq!(phase(&cleaner), Phase::Off);
    assert!(clean(&cleaner, "good").is_ok());
}

#[test]
fn tidy_loads_ahead_and_unloads_what_is_idle_or_unwanted() {
    let cleaner = pretend();
    let (good, other) = (spec("good"), spec("other"));
    cleaner.tidy(Some(&good), false, None, "fix");
    assert_eq!(phase(&cleaner), Phase::Off);
    cleaner.tidy(Some(&good), true, None, "fix");
    assert_eq!(phase(&cleaner), Phase::Ready);
    cleaner.tidy(Some(&other), true, None, "fix");
    assert_eq!(lock(&cleaner.state).spec, Some(other.clone()));
    cleaner.tidy(Some(&other), true, Some(Duration::ZERO), "fix");
    assert_eq!(phase(&cleaner), Phase::Off);
    // Idle is not a reason to load it again.
    cleaner.tidy(Some(&other), true, None, "fix");
    assert_eq!(phase(&cleaner), Phase::Off);
    clean(&cleaner, "other").unwrap();
    cleaner.tidy(None, false, None, "fix");
    assert_eq!(phase(&cleaner), Phase::Off);
}

#[test]
fn speculative_cleanup_never_starts_or_switches_models_or_waits_for_work() {
    let cleaner = pretend();
    let ticket = cleaner.ticket();
    let ahead = |model| cleaner.try_ahead(&spec(model), ticket, "fix", "hola");
    assert_eq!(ahead("good"), None);
    assert!(lock(&cleaner.state).server.is_none());
    cleaner
        .prepare(&spec("good"), ticket, "fix", || {})
        .unwrap();
    assert_eq!(ahead("other"), None);
    {
        let _busy = lock(&cleaner.work);
        assert_eq!(ahead("good"), None);
    }
    assert_eq!(ahead("good").as_deref(), Some("fix hola card 2"));
    cleaner.stop();
    assert_eq!(ahead("good"), None);
    cleaner
        .prepare(&spec("no-memory"), cleaner.ticket(), "fix", || {})
        .unwrap();
    assert!(
        cleaner
            .try_ahead(&spec("no-memory"), cleaner.ticket(), "fix", "hola")
            .is_none()
    );
}

#[test]
fn the_card_practises_every_size_of_guess_while_nobody_waits() {
    let practised = |cleaner: &Cleaner| {
        let server = lock(&cleaner.state).server.clone().unwrap();
        server.practised.load(Ordering::SeqCst)
    };
    let cleaner = pretend();
    cleaner.practise("fix", || false);
    assert_eq!(cleaner.ticket(), 0);
    cleaner.prepare(&spec("good"), 0, "fix", || {}).unwrap();
    // A recording starts after three sizes, and the rest follows later.
    let asked = std::cell::Cell::new(0);
    cleaner.practise("fix", || asked.replace(asked.get() + 1) == 3);
    assert_eq!(practised(&cleaner), 3);
    cleaner.practise("fix", || false);
    assert_eq!(practised(&cleaner), GUESS + 1);
}

#[test]
fn a_nudge_only_uses_a_card_that_is_ready() {
    let cleaner = pretend();
    assert!(!cleaner.nudge("fix"));
    assert!(lock(&cleaner.state).server.is_none(), "it starts nothing");
    cleaner.prepare(&spec("good"), 0, "fix", || {}).unwrap();
    assert!(cleaner.nudge("fix"));
    {
        let _busy = lock(&cleaner.work);
        assert!(!cleaner.nudge("fix"));
    }
    // This one fell back to the processor.
    cleaner
        .prepare(&spec("no-memory"), 0, "fix", || {})
        .unwrap();
    assert!(!cleaner.nudge("fix"));
}
