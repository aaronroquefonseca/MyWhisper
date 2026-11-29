//! Portable PCM resampling, voice activity detection, and WAV encoding.

/// Engine sample rate. whisper.cpp requires 16 kHz; sherpa servers
/// resample internally but get 16 kHz anyway for uniformity.
pub const ENGINE_RATE: u32 = 16_000;
/// Utterances shorter than this are dropped (key taps, mic blips).
pub const MIN_SAMPLES_16K: usize = 4_800; // 0.3 s

/// Incremental 16-bit mono resampler to [`ENGINE_RATE`].
/// Linear interpolation with previous-sample carry: no prefilter,
/// so ultrasonics alias down, but speech energy sits well below
/// the 8 kHz Nyquist and dictation quality is unaffected.
pub struct Resampler {
    from_rate: u32,
    /// Fractional position in source samples.
    pos: f64,
    step: f64,
    prev: f32,
    has_prev: bool,
}

impl Resampler {
    pub fn new(from_rate: u32) -> Self {
        Self {
            from_rate,
            pos: 0.0,
            step: from_rate as f64 / ENGINE_RATE as f64,
            prev: 0.0,
            has_prev: false,
        }
    }

    /// Resample a chunk, keeping fractional state for the next call.
    /// Output is f32 in [-1, 1] (sherpa wire format); use
    /// [`f32_to_i16`] for integer consumers.
    pub fn process(&mut self, input: &[i16]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        if self.from_rate == ENGINE_RATE {
            return input.iter().map(|s| *s as f32 / 32768.0).collect();
        }
        let cur: Vec<f32> = input.iter().map(|s| *s as f32 / 32768.0).collect();
        let n = cur.len() as i64;
        // Virtual array: index -1 is the previous chunk's last
        // sample (when known), 0..n the current chunk.
        let get = |idx: i64| -> Option<f32> {
            if idx < -1 || idx > n {
                None
            } else if idx == -1 {
                self.has_prev.then_some(self.prev)
            } else {
                cur.get(idx as usize).copied()
            }
        };
        let mut out = Vec::new();
        loop {
            let i = self.pos.floor() as i64;
            let frac = (self.pos - i as f64) as f32;
            let (Some(a), Some(b)) = (get(i), get(i + 1)) else {
                break;
            };
            out.push(a + (b - a) * frac);
            self.pos += self.step;
        }
        self.prev = cur[cur.len() - 1];
        self.has_prev = true;
        // Clamp so a degenerate (single-sample) chunk can't park
        // the position out of range and stall the stream.
        self.pos = (self.pos - n as f64).max(-1.0);
        out
    }

    /// Convenience: whole buffer at once.
    pub fn resample_all(from_rate: u32, input: &[i16]) -> Vec<f32> {
        Self::new(from_rate).process(input)
    }
}

pub fn f32_to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect()
}

/// Voice activity: trim leading/trailing silence and detect
/// all-silence utterances. Frame RMS over 30 ms windows at 16 kHz;
/// `gate` is the 0..1 amplitude fraction from settings (useful range
/// ~0.05..0.2 for normal mic levels; 0 disables the gate). Kept
/// speech is padded 150 ms each side so plosives survive.
pub const VAD_FRAME: usize = 480;
pub const VAD_PAD: usize = 2400;

#[derive(Debug, Clone, PartialEq)]
pub enum VadResult {
    Speech(Vec<f32>),
    Silence,
}

pub fn apply_vad(samples: &[f32], gate: f32) -> VadResult {
    if samples.is_empty() {
        return VadResult::Silence;
    }
    let gate = gate.clamp(0.0, 1.0);
    if gate <= 0.0 {
        return VadResult::Speech(samples.to_vec());
    }
    let mut first: Option<usize> = None;
    let mut last = 0usize;
    for (i, frame) in samples.chunks(VAD_FRAME).enumerate() {
        let sum: f32 = frame.iter().map(|s| s * s).sum();
        let rms = (sum / frame.len() as f32).sqrt();
        if rms >= gate {
            if first.is_none() {
                first = Some(i);
            }
            last = i;
        }
    }
    let Some(f0) = first else {
        return VadResult::Silence;
    };
    let from = (f0 * VAD_FRAME).saturating_sub(VAD_PAD);
    let to = ((last + 1) * VAD_FRAME + VAD_PAD).min(samples.len());
    VadResult::Speech(samples[from..to].to_vec())
}

/// Minimal WAV (16-bit PCM mono) builder, in RAM. Never touches disk:
/// the bytes go straight into HTTP multipart / debug paths.
pub fn wav_bytes_16k(samples: &[i16]) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut wav = Vec::with_capacity(44 + data_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&ENGINE_RATE.to_le_bytes());
    wav.extend_from_slice(&(ENGINE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}
