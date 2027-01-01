//! Sends a recording to the first server while it is still being made, so
//! that the text is almost there when the speaker stops.
//!
//! Only a shortcut: whatever goes wrong here, the finished recording is
//! sent the usual way. `ws(s)://` servers get it in sherpa's streaming
//! protocol. `http(s)://` ones only if they are a computer running
//! MyWhisper, because others may not take a file without a size.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use futures_util::future::{Either, select};
use reqwest::multipart::{Form, Part};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{oneshot, watch};
use tokio::time::{sleep, timeout};

use crate::audio::{Resampler, f32_to_i16};
use crate::server_stt::{
    CONNECT_TIMEOUT_SECS, ChainPart, INFERENCE_TIMEOUT_SECS, RESPONSE_CAP, Transcript,
    http_transcribe_url, is_ws, part_entries,
};
use crate::settings::{SttChainEntry, SttEntryKind, SttSettings};
use crate::textnorm::{WHISPER_PROMPT_CHARS, dictionary_prompt};

/// A computer running MyWhisper says every 2 s that it is there. After
/// this long without a word, the connection is dead.
const QUIET: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 6 });

pub struct LiveUpload {
    /// Dropped first: nothing more is sent, and the connection is cut.
    _wanted: watch::Sender<()>,
    entry: SttChainEntry,
    language: String,
    /// `None` ends the recording.
    sound: UnboundedSender<Option<Vec<i16>>>,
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
        let (sound, heard) = unbounded_channel();
        let (say, text) = mpsc::channel();
        let (wanted, still_wanted) = watch::channel(());
        let ready = Arc::new(AtomicBool::new(false));
        let upload = Upload {
            entry: entry.clone(),
            language: stt.language.clone(),
            prompt,
            ready: ready.clone(),
        };
        let sound_in = Sound {
            heard,
            wanted: still_wanted.clone(),
            resampler: Resampler::new(rate),
        };
        std::thread::Builder::new()
            .name("live-upload".into())
            .spawn(move || {
                let mut wanted = still_wanted;
                let _ = say.send(crate::ws::block_on(async {
                    let given_up = std::pin::pin!(wanted.changed());
                    match select(given_up, std::pin::pin!(upload.run(sound_in))).await {
                        Either::Left(_) => Err("given up".to_string()),
                        Either::Right((text, _)) => text,
                    }
                }));
            })
            .ok()?;
        Some(Self {
            _wanted: wanted,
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

    /// The text. `None` if the settings changed meanwhile or anything
    /// failed: send the recording the usual way. An error if this server
    /// had all the time it can get.
    pub fn finish(
        self,
        stt: &SttSettings,
        part: ChainPart,
        superseded: impl Fn() -> bool,
    ) -> Option<Result<Transcript, String>> {
        if first(stt, part) != Some(&self.entry)
            || stt.language != self.language
            // Still connecting: the usual way is as fast.
            || !self.ready.load(Ordering::SeqCst)
        {
            return None;
        }
        self.sound.send(None).ok()?;
        let limit = Instant::now() + Duration::from_secs(INFERENCE_TIMEOUT_SECS);
        while !superseded() {
            match self.text.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(text)) if !text.is_empty() => {
                    return Some(Ok(Transcript {
                        text,
                        engine: format!("self-hosted {}", self.entry.url.trim()),
                    }));
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() < limit => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Some(Err("the server took too long".to_string()));
                }
                Ok(_) | Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        None
    }
}

/// The recording as it is made.
struct Sound {
    heard: UnboundedReceiver<Option<Vec<i16>>>,
    wanted: watch::Receiver<()>,
    resampler: Resampler,
}

impl Sound {
    /// The next samples at 16 kHz; `None` at the end.
    async fn next(&mut self) -> Option<Vec<f32>> {
        match self.heard.recv().await {
            // Given up. What still waits must not leave the phone.
            _ if self.wanted.has_changed().is_err() => std::future::pending().await,
            Some(Some(samples)) => Some(self.resampler.process(&samples)),
            _ => None,
        }
    }
}

struct Upload {
    entry: SttChainEntry,
    language: String,
    prompt: Option<String>,
    ready: Arc<AtomicBool>,
}

impl Upload {
    async fn run(self, mut sound: Sound) -> Result<String, String> {
        if !is_ws(&self.entry.url) {
            return self.http(sound).await;
        }
        let wish = crate::ws::Wish {
            language: &self.language,
            prompt: self.prompt.as_deref(),
        };
        let socket = crate::ws::connect(&self.entry.url, &self.entry.api_key, wish).await?;
        self.ready.store(true, Ordering::SeqCst);
        crate::ws::online(socket, async || sound.next().await, QUIET).await
    }

    async fn http(self, sound: Sound) -> Result<String, String> {
        let url = http_transcribe_url(self.entry.url.trim());
        let client = crate::tls::client(&self.entry.api_key)?
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .build()
            .map_err(|e| format!("http client: {e}"))?;
        let key = self.entry.api_key.trim();
        let signed = |request: reqwest::RequestBuilder| match key {
            "" => request,
            key => request.bearer_auth(key),
        };

        let base = url.strip_suffix("/audio/transcriptions");
        let models = format!("{}/models", base.ok_or("unusual address")?);
        let models = || signed(client.get(&models).timeout(Duration::from_secs(10)));
        let answer = capped(models().send().await, Duration::from_secs(10)).await?;
        let known: serde_json::Value =
            serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
        if known.pointer("/data/0/id").and_then(|id| id.as_str()) != Some("mywhisper") {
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
        let (all_sent, ended) = oneshot::channel();
        let file = Part::stream(reqwest::Body::wrap_stream(wav(sound, all_sent)))
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|e| format!("multipart: {e}"))?;
        let answer = signed(client.post(&url)).multipart(form.part("file", file));
        // It comes at once, but proxies may keep it until all of the sound
        // is there. That takes a while on a slow connection: wait while the
        // server can be reached, but only so long, because this connection
        // can be dead when a new one works.
        let late = async {
            let _ = ended.await;
            let reached = async {
                loop {
                    sleep(QUIET).await;
                    if models().timeout(QUIET).send().await.is_err() {
                        break;
                    }
                }
            };
            let _ = timeout(4 * QUIET, reached).await;
        };
        let answer = match select(std::pin::pin!(answer.send()), std::pin::pin!(late)).await {
            Either::Left((answer, _)) => answer,
            Either::Right(_) => return Err("no answer".into()),
        };
        whole_text(&capped(answer, QUIET).await?).ok_or_else(|| "no text came".to_string())
    }
}

/// The body of an answer that never stops for longer than `quiet`.
async fn capped(
    answer: reqwest::Result<reqwest::Response>,
    quiet: Duration,
) -> Result<Vec<u8>, String> {
    let mut answer = answer.map_err(|e| format!("request: {e}"))?;
    if !answer.status().is_success() {
        return Err(format!("server {}", answer.status()));
    }
    let mut body = Vec::new();
    loop {
        let more = timeout(quiet, answer.chunk()).await;
        match more.map_err(|_| "the server is gone")? {
            Ok(Some(more)) if body.len() + more.len() > RESPONSE_CAP => {
                return Err("response size limit exceeded".into());
            }
            Ok(Some(more)) => body.extend_from_slice(&more),
            Ok(None) => return Ok(body),
            Err(e) => return Err(format!("read body: {e}")),
        }
    }
}

/// The last event has the whole text.
fn whole_text(events: &[u8]) -> Option<String> {
    String::from_utf8_lossy(events)
        .lines()
        .filter_map(|line| serde_json::from_str(line.strip_prefix("data:")?.trim()).ok())
        .find(|event: &serde_json::Value| event["type"] == "transcript.text.done")
        .and_then(|event| Some(event["text"].as_str()?.trim().to_string()))
}

/// A WAV file that grows with the recording.
fn wav(
    sound: Sound,
    all_sent: oneshot::Sender<()>,
) -> impl futures_util::Stream<Item = Result<Vec<u8>, Infallible>> {
    let mut head = crate::audio::wav_bytes_16k(&[]);
    // Nobody knows the size yet.
    head[4..8].fill(0xff);
    head[40..44].fill(0xff);
    let state = (Some(head), sound, all_sent);
    futures_util::stream::unfold(state, |(head, mut sound, all_sent)| async move {
        let bytes = match head {
            Some(head) => head,
            None => match sound.next().await {
                Some(samples) => f32_to_i16(&samples)
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect(),
                None => {
                    let _ = all_sent.send(());
                    return None;
                }
            },
        };
        Some((Ok(bytes), (None, sound, all_sent)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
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

    /// A moment of sound as it is sent.
    fn wire(sample: i16) -> Vec<u8> {
        let sent = f32_to_i16(&[f32::from(sample) / 32768.0])[0];
        sent.to_le_bytes().repeat(480)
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
        let form = receive(&told, &wire(0x1111));
        let text = String::from_utf8_lossy(&form);
        let place = |what: &str| {
            text.find(what)
                .unwrap_or_else(|| panic!("{what} in {text}"))
        };
        assert!(place("name=\"stream\"\r\n\r\ntrue") < place("name=\"file\""));
        assert!(place("name=\"language\"\r\n\r\nes") < place("name=\"file\""));
        assert!(place("name=\"prompt\"\r\n\r\nAarón") < place("name=\"file\""));
        let wav = form.windows(4).position(|w| w == b"RIFF").unwrap();
        assert_eq!(form[wav + 24..wav + 28], 16_000u32.to_le_bytes());
        assert_eq!(form[wav + 40..wav + 44], [0xff; 4]);
        live.push(&[0x2222; 8192]);
        receive(&told, &wire(0x2222));
        let text = live
            .finish(&stt, ChainPart::All, || false)
            .unwrap()
            .unwrap();
        assert_eq!(text.text, "Hola, mundo.");
        assert_eq!(text.engine, format!("self-hosted {url}"));
        while told.recv_timeout(Duration::from_secs(10)).unwrap() != Err(true) {}

        // Cancelled: the computer sees no end.
        let live = start(&stt);
        live.push(&[0x3333; 8192]);
        receive(&told, &wire(0x3333));
        drop(live);
        while told.recv_timeout(Duration::from_secs(10)).unwrap() != Err(false) {}
    }

    #[test]
    fn a_cancelled_recording_stays_on_the_phone() {
        for scheme in ["http", "ws"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let stt = settings(&format!("{scheme}://{}", listener.local_addr().unwrap()));
            let live = start(&stt);
            live.push(&[0x4444; 160_000]);
            let mut socket = listener.accept().unwrap().0;
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            head(&mut reader);
            drop(live);
            // The connection is cut at once, though it still waited.
            let limit = Some(Duration::from_secs(2));
            socket.set_read_timeout(limit).unwrap();
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).unwrap();
            assert!(rest.is_empty());
            let _ = write!(socket, "HTTP/1.1 200 OK\r\n\r\n");
            listener.set_nonblocking(true).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            assert!(listener.accept().is_err());
        }
    }

    #[test]
    fn a_dead_connection_is_noticed_soon() {
        // It begins to answer and then nothing more comes; or nothing comes
        // at all, though the computer still answers on new connections.
        const BEGUN: &str = "HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n:\n\n";
        for (begins, limit) in [(BEGUN, 3 * QUIET), ("", 6 * QUIET)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let stt = settings(&format!("http://{}", listener.local_addr().unwrap()));
            std::thread::spawn(move || {
                for socket in listener.incoming() {
                    let mut socket = socket.unwrap();
                    std::thread::spawn(move || {
                        let mut reader = BufReader::new(socket.try_clone().unwrap());
                        while head(&mut reader).starts_with("GET ") {
                            answer(&mut socket, r#"{"data":[{"id":"mywhisper"}]}"#);
                        }
                        write!(socket, "{begins}").unwrap();
                        let _ = reader.read_to_end(&mut Vec::new());
                    });
                }
            });
            let live = start(&stt);
            live.push(&[1; 4800]);
            wait_until_ready(&live);
            let begun = Instant::now();
            assert!(live.finish(&stt, ChainPart::All, || false).is_none());
            assert!(begun.elapsed() < limit);
        }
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
            use tokio_tungstenite::tungstenite::{self, Message};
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
        let text = live
            .finish(&stt, ChainPart::All, || false)
            .unwrap()
            .unwrap();
        assert_eq!(text.text, "Hola. ¿Qué tal?");
    }
}
