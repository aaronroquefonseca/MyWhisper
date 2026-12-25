use super::super::tests::{client, settings};
use super::*;
use crate::transcribe::OnlineSession;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering};

const SECOND: usize = ENGINE_RATE as usize;

/// Hears "w1 w2 w3" in three seconds of sound. The wish comes first.
fn start(settings: &SharingSettings) -> (Server, Arc<AtomicUsize>) {
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = looks.clone();
    let listen: Listen = Arc::new(move |wish| {
        let counted = counted.clone();
        if wish.language.as_deref() == Some("xx") {
            return Err("no model".to_string());
        }
        Ok(Live::repeat(Box::new(move |audio| {
            counted.fetch_add(1, Ordering::SeqCst);
            let mut words = vec![wish.language.clone().unwrap_or_default()];
            words.extend(wish.words.clone());
            words.extend((1..=audio.len() / SECOND).map(|n| format!("w{n}")));
            Ok(words.join(" ").trim().to_string())
        })))
    });
    let transcribe = Arc::new(|_| Err("not here".to_string()));
    (serve(settings, transcribe, listen).unwrap(), looks)
}

const FORM: &str = "--xyz\r\nContent-Disposition: form-data; name=\"stream\"\r\n\r\ntrue\r\n\
    --xyz\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nes-ES\r\n\
    --xyz\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\n\r\n";

fn wav(seconds: usize) -> Vec<u8> {
    crate::audio::wav_bytes_16k(&vec![8192; seconds * SECOND])
}

/// The events of an answer: type and text.
fn event(line: &str) -> Option<(String, String)> {
    let event: serde_json::Value = serde_json::from_str(line.strip_prefix("data: ")?).unwrap();
    let text = ["delta", "text"].iter().find_map(|key| event[key].as_str());
    Some((
        event["type"].as_str().unwrap().to_string(),
        text.unwrap_or_default().to_string(),
    ))
}

#[test]
fn a_recording_is_transcribed_while_it_is_uploaded() {
    let settings = settings(true);
    let (_server, looks) = start(&settings);
    let begin = || {
        let mut socket = TcpStream::connect(("127.0.0.1", settings.port)).unwrap();
        let limit = Some(Duration::from_secs(10));
        socket.set_read_timeout(limit).unwrap();
        write!(
            socket,
            "POST /v1/audio/transcriptions HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\
             Authorization: Bearer contraseña buena\r\nTransfer-Encoding: chunked\r\n\
             Content-Type: multipart/form-data; boundary=xyz\r\n\r\n"
        )
        .unwrap();
        socket
    };
    let chunk = |socket: &mut TcpStream, data: &[u8]| {
        write!(socket, "{:x}\r\n", data.len()).unwrap();
        socket.write_all(data).unwrap();
        socket.write_all(b"\r\n").unwrap();
    };
    // Somebody who still records does not know the size.
    let mut head = wav(0);
    head[40..44].fill(0xff);
    let sound = &wav(1)[44..];

    let mut socket = begin();
    let mut lines = BufReader::new(socket.try_clone().unwrap()).lines();
    chunk(&mut socket, FORM.as_bytes());
    chunk(&mut socket, &head);
    let mut heard = String::new();
    let mut seconds = 0;
    // Text arrives before the end of the sound.
    while !heard.contains("w2") {
        seconds += 1;
        assert!(seconds < 40, "{heard:?}");
        // In odd pieces, as networks do.
        for piece in sound.chunks(9_999) {
            chunk(&mut socket, piece);
        }
        std::thread::sleep(Duration::from_millis(30));
        if seconds > 4 {
            let (kind, delta) = lines.find_map(|l| event(&l.unwrap())).unwrap();
            assert_eq!(kind, "transcript.text.delta");
            heard += &delta;
        }
    }
    chunk(&mut socket, b"\r\n--xyz--\r\n");
    socket.write_all(b"0\r\n\r\n").unwrap();
    let mut whole = String::new();
    for (kind, text) in lines.map_while(Result::ok).filter_map(|l| event(&l)) {
        match kind.as_str() {
            "transcript.text.delta" => heard += &text,
            "transcript.text.done" => whole = text,
            kind => panic!("{kind}"),
        }
    }
    assert!(whole.starts_with("es w1 w2") && whole.ends_with(&format!("w{seconds}")));
    assert_eq!(heard, whole);

    // Hanging up gives the recording up.
    let mut socket = begin();
    chunk(&mut socket, FORM.as_bytes());
    chunk(&mut socket, &head);
    std::thread::sleep(Duration::from_millis(200));
    let before = looks.load(Ordering::SeqCst);
    chunk(&mut socket, &sound[..SECOND]);
    drop(socket);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(looks.load(Ordering::SeqCst), before);
}

