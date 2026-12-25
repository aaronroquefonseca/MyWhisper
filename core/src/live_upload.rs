//! Sends a recording to the first server while it is still being made, so
//! that the text is almost there when the speaker stops.
//!
//! Only a shortcut: whatever goes wrong here, the finished recording is
//! sent the usual way. `ws(s)://` servers get it in sherpa's streaming
//! protocol. `http(s)://` ones only if they are a computer running
//! MyWhisper, because others may not take a file without a size.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use reqwest::blocking::multipart::{Form, Part};

use crate::server_stt::{
    CONNECT_TIMEOUT_SECS, ChainPart, INFERENCE_TIMEOUT_SECS, Transcript, capped_text,
    http_transcribe_url, is_ws, part_entries, ws_connect, ws_done, ws_send,
};
use crate::settings::{SttChainEntry, SttEntryKind, SttSettings};
use crate::textnorm::{WHISPER_PROMPT_CHARS, dictionary_prompt};

/// Longest recording, with room for its text.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(3700);

pub struct LiveUpload {
    entry: SttChainEntry,
    language: String,
    /// `None` ends the recording. Dropping this without it gives it up.
    sound: Sender<Option<Vec<i16>>>,
    /// The server takes it.
    ready: Arc<AtomicBool>,
    text: Receiver<Result<String, String>>,
}

/// The server a recording goes to first, if it can take it early.
fn first(stt: &SttSettings, part: ChainPart) -> Option<&SttChainEntry> {
    part_entries(stt, part)
        .next()
        .filter(|e| e.kind == SttEntryKind::SelfHosted && e.streaming && !e.url.trim().is_empty())
}

impl LiveUpload {
    pub fn start(
        stt: &SttSettings,
        words: impl FnOnce() -> Vec<String>,
        rate: u32,
    ) -> Option<Self> {
        let entry = first(stt, ChainPart::All)?.clone();
        let prompt = dictionary_prompt(&words(), WHISPER_PROMPT_CHARS);
        let (sound, heard) = mpsc::channel();
        let (say, text) = mpsc::channel();
        let ready = Arc::new(AtomicBool::new(false));
        let upload = Upload {
            entry: entry.clone(),
            language: stt.language.clone(),
            prompt,
            rate,
            ready: ready.clone(),
        };
        std::thread::Builder::new()
            .name("live-upload".into())
            .spawn(move || {
                let _ = say.send(if is_ws(&upload.entry.url) {
                    upload.websocket(&heard)
                } else {
                    upload.http(heard)
                });
            })
            .ok()?;
        Some(Self {
            entry,
            language: stt.language.clone(),
            sound,
            ready,
            text,
        })
    }

    pub fn push(&self, samples: &[i16]) {
        let _ = self.sound.send(Some(samples.to_vec()));
    }

    /// The text, unless the settings changed meanwhile or anything failed.
    pub fn finish(
        self,
        stt: &SttSettings,
        part: ChainPart,
        superseded: impl Fn() -> bool,
    ) -> Option<Transcript> {
        if first(stt, part) != Some(&self.entry)
            || stt.language != self.language
            // Still connecting: the usual way is as fast.
            || !self.ready.load(Ordering::SeqCst)
        {
            return None;
        }
        self.sound.send(None).ok()?;
        let limit = Instant::now() + Duration::from_secs(INFERENCE_TIMEOUT_SECS);
        while Instant::now() < limit && !superseded() {
            match self.text.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(text)) if !text.is_empty() => {
                    return Some(Transcript {
                        text,
                        engine: format!("self-hosted {}", self.entry.url.trim()),
                    });
                }
                Err(RecvTimeoutError::Timeout) => {}
                Ok(_) | Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        None
    }
}

struct Upload {
    entry: SttChainEntry,
    language: String,
    prompt: Option<String>,
    rate: u32,
    ready: Arc<AtomicBool>,
}

