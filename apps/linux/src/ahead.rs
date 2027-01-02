//! Text cleanup while the user still speaks.
//!
//! Sentences that are final are cleaned in parts, so at the end of a long
//! dictation only the last few are left. What is left at a pause is cleaned
//! too: if nothing more is said, the whole text is there at once. All of it
//! is one conversation with the model, so that it writes every part alike.
//!
//! Only for the model on this computer's graphics card. Nothing unfinished
//! is sent to a server, and a processor is busy with the speech.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use crate::cleaner::{self, AHEAD_TIMEOUT, Turn, WORK_TIMEOUT};
use crate::engine::Spec;
use crate::settings::{AppSettings, LlmKind};
use crate::transcribe::{DEFAULT_CLEANUP_PROMPT, cleanup_spec, cleanup_system};

/// Shortest part, in bytes. The model needs some context.
const PART: usize = 300;
/// Longest text to clean at a pause, in bytes. More takes longer than most
/// pauses, and would only be in the way.
const REST: usize = 200;
/// A part alone looks too short for paragraphs.
const HINT: &str = "Output the corrected text in readable paragraphs.";

/// How the text will be cleaned up. Work done ahead counts only if this is
/// the same at the end.
#[derive(Clone, PartialEq)]
pub struct Request {
    spec: Spec,
    ticket: u64,
    system: String,
}

impl Request {
    pub fn new(settings: &AppSettings, data_dir: &Path) -> Option<Self> {
        let lm = &settings.language_models;
        let first = lm.entries.iter().find(|e| e.enabled)?;
        if !lm.cleanup_enabled || lm.local_cpu_only || first.kind != LlmKind::Local {
            return None;
        }
        Some(Self {
            spec: cleanup_spec(&first.model, false, data_dir)?,
            ticket: cleaner::cleaner().ticket(),
            system: cleanup_system(lm, &settings.dictionary.words),
        })
    }

    /// The conversation so far and what comes next, as the model gets them.
    fn messages(&self, parts: &[Turn], raw: &str, whole: bool) -> (Vec<Turn>, String) {
        // Who wrote their own instructions may not want paragraphs.
        let hint = !whole && self.system.starts_with(DEFAULT_CLEANUP_PROMPT);
        let message = |raw: &str| {
            let hint = if hint {
                format!("\n\n{HINT}")
            } else {
                String::new()
            };
            format!("<transcript>{raw}</transcript>{hint}")
        };
        let before = parts.iter().map(|(raw, text)| (message(raw), text.clone()));
        (before.collect(), message(raw))
    }
}

enum Job {
    Part(String),
    Rest(String),
}

/// What was said, and the text of it.
#[derive(Default)]
struct Done {
    parts: Vec<Turn>,
    rest: Option<Turn>,
}

pub struct Ahead {
    request: Request,
    /// Bytes of the transcript that were handed over in parts.
    given: usize,
    jobs: mpsc::Sender<Job>,
    done: mpsc::Receiver<Done>,
}

impl Ahead {
    /// `wanted` is false once the recording ended.
    pub fn start(
        request: Request,
        wanted: impl Fn() -> bool + Send + 'static,
    ) -> Result<Self, String> {
        let (jobs, queue) = mpsc::channel();
        let (tx, done) = mpsc::channel();
        let asked = request.clone();
        crate::runtime::spawn_dedicated("cleanup-ahead", move || {
            let _ = tx.send(work(queue, wanted, |parts, raw, limit| {
                let whole = parts.is_empty() && limit == AHEAD_TIMEOUT;
                let (before, user) = asked.messages(parts, raw, whole);
                let Request {
                    spec,
                    ticket,
                    system,
                } = &asked;
                cleaner::cleaner().try_ahead(spec, *ticket, system, &before, &user, limit)
            }));
        })?;
        Ok(Self {
            request,
            given: 0,
            jobs,
            done,
        })
    }

    /// The transcript so far. `settled` is its beginning that stays as it is.
    pub fn heard(&mut self, settled: &str, text: &str, paused: bool) {
        for job in next(&mut self.given, settled, text, paused) {
            let _ = self.jobs.send(job);
        }
    }

    /// The cleaned up text of `raw`, if the work done ahead was of use.
    pub fn finish(self, raw: &str, request: &Request) -> Option<String> {
        drop(self.jobs);
        if self.request != *request {
            return None;
        }
        let done = self.done.recv().ok()?;
        let cleaner = cleaner::cleaner();
        if cleaner.ticket() != request.ticket {
            return None;
        }
        assemble(raw, done, |parts, left| {
            let (before, user) = request.messages(parts, left, false);
            let Request {
                spec,
                ticket,
                system,
            } = request;
            cleaner
                .clean(spec, *ticket, system, &before, &user)
                .inspect_err(|e| eprintln!("[llm] last part: {e}"))
                .ok()
        })
    }
}

