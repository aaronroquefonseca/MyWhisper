//! The text of a recording while it is made, with any local model.
//!
//! Models made for it take the sound as it comes. With the others, the part
//! up to a pause is closed once the recording is long: its text stays. In
//! every pause of the speaker the rest is transcribed ahead of time. If
//! nothing more is said, that is the final text, and it is there at once.
//! To show words in between, the open end is transcribed again and again.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::audio::{ENGINE_RATE, VAD_FRAME};
use crate::engine;
use crate::transcribe::quiet_point;

/// New sound before words are shown again. Slow computers wait longer: at
/// most half of the time goes to text that is thrown away.
const LOOK: usize = ENGINE_RATE as usize;
/// A local microphone is checked every 40 ms. Three quiet frames can
/// overlap the natural gap between a final word and hotkey release.
const LOCAL_PAUSE: usize = ENGINE_RATE as usize * 120 / 1000;
const PAUSE: usize = ENGINE_RATE as usize * 3 / 10;
/// Working ahead must not hold up the final text for longer than this.
const AHEAD: Duration = Duration::from_millis(500);
/// Models invent words for silence. Quieter than any speech.
const SILENCE: f32 = 0.01;

/// Gets the sound, and the text before it.
pub type Transcribe = Box<dyn Fn(&[f32], &str) -> Result<String, String>>;

/// What matters about a model that works in parts.
#[derive(Clone, Copy)]
pub struct Model {
    /// Most sound in one part.
    pub part: usize,
    /// It goes on from the text before, and writes in the same way: with
    /// punctuation or without.
    pub goes_on: bool,
}