impl Upload {
    fn websocket(self, heard: &Receiver<Option<Vec<i16>>>) -> Result<String, String> {
        let mut socket = ws_connect(&self.entry.url, &self.entry.api_key)?;
        self.ready.store(true, Ordering::SeqCst);
        let mut resampler = crate::audio::Resampler::new(self.rate);
        while let Some(samples) = heard.recv().map_err(|_| "given up")? {
            ws_send(&mut socket, &resampler.process(&samples))?;
        }
        ws_done(socket)
    }

    fn http(self, heard: Receiver<Option<Vec<i16>>>) -> Result<String, String> {
        let url = http_transcribe_url(self.entry.url.trim());
        let client = crate::tls::blocking_client()?
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .timeout(TOTAL_TIMEOUT)
            .build()
            .map_err(|e| format!("http client: {e}"))?;
        let key = self.entry.api_key.trim();
        let signed = |request: reqwest::blocking::RequestBuilder| match key {
            "" => request,
            key => request.bearer_auth(key),
        };

        let base = url.strip_suffix("/audio/transcriptions");
        let models = format!("{}/models", base.ok_or("unusual address")?);
        let models = signed(client.get(models).timeout(Duration::from_secs(10)));
        let models = capped_text(models.send().map_err(|e| e.to_string())?, "models")?;
        let models: serde_json::Value = serde_json::from_str(&models).map_err(|e| e.to_string())?;
        if models.pointer("/data/0/id").and_then(|id| id.as_str()) != Some("mywhisper") {
            return Err("this server gets whole recordings only".into());
        }
        self.ready.store(true, Ordering::SeqCst);

        // The file goes last: transcription starts once the rest is known.
        let mut form = Form::new().text("stream", "true");
        if !matches!(self.language.trim(), "" | "auto") {
            form = form.text("language", self.language);
        }
        if let Some(prompt) = self.prompt {
            form = form.text("prompt", prompt);
        }
        let file = Part::reader(WavInTheMaking::new(self.rate, heard))
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|e| format!("multipart: {e}"))?;
        let answer = signed(client.post(&url))
            .multipart(form.part("file", file))
            .send()
            .map_err(|e| format!("request: {e}"))?;
        if !answer.status().is_success() {
            return Err(format!("server {}", answer.status()));
        }
        whole_text(&capped_text(answer, "transcription")?).ok_or_else(|| "no text came".to_string())
    }
}

/// The last event has the whole text.
fn whole_text(events: &str) -> Option<String> {
    events
        .lines()
        .filter_map(|line| serde_json::from_str(line.strip_prefix("data:")?.trim()).ok())
        .find(|event: &serde_json::Value| event["type"] == "transcript.text.done")
        .and_then(|event| Some(event["text"].as_str()?.trim().to_string()))
}

/// A WAV file that grows with the recording. The HTTP client reads 8 KB at a
/// time, a quarter of a second.
struct WavInTheMaking {
    heard: Receiver<Option<Vec<i16>>>,
    /// Bytes to hand out, from `at` on.
    bytes: Vec<u8>,
    at: usize,
}