/// What can be cleaned now that this much was heard.
fn next(given: &mut usize, settled: &str, text: &str, paused: bool) -> Vec<Job> {
    let mut jobs = Vec::new();
    if let Some(new) = settled.get(*given..) {
        let end = finished(new);
        if end >= PART {
            jobs.push(Job::Part(new[..end].trim().to_string()));
            *given += end;
        }
    }
    if paused && let Some(rest) = text.get(*given..).map(str::trim) {
        // Without the answer to a long one, a guess at the end is no use.
        if !rest.is_empty() && rest.len() <= REST {
            jobs.push(Job::Rest(rest.to_string()));
        }
    }
    jobs
}

fn work(
    jobs: mpsc::Receiver<Job>,
    wanted: impl Fn() -> bool,
    clean: impl Fn(&[Turn], &str, Duration) -> Option<String>,
) -> Done {
    let mut done = Done::default();
    for job in jobs {
        if !wanted() {
            break;
        }
        match job {
            Job::Part(raw) => {
                done.rest = None;
                // The end cleans from here on.
                let Some(text) = clean(&done.parts, &raw, WORK_TIMEOUT) else {
                    break;
                };
                done.parts.push((raw, text));
            }
            Job::Rest(raw) => {
                done.rest = clean(&done.parts, &raw, AHEAD_TIMEOUT).map(|text| (raw, text));
            }
        }
    }
    done
}

/// The whole text, with `clean` for what is still missing. `None` if nothing
/// was done ahead, or `raw` is not what it was done for.
fn assemble(
    raw: &str,
    done: Done,
    clean: impl FnOnce(&[Turn], &str) -> Option<String>,
) -> Option<String> {
    let mut left = raw.trim();
    for (said, _) in &done.parts {
        left = left.strip_prefix(said.as_str())?.trim_start();
    }
    let from_pause = matches!(&done.rest, Some((said, _)) if said == left);
    let last = match done.rest {
        Some((_, text)) if from_pause => text,
        _ if done.parts.is_empty() => return None,
        _ if left.is_empty() => String::new(),
        _ => clean(&done.parts, left)?,
    };
    let count = done.parts.len() + usize::from(from_pause);
    eprintln!("[llm] {count} parts cleaned while speaking");
    let mut text: Vec<&str> = done.parts.iter().map(|(_, text)| text.as_str()).collect();
    text.push(last.trim());
    Some(text.join(" ").trim().to_string())
}

