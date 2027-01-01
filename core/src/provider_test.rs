//! Settings "Test" for a speech or cleanup provider: sends one short real
//! request through the same code a dictation uses, so a wrong key, model or
//! address fails here and not in the first dictation.

use crate::audio::wav_bytes_16k;
use crate::server_stt::{Transcript, transcribe_entry};
use crate::settings::{LlmEntry, SttChainEntry, SttSettings};
use std::time::Duration;

/// "Testing, one, two, three." (synthetic voice, 16 kHz mono i16).
const SPEECH: &[u8] = include_bytes!("../assets/test-speech-16k.s16le");
/// Long enough for a home server that loads its model on the first request.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Tests one entry (`kind` "stt" or "llm", `json` as stored in settings).
/// Returns what the provider answered. Blocking: never call it with the
/// engine lock held or on a UI thread.
pub fn run(kind: &str, json: &str) -> Result<String, String> {
    match kind {
        "stt" => {
            let entry: SttChainEntry =
                serde_json::from_str(json).map_err(|e| format!("bad entry: {e}"))?;
            with_timeout(move || {
                let (samples, _) = SPEECH.as_chunks::<2>();
                let pcm: Vec<i16> = samples.iter().map(|b| i16::from_le_bytes(*b)).collect();
                let pcm_f32: Vec<f32> = pcm.iter().map(|s| *s as f32 / 32768.0).collect();
                let stt = SttSettings {
                    language: "auto".to_string(),
                    ..Default::default()
                };
                transcribe_entry(&entry, &stt, &wav_bytes_16k(&pcm), &pcm_f32, &[])
                    .map(|Transcript { text, .. }| text)
            })
        }
        "llm" => {
            let entry: LlmEntry =
                serde_json::from_str(json).map_err(|e| format!("bad entry: {e}"))?;
            with_timeout(move || {
                crate::engine::llm_cleanup_one(
                    &entry,
                    crate::engine::effective_prompt(""),
                    "testing one two three",
                    std::path::Path::new(""),
                )
            })
        }
        other => Err(format!("unknown provider kind '{other}'")),
    }
}

/// A silent WebSocket server never times out by itself; the worker is left behind.
fn with_timeout(
    probe: impl FnOnce() -> Result<String, String> + Send + 'static,
) -> Result<String, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(probe());
    });
    rx.recv_timeout(TIMEOUT)
        .unwrap_or_else(|_| Err("timed out".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// One-shot HTTP server; returns its address and the request it got.
    fn serve(reply: &'static str) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let got = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req);
                if let Some((head, _)) = text.split_once("\r\n\r\n") {
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    let start = req.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    if n == 0 || req.len() >= start + len {
                        break;
                    }
                }
            }
            s.write_all(reply.as_bytes()).unwrap();
            req
        });
        (url, got)
    }

    fn stt(url: &str) -> String {
        serde_json::json!({
            "id": "a", "name": "A", "kind": "SelfHosted", "enabled": true, "provider": "",
            "url": url, "model": "whisper-1", "api_key": "k",
        })
        .to_string()
    }

    #[test]
    fn speech_test_sends_audio_and_returns_the_text() {
        let (url, got) = serve(
            "HTTP/1.1 200 OK\r\ncontent-length: 20\r\nconnection: close\r\n\r\n{\"text\":\"testing 1\"}",
        );
        assert_eq!(run("stt", &stt(&url)).unwrap(), "testing 1");
        let req = got.join().unwrap();
        assert!(req.starts_with(b"POST /v1/audio/transcriptions"));
        assert!(req.len() > SPEECH.len());
    }

    /// The old check accepted any status but 401 and 403.
    #[test]
    fn speech_test_fails_on_an_unknown_model() {
        let (url, _got) = serve(
            "HTTP/1.1 404 Not Found\r\ncontent-length: 8\r\nconnection: close\r\n\r\nno model",
        );
        assert!(run("stt", &stt(&url)).unwrap_err().contains("404"));
    }

    /// As `apps/linux/src/tls.rs` makes it. Answers every connection.
    fn shared_computer(password: &str) -> String {
        let key = rcgen::KeyPair::generate().unwrap();
        let public = rcgen::PublicKeyData::subject_public_key_info(&key);
        let name = crate::tls::sharing_tls::name(password, "00ff", &public);
        let certificate = rcgen::CertificateParams::new([name])
            .and_then(|params| params.self_signed(&key))
            .unwrap();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key.into())
            .unwrap();
        let config = std::sync::Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let tls = rustls::ServerConnection::new(config.clone()).unwrap();
                let mut stream = rustls::StreamOwned::new(tls, socket.unwrap());
                let mut heard = Vec::new();
                let mut piece = [0u8; 16_384];
                // The form ends with its boundary and two dashes.
                while !heard.ends_with(b"--\r\n") {
                    match stream.read(&mut piece) {
                        Ok(n) if n > 0 => heard.extend(&piece[..n]),
                        _ => break,
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 16\r\nconnection: close\r\n\r\n{\"text\":\"heard\"}",
                );
                let _ = stream.flush();
            }
        });
        url
    }

    #[test]
    fn a_shared_computer_is_known_by_the_password() {
        assert_eq!(
            run("stt", &stt(&shared_computer("k"))).as_deref(),
            Ok("heard")
        );
        let error = run("stt", &stt(&shared_computer("other"))).unwrap_err();
        // The phone apps call this a problem with the key.
        assert!(error.contains("unauthorized"), "{error}");
    }
}