impl WavInTheMaking {
    fn new(rate: u32, heard: Receiver<Option<Vec<i16>>>) -> Self {
        let mut head = crate::audio::wav_bytes_16k(&[]);
        head[24..28].copy_from_slice(&rate.to_le_bytes());
        head[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
        // Nobody knows the size yet.
        head[4..8].fill(0xff);
        head[40..44].fill(0xff);
        Self {
            heard,
            bytes: head,
            at: 0,
        }
    }
}

impl Read for WavInTheMaking {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.at == self.bytes.len() {
            let given_up = |_| std::io::Error::other("the recording was given up");
            let Some(samples) = self.heard.recv().map_err(given_up)? else {
                return Ok(0);
            };
            self.bytes = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            self.at = 0;
        }
        let n = out.len().min(self.bytes.len() - self.at);
        out[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    fn settings(url: &str) -> SttSettings {
        let entry = |kind, url: &str| SttChainEntry {
            id: url.to_string(),
            name: String::new(),
            kind,
            enabled: true,
            provider: String::new(),
            url: url.to_string(),
            model: String::new(),
            api_key: "pass word".to_string(),
            streaming: true,
        };
        SttSettings {
            language: "es".to_string(),
            entries: vec![
                entry(SttEntryKind::SelfHosted, url),
                entry(SttEntryKind::Cloud, "https://example.com"),
            ],
            ..SttSettings::default()
        }
    }

    fn start(stt: &SttSettings) -> LiveUpload {
        LiveUpload::start(stt, || vec!["Aarón".to_string()], 48_000).unwrap()
    }

    fn wait_until_ready(live: &LiveUpload) {
        let limit = Instant::now() + Duration::from_secs(10);
        while !live.ready.load(Ordering::SeqCst) {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn head(reader: &mut BufReader<TcpStream>) -> String {
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).unwrap(), 0);
        }
        head
    }

    fn answer(socket: &mut TcpStream, body: &str) {
        let length = body.len();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{body}"
        )
        .unwrap();
    }

    fn chunk(reader: &mut BufReader<TcpStream>) -> std::io::Result<Vec<u8>> {
        let mut size = String::new();
        if reader.read_line(&mut size)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let mut data = vec![0; usize::from_str_radix(size.trim(), 16).unwrap() + 2];
        reader.read_exact(&mut data)?;
        data.truncate(data.len() - 2);
        Ok(data)
    }