/// Where the last but one sentence ends, in bytes. The last one stays open:
/// "No, Tuesday" would correct it.
fn finished(text: &str) -> usize {
    let (mut last, mut before) = (0, 0);
    // Letters just before, so that "Dr." and "3." are no ends.
    let mut letters = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let space = chars.peek().is_none_or(|(_, next)| next.is_whitespace());
        let end = match c {
            '。' | '！' | '？' => true,
            '?' | '!' => space,
            '.' | '…' => space && letters > 3,
            _ => false,
        };
        if end {
            (before, last) = (last, at + c.len_utf8());
        }
        letters = if c.is_alphabetic() { letters + 1 } else { 0 };
    }
    before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt;

    fn turn(said: &str, text: &str) -> Turn {
        (said.to_string(), text.to_string())
    }

    #[test]
    fn the_last_sentence_stays_open() {
        for (text, done) in [
            ("", ""),
            ("Meet me on Monday.", ""),
            ("Hello there. Meet me on Monday.", "Hello there."),
            ("Hello there. Meet me on Monday. No, on", "Hello there."),
            (
                "¿Quedamos? Claro que quiero. Llama al Dr. Pérez",
                "¿Quedamos?",
            ),
            (
                "It costs 3.5 euros. Call Mr. Smith. Yes",
                "It costs 3.5 euros.",
            ),
            ("今日は。明日は。昨日", "今日は。"),
            ("no punctuation at all in here", ""),
        ] {
            assert_eq!(&text[..finished(text)], done, "{text}");
        }
    }

    #[test]
    fn long_speech_goes_in_parts_and_a_short_rest_at_a_pause() {
        let show = |jobs: Vec<Job>| -> Vec<String> {
            let show = |job| match job {
                Job::Part(raw) => format!("part {}", raw.len()),
                Job::Rest(raw) => format!("rest {raw}"),
            };
            jobs.into_iter().map(show).collect()
        };
        let mut given = 0;
        assert!(next(&mut given, "", "Hello.", false).is_empty());
        assert_eq!(show(next(&mut given, "", "Hello.", true)), ["rest Hello."]);

        let closed = format!("{}And then", "All of this is final. ".repeat(20));
        let text = format!("{closed} we left.");
        let jobs = show(next(&mut given, &closed, &text, true));
        let rest = "rest All of this is final. And then we left.";
        assert_eq!(jobs, [&format!("part {}", 19 * 22 - 1), rest]);
        // Every sentence once.
        assert!(next(&mut given, &closed, &text, false).is_empty());
    }

    #[test]
    fn the_parts_are_cleaned_in_order_until_one_fails() {
        let run = |jobs: Vec<Job>, wanted: bool| {
            let (tx, rx) = mpsc::channel();
            jobs.into_iter().for_each(|job| tx.send(job).unwrap());
            drop(tx);
            work(
                rx,
                || wanted,
                |parts, raw, _| (raw != "bad").then(|| format!("{raw} after {}", parts.len())),
            )
        };
        let part = |raw: &str| Job::Part(raw.to_string());
        let rest = |raw: &str| Job::Rest(raw.to_string());

        let done = run(vec![rest("a"), part("a"), part("b"), rest("c")], true);
        assert_eq!(done.parts, [turn("a", "a after 0"), turn("b", "b after 1")]);
        assert_eq!(done.rest, Some(turn("c", "c after 2")));

        let done = run(vec![part("a"), part("bad"), part("c"), rest("d")], true);
        assert_eq!(done.parts, [turn("a", "a after 0")]);
        assert_eq!(done.rest, None);

        assert!(run(vec![part("a")], false).parts.is_empty());
    }

    #[test]
    fn only_what_is_missing_is_cleaned_at_the_end() {
        let done = |rest: Option<Turn>| Done {
            parts: vec![turn("one.", "One."), turn("two.", "Two.")],
            rest,
        };
        let never = |_: &[Turn], _: &str| -> Option<String> { panic!("nothing is missing") };
        let all = |done, raw| assemble(raw, done, |_, left| Some(format!("[{left}]")));

        assert_eq!(
            all(done(None), "one. two. three"),
            Some("One. Two. [three]".into())
        );
        let rest = Some(turn("three", "Three."));
        let text = assemble("one. two. three", done(rest.clone()), never);
        assert_eq!(text, Some("One. Two. Three.".into()));
        // More was said after the pause.
        assert_eq!(
            all(done(rest), "one. two. three four"),
            Some("One. Two. [three four]".into())
        );
        assert_eq!(
            assemble("one. two.", done(None), never),
            Some("One. Two.".into())
        );
        // Another transcript than the one they were made for.
        assert_eq!(assemble("One, two. three", done(None), never), None);
        assert_eq!(assemble("one. two.", Done::default(), never), None);
        assert_eq!(assemble("one.", done(None), |_, _| None), None);
    }

    #[test]
    fn only_for_the_first_model_on_the_card_and_the_same_settings() {
        use crate::settings::LlmEntry;
        let root = tempfile::tempdir().unwrap();
        stt::fake_install(root.path(), stt::CLEANUP_PACK_ID);
        stt::fake_install(root.path(), "gemma-4-e4b");
        let mut settings = AppSettings::default();
        settings.language_models.entries = vec![LlmEntry::local("gemma-4-e4b")];
        let request = |settings: &AppSettings| Request::new(settings, root.path());
        assert!(request(&settings).is_none());
        settings.language_models.cleanup_enabled = true;
        let usual = request(&settings).unwrap();

        // Paragraphs are asked for in parts, but not of who wrote a prompt.
        let (before, user) = usual.messages(&[turn("a", "A")], "b", false);
        let asked = |raw| format!("<transcript>{raw}</transcript>\n\n{HINT}");
        assert_eq!((before, user), (vec![(asked("a"), "A".into())], asked("b")));
        assert_eq!(
            usual.messages(&[], "b", true).1,
            "<transcript>b</transcript>"
        );
        settings.language_models.cleanup_prompt = "Shout.".into();
        let own = request(&settings).unwrap();
        assert_eq!(
            own.messages(&[], "b", false).1,
            "<transcript>b</transcript>"
        );

        // Made with other instructions: of no use.
        let ahead = Ahead::start(usual.clone(), || true).unwrap();
        assert_eq!(ahead.finish("b", &own), None);

        settings.language_models.local_cpu_only = true;
        assert!(request(&settings).is_none());
        settings.language_models.local_cpu_only = false;
        let server = LlmEntry::ollama("http://example.test", "custom");
        settings.language_models.entries.insert(0, server);
        assert!(request(&settings).is_none());
    }
}