#[test]
fn a_whole_file_gets_events_too() {
    let settings = settings(false);
    let (_server, _) = start(&settings);
    let send = |language: &str, stream_first: bool, file: Vec<u8>| {
        let field = |name: &str, value: &[u8]| {
            let head = format!("--xyz\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n");
            [head.as_bytes(), value, b"\r\n"].concat()
        };
        let (stream, file) = (field("stream", b"true"), field("file", &file));
        let mut body = field("language", language.as_bytes());
        body.extend(match stream_first {
            true => [stream, file].concat(),
            false => [file, stream].concat(),
        });
        body.extend(b"--xyz--\r\n");
        client()
            .post(format!("http://127.0.0.1:{}/inference", settings.port))
            .header("Content-Type", "multipart/form-data; boundary=xyz")
            .body(body)
            .send()
            .unwrap()
    };
    for stream_first in [true, false] {
        let answer = send("es", stream_first, wav(3));
        assert_eq!(answer.headers()["content-type"], "text/event-stream");
        let events: Vec<_> = answer.text().unwrap().lines().filter_map(event).collect();
        let (last, deltas) = events.split_last().unwrap();
        assert_eq!(last.0, "transcript.text.done");
        assert_eq!(last.1, "es w1 w2 w3");
        let deltas: String = deltas.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(deltas, "es w1 w2 w3");
    }
    let failed = send("xx", true, wav(1)).text().unwrap();
    assert!(failed.contains(r#""message":"no model""#), "{failed}");
    assert_eq!(send("es", false, b"no sound".to_vec()).status(), 400);
}

#[test]
fn the_apps_websocket_client_gets_text_as_it_speaks() {
    let settings = settings(true);
    let (_server, _) = start(&settings);
    let url = format!("ws://127.0.0.1:{}/v1/audio/transcriptions", settings.port);
    let open = |password: &str| {
        OnlineSession::open_with_authorization(&url, password, Duration::from_secs(10))
    };
    assert!(open("wrong").is_err());
    let speech = [0.25; SECOND / 5];
    let mut session = open(&settings.password).unwrap();
    for _ in 0..20 {
        session.send_chunk(&speech).unwrap();
    }
    assert_eq!(session.finish().unwrap(), "w1 w2 w3 w4");

    // By hand, with wishes and text on the way.
    use tungstenite::client::IntoClientRequest;
    let connect = || {
        let mut request = url.as_str().into_client_request().unwrap();
        let password = header::HeaderValue::from_bytes("Bearer contraseña buena".as_bytes());
        let headers = request.headers_mut();
        headers.insert(header::AUTHORIZATION, password.unwrap());
        tungstenite::connect(request).unwrap().0
    };
    let sound = |seconds: usize| -> Vec<u8> {
        let samples = vec![0.25f32; seconds * SECOND];
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    };
    let mut socket = connect();
    let wish = r#"{"language": "es", "prompt": "Aarón, niri"}"#;
    socket.send(Message::text(wish)).unwrap();
    socket.send(Message::binary(sound(2))).unwrap();
    let early = socket.read().unwrap().into_text().unwrap();
    assert_eq!(early, r#"{"is_final":false,"text":"es Aarón niri w1 w2"}"#);
    socket.send(Message::text("Done")).unwrap();
    let last = socket.read().unwrap().into_text().unwrap();
    assert_eq!(last, r#"{"is_final":true,"text":"es Aarón niri w1 w2"}"#);
    assert_eq!(socket.read().unwrap().into_text().unwrap(), "Done!");
    assert!(socket.read().unwrap().is_close());

    // The phone apps with streaming off: all at once, without "Done".
    let mut socket = connect();
    let mut whole = ENGINE_RATE.to_le_bytes().to_vec();
    whole.extend((3 * ENGINE_RATE).to_le_bytes());
    whole.extend(sound(3));
    socket.send(Message::binary(whole)).unwrap();
    let text = socket.read().unwrap().into_text().unwrap();
    assert_eq!(text, r#"{"is_final":true,"text":"w1 w2 w3"}"#);

    // A failure is never taken for a transcript.
    let mut socket = connect();
    socket.send(Message::text(r#"{"language": "xx"}"#)).unwrap();
    socket.send(Message::binary(sound(1))).unwrap();
    let error = socket.read().unwrap().into_text().unwrap();
    assert!(error.contains("no model"), "{error}");
    assert!(socket.read().is_err());
}

#[test]
fn words_are_sent_once_when_two_texts_agree_on_them() {
    let mut steady = Steady::default();
    let mut sent = |text: &str| steady.more(text, false).unwrap_or_default();
    assert_eq!(sent("Hello word"), "");
    assert_eq!(sent("Hello world, how"), "Hello");
    assert_eq!(sent("Hello world, how are"), " world, how");
    // Changed after it was sent: goes on behind it once it is steady.
    assert_eq!(sent("Hello world. How are you"), "");
    assert_eq!(sent("Hello world. How are you, ñu"), " are");
    assert_eq!(
        steady.more("Hello world. How are you, ñu?", true).unwrap(),
        " you, ñu?"
    );

    let mut steady = Steady::default();
    assert_eq!(steady.more("今日は良い", false), None);
    assert_eq!(steady.more("今日は良い天気", false).unwrap(), "今日は良い");
    assert_eq!(
        steady.more("今日は良い天気です。", true).unwrap(),
        "天気です。"
    );
}

#[test]
fn only_plain_wav_files_are_read_early() {
    let form = |file: &[u8]| [FORM.as_bytes(), file].concat();
    let mut plain = wav(1);
    // One that knows its size is complete.
    assert_eq!(early(&form(&plain), "xyz"), Some(None));
    plain[40..44].fill(0xff);
    let found = early(&form(&plain), "xyz").unwrap().unwrap();
    assert_eq!((found.rate, found.start), (ENGINE_RATE, FORM.len() + 44));
    // Its head in pieces: not yet.
    for part in [0, 11, 30, 43] {
        assert_eq!(early(&form(&plain[..part]), "xyz"), None);
    }
    // Two channels, another format, no `stream` before it.
    let mut stereo = plain.clone();
    stereo[22] = 2;
    assert_eq!(early(&form(&stereo), "xyz"), Some(None));
    assert_eq!(early(&form(b"OggS, for example"), "xyz"), Some(None));
    let late = FORM.replacen("true", "nope", 1);
    assert_eq!(early(late.as_bytes(), "xyz"), Some(None));
    // Nonsense ends too.
    assert_eq!(early(&vec![b'x'; 70_000], "xyz"), Some(None));
    let mut broken = plain;
    broken[16..20].fill(0xff);
    let _ = early(&form(&broken), "xyz");
}