    /// A computer running MyWhisper. Tells each piece it gets, and whether
    /// the upload came to its end.
    fn computer(model: &'static str) -> (String, Receiver<Result<Vec<u8>, bool>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let mut socket = socket.unwrap();
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let asked = head(&mut reader).to_lowercase();
                assert!(asked.starts_with("get /v1/models "), "{asked}");
                assert!(asked.contains("authorization: bearer pass word\r\n"));
                answer(&mut socket, &format!(r#"{{"data":[{{"id":"{model}"}}]}}"#));
                if model != "mywhisper" {
                    continue;
                }
                let sent = head(&mut reader).to_lowercase();
                assert!(sent.starts_with("post /v1/audio/transcriptions "), "{sent}");
                assert!(sent.contains("authorization: bearer pass word\r\n"));
                loop {
                    match chunk(&mut reader) {
                        Ok(data) if data.is_empty() => {
                            tell.send(Err(true)).unwrap();
                            break;
                        }
                        Ok(data) => tell.send(Ok(data)).unwrap(),
                        Err(_) => {
                            tell.send(Err(false)).unwrap();
                            return;
                        }
                    }
                }
                let events = "data: {\"type\":\"transcript.text.delta\",\"delta\":\"Hola\"}\n\n\
                              data: {\"type\":\"transcript.text.done\",\"text\":\"Hola, mundo.\"}\n\n";
                answer(&mut socket, events);
            }
        });
        (url, told)
    }

    /// Everything until `wanted` arrived.
    fn receive(told: &Receiver<Result<Vec<u8>, bool>>, wanted: &[u8]) -> Vec<u8> {
        let mut all = Vec::new();
        while !all.windows(wanted.len()).any(|w| w == wanted) {
            all.extend(told.recv_timeout(Duration::from_secs(10)).unwrap().unwrap());
        }
        all
    }

    #[test]
    fn the_computer_gets_the_recording_while_it_is_made() {
        let (url, told) = computer("mywhisper");
        let stt = settings(&url);
        let live = start(&stt);
        live.push(&[0x1111; 8192]);
        let form = receive(&told, &[0x11; 960]);
        let text = String::from_utf8_lossy(&form);
        let place = |what: &str| {
            text.find(what)
                .unwrap_or_else(|| panic!("{what} in {text}"))
        };
        assert!(place("name=\"stream\"\r\n\r\ntrue") < place("name=\"file\""));
        assert!(place("name=\"language\"\r\n\r\nes") < place("name=\"file\""));
        assert!(place("name=\"prompt\"\r\n\r\nAarón") < place("name=\"file\""));
        let wav = form.windows(4).position(|w| w == b"RIFF").unwrap();
        assert_eq!(form[wav + 24..wav + 28], 48_000u32.to_le_bytes());
        assert_eq!(form[wav + 40..wav + 44], [0xff; 4]);
        live.push(&[0x2222; 8192]);
        receive(&told, &[0x22; 960]);
        let text = live.finish(&stt, ChainPart::All, || false).unwrap();
        assert_eq!(text.text, "Hola, mundo.");
        assert_eq!(text.engine, format!("self-hosted {url}"));
        while told.recv_timeout(Duration::from_secs(10)).unwrap() != Err(true) {}

        // Cancelled: the computer sees no end.
        let live = start(&stt);
        live.push(&[0x3333; 8192]);
        receive(&told, &[0x33; 960]);
        drop(live);
        while told.recv_timeout(Duration::from_secs(10)).unwrap() != Err(false) {}
    }

    #[test]
    fn everything_else_goes_the_usual_way() {
        let usual = |live: LiveUpload, stt: &SttSettings| {
            assert!(live.finish(stt, ChainPart::All, || false).is_none());
        };
        // Another server, nobody there, and one that never answers.
        let (other, _told) = computer("whisper-1");
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let silent = format!("http://{}", silent.local_addr().unwrap());
        for url in [
            other.as_str(),
            "http://127.0.0.1:9",
            &silent,
            "ws://127.0.0.1:9",
        ] {
            let stt = settings(url);
            let live = start(&stt);
            live.push(&[1; 480]);
            std::thread::sleep(Duration::from_millis(100));
            let begun = Instant::now();
            usual(live, &stt);
            assert!(begun.elapsed() < Duration::from_secs(1));
        }
        // Changed while recording, or cancelled after it.
        let (url, _told) = computer("mywhisper");
        let stt = settings(&url);
        let live = start(&stt);
        wait_until_ready(&live);
        let mut changed = settings(&url);
        changed.language = "en".to_string();
        usual(live, &changed);
        let (url, _told) = computer("mywhisper");
        let stt = settings(&url);
        let live = start(&stt);
        wait_until_ready(&live);
        assert!(live.finish(&stt, ChainPart::All, || true).is_none());

        // Not wanted, or not the first in the list.
        let mut stt = settings(&url);
        stt.entries[0].streaming = false;
        assert!(LiveUpload::start(&stt, Vec::new, 16_000).is_none());
        stt.entries.remove(0);
        assert!(LiveUpload::start(&stt, Vec::new, 16_000).is_none());
    }

    #[test]
    fn a_websocket_gets_it_too_and_sentences_are_joined() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stt = settings(&format!("ws://{}", listener.local_addr().unwrap()));
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            use tungstenite::Message;
            let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let mut samples = 0;
            loop {
                match socket.read().unwrap() {
                    Message::Binary(sound) => {
                        samples += sound.len() / 4;
                        tell.send(samples).unwrap();
                    }
                    Message::Text(_) => break,
                    _ => {}
                }
            }
            for text in [
                r#"{"text":"Ho","is_final":false}"#,
                r#"{"text":"Hola.","is_final":true}"#,
                r#"{"text":"¿Qué","is_final":false}"#,
                r#"{"text":"¿Qué tal?","is_final":true}"#,
                "Done!",
            ] {
                socket.send(Message::text(text)).unwrap();
            }
        });
        let live = start(&stt);
        live.push(&[1000; 4800]);
        // 16 kHz, before the end.
        let heard = told.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!((1590..=1600).contains(&heard), "{heard}");
        let text = live.finish(&stt, ChainPart::All, || false).unwrap();
        assert_eq!(text.text, "Hola. ¿Qué tal?");
    }
}