pub enum Live {
    Stream(engine::Stream<'static>),
    Repeat(Repeat),
}

pub struct Repeat {
    transcribe: Transcribe,
    model: Model,
    /// Words are shown while somebody speaks.
    shown: bool,
    pause: usize,
    /// Text of the closed parts.
    closed: String,
    /// Sound after them, and the last look at it: how much it heard, and
    /// the text.
    open: Vec<f32>,
    look: Option<(usize, String)>,
    /// New sound before the next look that is not in a pause.
    wait: usize,
    /// One failure is enough: each try could load the model again.
    failed: bool,
    loudest: f32,
}

/// How long the model took the last time.
static TOOK: AtomicU64 = AtomicU64::new(0);

/// Time since `start`. In tests no time passes, so that no result depends on
/// how fast the computer is.
fn passed(start: Instant) -> Duration {
    if cfg!(test) {
        Duration::ZERO
    } else {
        start.elapsed()
    }
}

/// Whether to transcribe ahead in a pause, after `new` samples and with a
/// model that `took` this long the last time.
fn worth_it(new: usize, took: Duration) -> bool {
    took <= AHEAD && new as f32 / ENGINE_RATE as f32 >= 4.0 * took.as_secs_f32()
}

/// Volume of the loudest moment.
fn loudest(audio: &[f32]) -> f32 {
    audio
        .chunks(VAD_FRAME)
        .map(|frame| (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt())
        .fold(0.0, f32::max)
}

fn punctuated(text: &str) -> bool {
    text.contains(['.', ',', '?', '!', ';', ':', '。', '、', '，'])
}

/// For a text without any punctuation, its first words with some. Shown to
/// the model, it writes the rest like that. Words in another language would
/// make it translate.
fn example(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 8 || punctuated(text) {
        return None;
    }
    let mut example = String::new();
    for (i, four) in words.as_chunks::<4>().0.iter().take(4).enumerate() {
        let four = four.join(" ");
        let mut letters = four.chars();
        match letters.next() {
            // The second four go on after a comma.
            Some(first) if i != 1 => example.extend(first.to_uppercase()),
            Some(first) => example.push(first),
            None => {}
        }
        example += letters.as_str();
        example += if i == 0 { ", " } else { ". " };
    }
    Some(example.trim_end().to_string())
}

impl Live {
    pub fn repeat(shown: bool, model: Model, transcribe: Transcribe) -> Self {
        Self::Repeat(Repeat {
            transcribe,
            model,
            shown,
            pause: PAUSE,
            closed: String::new(),
            open: Vec::new(),
            look: None,
            wait: LOOK,
            failed: false,
            loudest: 0.0,
        })
    }

    /// Poll the local microphone more often. Shared streams retain their
    /// existing cadence and pause policy.
    pub(crate) fn local_mic(&mut self) {
        if let Self::Repeat(repeat) = self {
            repeat.pause = LOCAL_PAUSE;
        }
    }

    pub(crate) fn at_pause(&self) -> bool {
        matches!(self, Self::Repeat(repeat) if repeat.complete())
    }

    /// The beginning of `text`, its text so far, that is as good as final.
    pub(crate) fn settled<'a>(&'a self, text: &'a str) -> &'a str {
        match self {
            Self::Stream(_) => text,
            Self::Repeat(repeat) => &repeat.closed,
        }
    }

    /// Hear more sound (16 kHz). The text so far, if it may have changed.
    /// `behind`: more sound is waiting, so do nothing that is repeated later.
    pub fn hear(&mut self, audio: &[f32], behind: bool) -> Result<Option<String>, String> {
        match self {
            Self::Stream(stream) => stream.feed(audio).map(Some),
            Self::Repeat(repeat) => repeat.hear(audio, behind),
        }
    }

    pub fn finish(self) -> Result<String, String> {
        match self {
            Self::Stream(stream) => stream.finish(),
            Self::Repeat(repeat) => repeat.finish(),
        }
    }
}

impl Repeat {
    fn with_closed(&self, audio: &[f32], last: bool) -> Result<String, String> {
        /// More than enough to go on from, in bytes.
        const BEFORE: usize = 400;
        let start = Instant::now();
        let from = self
            .closed
            .ceil_char_boundary(self.closed.len().saturating_sub(BEFORE));
        let before = &self.closed[from..];
        let goes_on = self.model.goes_on && punctuated(before);
        let mut text = (self.transcribe)(audio, if goes_on { before } else { "" })?;
        // All the parts after this one would be written like that too.
        if !last
            && self.model.goes_on
            && let Some(example) = example(&text)
        {
            text = (self.transcribe)(audio, &example)?;
        }
        TOOK.store(passed(start).as_millis() as u64, Ordering::Relaxed);
        Ok(format!("{} {}", self.closed, text).trim().to_string())
    }

    /// Far below the voice of who speaks, so that no soft word is lost.
    fn silent(&self, audio: &[f32]) -> bool {
        loudest(audio) < SILENCE.min(self.loudest / 30.0)
    }

    /// The last look ended in a pause, and nothing was said since.
    fn complete(&self) -> bool {
        let Some((heard, _)) = self.look else {
            return false;
        };
        self.silent(&self.open[heard.saturating_sub(self.pause)..])
    }

    fn look_now(&self) -> bool {
        if self.failed || self.loudest < SILENCE || self.complete() {
            return false;
        }
        let new = self.open.len() - self.look.as_ref().map_or(0, |(heard, _)| *heard);
        let took = Duration::from_millis(TOOK.load(Ordering::Relaxed));
        let paused =
            self.open.len() > self.pause && self.silent(&self.open[self.open.len() - self.pause..]);
        self.shown && new >= self.wait || paused && worth_it(new, took)
    }

    fn hear(&mut self, audio: &[f32], behind: bool) -> Result<Option<String>, String> {
        self.open.extend_from_slice(audio);
        self.loudest = self.loudest.max(loudest(audio));
        let mut closed = false;
        while self.open.len() > self.model.part {
            let end = quiet_point(&self.open, self.model.part);
            self.closed = self.with_closed(&self.open[..end], false)?;
            self.open.drain(..end);
            self.look = None;
            closed = true;
        }
        if !behind && self.look_now() {
            let start = Instant::now();
            match self.with_closed(&self.open, true) {
                Ok(text) => {
                    self.look = Some((self.open.len(), text.clone()));
                    let took = passed(start).as_secs_f32() * ENGINE_RATE as f32;
                    self.wait = LOOK.max(2 * took as usize);
                    return Ok(Some(text));
                }
                // Only a look: the end tries again.
                Err(e) => {
                    eprintln!("[live] {e}");
                    self.failed = true;
                }
            }
        }
        Ok(closed.then(|| self.closed.clone()))
    }

    fn finish(self) -> Result<String, String> {
        if self.complete()
            && let Some((_, text)) = self.look
        {
            return Ok(text);
        }
        if self.open.is_empty() || !self.closed.is_empty() && self.silent(&self.open) {
            return Ok(self.closed);
        }
        self.with_closed(&self.open, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcribe::WHOLE_PART;
    use std::sync::{Arc, Mutex};

    const SECOND: usize = ENGINE_RATE as usize;
    const PLAIN: Model = Model {
        part: WHOLE_PART,
        goes_on: false,
    };

    /// Speech with a pause of half a second every 7 s. "Transcribed" as what was heard.
    fn speech(seconds: usize) -> Vec<f32> {
        (0..seconds * SECOND)
            .map(|i| {
                if i % (7 * SECOND) < SECOND / 2 {
                    0.0
                } else {
                    0.1 + i as f32 / 1e8
                }
            })
            .collect()
    }

    fn heard(audio: &[f32]) -> String {
        format!("{}@{}", audio.len(), audio.iter().sum::<f32>())
    }

    fn listener(shown: bool) -> (Live, Arc<Mutex<usize>>) {
        let work = Arc::new(Mutex::new(0));
        let counted = work.clone();
        let live = Live::repeat(
            shown,
            PLAIN,
            Box::new(move |audio: &[f32], _| {
                assert!(audio.len() <= WHOLE_PART);
                *counted.lock().unwrap() += audio.len();
                Ok(heard(audio))
            }),
        );
        (live, work)
    }

    #[test]
    fn the_final_text_is_the_one_of_the_whole_recording() {
        let audio = speech(130);
        let mut whole = Vec::new();
        let mut rest = &audio[..];
        while rest.len() > WHOLE_PART {
            let (part, after) = rest.split_at(quiet_point(rest, WHOLE_PART));
            whole.push(heard(part));
            rest = after;
        }
        whole.push(heard(rest));
        assert!(whole.len() > 3);

        // As it is spoken. Unless the words are shown, it only works ahead in
        // the pauses.
        for (shown, often) in [(true, 100..=160), (false, 15..=40)] {
            let (mut live, _) = listener(shown);
            let mut looks = 0;
            for chunk in audio.chunks(SECOND / 5) {
                looks += usize::from(live.hear(chunk, false).unwrap().is_some());
            }
            assert!(often.contains(&looks), "{looks}");
            assert_eq!(live.finish().unwrap(), whole.join(" "));
        }

        // As a file: every second of it is transcribed once.
        let (mut live, work) = listener(true);
        for chunk in audio.chunks(30 * SECOND) {
            live.hear(chunk, true).unwrap();
        }
        assert_eq!(live.finish().unwrap(), whole.join(" "));
        assert_eq!(*work.lock().unwrap(), audio.len());
    }

    #[test]
    fn the_text_of_the_last_pause_is_final_unless_more_is_said() {
        let quiet = |seconds: f32| vec![0.0005; (seconds * SECOND as f32) as usize];
        let voice = vec![0.2; 2 * SECOND];
        for (after, again) in [
            (quiet(1.0), false),
            // A soft word, and one right at the end.
            ([quiet(0.3), vec![0.008; SECOND / 5]].concat(), true),
            (vec![0.2; SECOND / 50], true),
        ] {
            let (mut live, work) = listener(false);
            live.hear(&voice, false).unwrap();
            assert_eq!(*work.lock().unwrap(), 0);
            assert!(live.hear(&quiet(0.4), false).unwrap().is_some());
            let first = *work.lock().unwrap();
            live.hear(&after, true).unwrap();
            let all = [voice.clone(), quiet(0.4), after].concat();
            let text = live.finish().unwrap();
            let worked = *work.lock().unwrap();
            assert_eq!(worked, if again { first + all.len() } else { first });
            assert_eq!(text, heard(if again { &all } else { &all[..first] }));
        }
    }

    #[test]
    fn local_pause_reuses_the_text_only_while_speech_stays_quiet() {
        let (mut live, work) = listener(false);
        live.local_mic();
        live.hear(&vec![0.2; SECOND * 2], false).unwrap();
        assert_eq!(live.hear(&[0.0; LOCAL_PAUSE - 1], false).unwrap(), None);
        let text = live.hear(&[0.0], false).unwrap().unwrap();
        assert!(live.at_pause());
        assert_eq!(live.hear(&[0.0; SECOND], false).unwrap(), None);
        assert_eq!(*work.lock().unwrap(), SECOND * 2 + LOCAL_PAUSE);
        live.hear(&[0.012; SECOND / 20], true).unwrap();
        assert!(!live.at_pause());
        assert_ne!(live.finish().unwrap(), text);
    }

    #[test]
    fn slow_computers_do_not_work_ahead() {
        let ms = Duration::from_millis;
        assert!(worth_it(SECOND, ms(0)));
        assert!(worth_it(SECOND, ms(250)));
        // At most a quarter of the time.
        assert!(!worth_it(SECOND, ms(300)));
        assert!(worth_it(2 * SECOND, ms(500)));
        assert!(!worth_it(60 * SECOND, ms(501)));
    }

    #[test]
    fn silence_gets_no_text_and_a_failed_look_costs_nothing() {
        let (mut live, work) = listener(true);
        assert_eq!(live.hear(&vec![0.001; 5 * SECOND], false).unwrap(), None);
        assert_eq!(*work.lock().unwrap(), 0);

        // Nor does the silence after a closed part.
        let mut long = vec![0.2; 15 * SECOND];
        long.extend(vec![0.0; 6 * SECOND]);
        let (mut live, work) = listener(false);
        live.hear(&long, true).unwrap();
        let closed = *work.lock().unwrap();
        assert!(closed > 15 * SECOND);
        assert!(!live.finish().unwrap().contains(' '));
        assert_eq!(*work.lock().unwrap(), closed);

        let (fail, tries) = (Arc::new(Mutex::new(true)), Arc::new(Mutex::new(0)));
        let (failing, tried) = (fail.clone(), tries.clone());
        let mut live = Live::repeat(
            true,
            PLAIN,
            Box::new(move |audio, _| {
                *tried.lock().unwrap() += 1;
                match *failing.lock().unwrap() {
                    true => Err("busy".into()),
                    false => Ok(heard(audio)),
                }
            }),
        );
        let audio = speech(6);
        for chunk in audio.chunks(SECOND) {
            assert_eq!(live.hear(chunk, false).unwrap(), None);
        }
        assert_eq!(*tries.lock().unwrap(), 1);
        *fail.lock().unwrap() = false;
        assert_eq!(live.finish().unwrap(), heard(&audio));
        assert_eq!(listener(true).0.finish().unwrap(), "");
    }

    #[test]
    fn punctuation_goes_from_part_to_part_in_the_language_that_is_spoken() {
        const SAID: &str = "ella dijo que no vendría hasta el lunes";
        let asked = Arc::new(Mutex::new(Vec::new()));
        let heard = asked.clone();
        // Writes like the text it is shown.
        let model = Model {
            part: 5 * SECOND,
            goes_on: true,
        };
        let mut live = Live::repeat(
            false,
            model,
            Box::new(move |_, before| {
                heard.lock().unwrap().push(before.to_string());
                Ok(match before {
                    "" => SAID.to_string(),
                    _ => format!("{SAID}."),
                })
            }),
        );
        live.hear(&vec![0.2; 12 * SECOND], true).unwrap();
        let text = live.finish().unwrap();
        let asked = asked.lock().unwrap();
        assert_eq!(
            asked[..2],
            ["", "Ella dijo que no, vendría hasta el lunes."].map(String::from)
        );
        assert_eq!(asked[2], format!("{SAID}."));
        assert_eq!(text, vec![format!("{SAID}."); asked.len() - 1].join(" "));
        assert_eq!(example("sí, claro que sí, mañana te lo mando todo"), None);
        assert_eq!(example("solo cuatro palabras aquí"), None);
    }
}
