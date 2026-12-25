//! Text while somebody is still speaking, with any local model.
//!
//! Models made for it take the sound as it comes. The others transcribe
//! the open end of the recording again and again. Once it is long, the
//! part up to a pause is closed: its text stays, and only the rest is
//! repeated. The pauses are the ones [`local_transcribe`] cuts at, so the
//! final text is the one the whole recording gives. (Whisper takes a whole
//! recording uncut: with more than 40 s, about 1 word in 200 differs.)

use std::time::Instant;

use crate::audio::{ENGINE_RATE, VadResult, apply_vad};
use crate::engine::{self, engine};
use crate::stt::ModelEntry;
use crate::transcribe::{WHOLE_PART, local_transcribe, quiet_point};

/// New sound before the open end is transcribed again. Slow computers wait
/// longer: at most half of the time goes to text that is thrown away.
const LOOK: usize = ENGINE_RATE as usize;
/// Models invent words for silence. Quieter than any speech.
const SILENCE: f32 = 0.01;

type Transcribe = Box<dyn Fn(&[f32]) -> Result<String, String>>;

pub enum Live {
    Stream(engine::Stream<'static>),
    Repeat(Repeat),
}

pub struct Repeat {
    transcribe: Transcribe,
    /// Text of the closed parts.
    closed: String,
    /// Sound after them, and how much of it had its last look.
    open: Vec<f32>,
    seen: usize,
    look: usize,
}

impl Live {
    /// Loads the model when needed.
    pub fn new(
        model: &'static ModelEntry,
        spec: engine::Spec,
        lang: String,
        words: Vec<String>,
        ticket: u64,
    ) -> Result<Self, String> {
        if model.streaming {
            return Ok(Self::Stream(engine().stream(&spec, ticket, &lang)?));
        }
        Ok(Self::repeat(Box::new(move |audio| {
            local_transcribe(model, &spec, &lang, audio, &words, ticket)
        })))
    }

    pub fn repeat(transcribe: Transcribe) -> Self {
        Self::Repeat(Repeat {
            transcribe,
            closed: String::new(),
            open: Vec::new(),
            seen: 0,
            look: LOOK,
        })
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
            Self::Repeat(Repeat { open, closed, .. }) if open.is_empty() => Ok(closed),
            Self::Repeat(repeat) => repeat.with_closed(&repeat.open),
        }
    }
}

impl Repeat {
    fn with_closed(&self, audio: &[f32]) -> Result<String, String> {
        let text = (self.transcribe)(audio)?;
        Ok(format!("{} {}", self.closed, text).trim().to_string())
    }

    fn hear(&mut self, audio: &[f32], behind: bool) -> Result<Option<String>, String> {
        self.open.extend_from_slice(audio);
        let mut closed = false;
        while self.open.len() > WHOLE_PART {
            let end = quiet_point(&self.open, WHOLE_PART);
            self.closed = self.with_closed(&self.open[..end])?;
            self.open.drain(..end);
            self.seen = 0;
            closed = true;
        }
        if !behind
            && self.open.len() >= self.seen + self.look
            && apply_vad(&self.open, SILENCE) != VadResult::Silence
        {
            self.seen = self.open.len();
            let start = Instant::now();
            match self.with_closed(&self.open) {
                Ok(text) => {
                    let took = start.elapsed().as_secs_f32() * ENGINE_RATE as f32;
                    self.look = LOOK.max(2 * took as usize);
                    return Ok(Some(text));
                }
                // Only a look. The sound is still here for the next one.
                Err(e) => eprintln!("[live] {e}"),
            }
        }
        Ok(closed.then(|| self.closed.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const SECOND: usize = ENGINE_RATE as usize;

    /// Speech with a pause every 7 s. "Transcribed" as what was heard.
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

    fn listener() -> (Live, Arc<Mutex<usize>>) {
        let work = Arc::new(Mutex::new(0));
        let counted = work.clone();
        let live = Live::repeat(Box::new(move |audio| {
            assert!(audio.len() <= WHOLE_PART);
            *counted.lock().unwrap() += audio.len();
            Ok(heard(audio))
        }));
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

        // As it is spoken.
        let (mut live, _) = listener();
        let mut looks = 0;
        for chunk in audio.chunks(SECOND / 5) {
            looks += usize::from(live.hear(chunk, false).unwrap().is_some());
        }
        assert!((100..=135).contains(&looks), "{looks}");
        assert_eq!(live.finish().unwrap(), whole.join(" "));

        // As a file: every second of it is transcribed once.
        let (mut live, work) = listener();
        for chunk in audio.chunks(30 * SECOND) {
            live.hear(chunk, true).unwrap();
        }
        assert_eq!(live.finish().unwrap(), whole.join(" "));
        assert_eq!(*work.lock().unwrap(), audio.len());
    }

    #[test]
    fn silence_gets_no_text_and_a_failed_look_costs_nothing() {
        let (mut live, work) = listener();
        assert_eq!(live.hear(&vec![0.001; 5 * SECOND], false).unwrap(), None);
        assert_eq!(*work.lock().unwrap(), 0);

        let fail = Arc::new(Mutex::new(true));
        let failing = fail.clone();
        let mut live = Live::repeat(Box::new(move |audio| match *failing.lock().unwrap() {
            true => Err("busy".into()),
            false => Ok(heard(audio)),
        }));
        let audio = speech(3);
        assert_eq!(live.hear(&audio, false).unwrap(), None);
        *fail.lock().unwrap() = false;
        assert_eq!(live.finish().unwrap(), heard(&audio));
        assert_eq!(listener().0.finish().unwrap(), "");
    }
}
