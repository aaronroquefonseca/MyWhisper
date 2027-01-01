use super::*;
use std::sync::mpsc;

pub(super) fn free_port() -> u16 {
    let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    probe.local_addr().unwrap().port()
}

pub(super) fn settings(network: bool) -> SharingSettings {
    SharingSettings {
        enabled: true,
        network,
        port: free_port(),
        password: "contraseña buena".into(),
        at_once: 2,
    }
}

/// A server whose model answers "heard", and the jobs it was given.
fn start(settings: &SharingSettings) -> (Server, mpsc::Receiver<Job>, String) {
    let (jobs, seen) = mpsc::channel();
    let server = serve(
        settings,
        Arc::new(move |job| {
            jobs.send(job).unwrap();
            Ok("heard".to_string())
        }),
        Arc::new(|_| Err("not here".to_string())),
    )
    .unwrap();
    (server, seen, format!("http://127.0.0.1:{}", settings.port))
}

pub(super) fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
}

/// What the phone apps send.
fn upload(url: &str, wav: Vec<u8>) -> reqwest::blocking::RequestBuilder {
    upload_with(&client(), url, wav)
}

fn upload_with(
    client: &reqwest::blocking::Client,
    url: &str,
    wav: Vec<u8>,
) -> reqwest::blocking::RequestBuilder {
    let mut body = Vec::new();
    for (head, value) in [
        (
            "name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav",
            wav,
        ),
        ("name=\"model\"", b"whisper-1".to_vec()),
        ("name=\"language\"", b"es-ES".to_vec()),
        ("name=\"prompt\"", b"MyWhisper, PostgreSQL".to_vec()),
    ] {
        body.extend(format!("--xyz\r\nContent-Disposition: form-data; {head}\r\n\r\n").bytes());
        body.extend(value);
        body.extend(b"\r\n");
    }
    body.extend(b"--xyz--\r\n");
    client
        .post(url)
        .header("Content-Type", "multipart/form-data; boundary=xyz")
        .body(body)
}

fn one_second() -> Vec<u8> {
    crate::audio::wav_bytes_16k(&[8192; ENGINE_RATE as usize])
}

#[test]
fn the_network_needs_the_password() {
    let settings = settings(true);
    let (server, seen, base) = start(&settings);
    for path in ["/v1/audio/transcriptions", "/inference"] {
        let url = format!("{base}{path}");
        let status = |request: reqwest::blocking::RequestBuilder| request.send().unwrap().status();
        // Also when the upload is far larger than what a socket holds.
        assert_eq!(status(upload(&url, vec![0; 20_000_000])), 401);
        assert_eq!(status(upload(&url, one_second()).bearer_auth("wrong")), 401);
        assert!(seen.try_recv().is_err(), "nothing reached the model");

        let answer = upload(&url, one_second())
            .bearer_auth("contraseña buena")
            .send()
            .unwrap();
        assert_eq!(answer.status(), 200);
        assert_eq!(answer.text().unwrap(), r#"{"text":"heard"}"#);
        let job = seen.recv().unwrap();
        assert_eq!(job.audio.len(), ENGINE_RATE as usize);
        assert!((job.audio[100] - 0.25).abs() < 0.001);
        assert_eq!(job.wish.language.as_deref(), Some("es"));
        assert_eq!(job.wish.words, ["MyWhisper", "PostgreSQL"]);
    }
    let get = |path: &str| {
        client()
            .get(format!("{base}{path}"))
            .bearer_auth("contraseña buena")
            .send()
            .unwrap()
            .status()
    };
    assert_eq!(get("/v1/models"), 200);
    assert_eq!(get("/"), 404);
    let noise = upload(&format!("{base}/inference"), b"not a sound".to_vec());
    assert_eq!(
        noise
            .bearer_auth("contraseña buena")
            .send()
            .unwrap()
            .status(),
        400
    );

    // Off means no port.
    drop(server);
    TcpListener::bind((Ipv4Addr::UNSPECIFIED, settings.port)).unwrap();
}

/// An address of this computer that is not loopback.
fn outside() -> Option<std::net::IpAddr> {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    // Sends nothing.
    probe.connect("192.0.2.1:9").ok()?;
    let own = probe.local_addr().unwrap().ip();
    (!own.is_loopback()).then_some(own)
}

#[test]
fn the_network_needs_encryption() {
    let Some(own) = outside() else {
        eprintln!("skipped: this computer has no network");
        return;
    };
    let settings = settings(true);
    let (_server, seen, _) = start(&settings);
    let path = format!("{own}:{}/v1/audio/transcriptions", settings.port);
    let send = |scheme: &str, key: &str| {
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .use_preconfigured_tls(crate::tls::client_config(key).unwrap())
            .build()
            .unwrap();
        upload_with(&client, &format!("{scheme}://{path}"), one_second())
            .bearer_auth(key)
            .send()
    };
    let plain = send("http", &settings.password).unwrap();
    assert_eq!(plain.status(), 426);
    assert!(plain.text().unwrap().contains("https://"));
    for wrong in ["", "contraseña mala"] {
        let error = send("https", wrong).unwrap_err();
        assert!(crate::tls::wrong_password(&error), "{error:?}");
    }
    assert!(seen.try_recv().is_err(), "nothing reached the model");
    // Twice: the second time the proof is known.
    for _ in 0..2 {
        let answer = send("https", &settings.password).unwrap();
        assert_eq!(answer.text().unwrap(), r#"{"text":"heard"}"#);
        seen.recv().unwrap();
    }
    // A known computer does not let another password through.
    assert!(send("https", "contraseña mala").is_err());

    // Other programs see an ordinary certificate nobody vouches for.
    let strict = client().get(format!("https://{path}")).send().unwrap_err();
    assert!(!crate::tls::wrong_password(&strict));
    let lenient = reqwest::blocking::Client::builder()
        .no_proxy()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let answer = upload_with(&lenient, &format!("https://{path}"), one_second())
        .bearer_auth(&settings.password)
        .send()
        .unwrap();
    assert_eq!(answer.status(), 200);
}

/// Somebody in between has their own key: a proof copied from the real
/// computer is for another one.
#[test]
fn a_copied_proof_is_worthless() {
    use crate::tls::sharing_tls::{Verifier, name};
    use rustls::client::danger::ServerCertVerifier;
    let password = "contraseña buena";
    let (real, own) = (
        rcgen::KeyPair::generate().unwrap(),
        rcgen::KeyPair::generate().unwrap(),
    );
    let public = rcgen::PublicKeyData::subject_public_key_info(&real);
    let proof = name(password, "00ff", &public);
    let verifier = Verifier {
        usual: std::sync::Arc::new(
            rustls_platform_verifier::Verifier::new(std::sync::Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .unwrap(),
        ),
        password: password.into(),
    };
    let accepted = |key: &rcgen::KeyPair| {
        let certificate = rcgen::CertificateParams::new([proof.clone()])
            .unwrap()
            .self_signed(key)
            .unwrap();
        verifier
            .verify_server_cert(
                certificate.der(),
                &[],
                &"192.168.1.20".try_into().unwrap(),
                &[],
                rustls::pki_types::UnixTime::now(),
            )
            .is_ok()
    };
    assert!(accepted(&real));
    assert!(!accepted(&own));
}

#[test]
fn this_computer_only_is_invisible_from_outside() {
    let settings = settings(false);
    let (_server, _seen, base) = start(&settings);
    // Free on every other address.
    TcpListener::bind((Ipv4Addr::new(127, 0, 0, 2), settings.port)).unwrap();
    let url = format!("{base}/inference");
    assert_eq!(upload(&url, one_second()).send().unwrap().status(), 200);
    let web_page = upload(&url, one_second()).header("Origin", "https://example.com");
    assert_eq!(web_page.send().unwrap().status(), 401);
}

#[test]
fn a_network_without_a_password_is_not_allowed() {
    let mut s = settings(true);
    assert!(allowed(&s));
    s.password = "  short  ".into();
    assert!(!allowed(&s));
    s.network = false;
    assert!(allowed(&s));
    s.enabled = false;
    assert!(!allowed(&s));

    let password = new_password();
    assert_eq!(password.len(), 19);
    assert_ne!(password, new_password());
}

#[test]
fn the_earlier_network_setting_gets_a_password_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    adopt_old_setting(&store);
    assert!(!store.load_settings().sharing.enabled);

    let mut old = store.load_settings();
    old.stt.lan_expose = true;
    old.stt.server_port = "9090".into();
    store.save_settings(&old).unwrap();
    adopt_old_setting(&store);
    let sharing = store.load_settings().sharing;
    assert!(allowed(&sharing) && sharing.network);
    assert_eq!(sharing.port, 9090);
    adopt_old_setting(&store);
    assert_eq!(store.load_settings().sharing, sharing);
}

#[test]
fn broken_forms_are_refused() {
    assert!(boundary("application/json; boundary=x").is_none());
    let long = format!("multipart/form-data; boundary={}", "x".repeat(71));
    assert!(boundary(&long).is_none());
    assert_eq!(
        boundary("multipart/form-data; charset=utf-8; boundary=\"a b\"").as_deref(),
        Some("a b")
    );
    for body in [
        "",
        "--x",
        "--x--\r\n",
        "--x\r\nno head",
        "--x\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\ncut off",
    ] {
        assert!(fields(body.as_bytes(), "x").0.is_empty(), "{body:?}");
        assert!(read_job(body.as_bytes(), "x").is_err());
    }
    let empty = "--x\r\ncontent-disposition: form-data; name=\"prompt\"\r\n\r\n\r\n--x--";
    assert_eq!(
        fields(empty.as_bytes(), "x").0,
        [("prompt".to_string(), &b""[..])]
    );
}

#[test]
fn only_so_many_recordings_are_transcribed_at_once() {
    for at_once in [1, 2] {
        let settings = SharingSettings {
            at_once,
            ..settings(false)
        };
        let (now, most) = (Arc::new(Mutex::new(0)), Arc::new(Mutex::new(0)));
        let seen = most.clone();
        let server = serve(
            &settings,
            Arc::new(move |_| {
                {
                    let mut now = now.lock().unwrap();
                    *now += 1;
                    let mut most = most.lock().unwrap();
                    *most = (*now).max(*most);
                }
                std::thread::sleep(Duration::from_millis(200));
                *now.lock().unwrap() -= 1;
                Ok("heard".to_string())
            }),
            Arc::new(|_| Err("not here".to_string())),
        )
        .unwrap();
        let url = &format!("http://127.0.0.1:{}/inference", settings.port);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(move || {
                    let reply = upload(url, one_second()).send().unwrap();
                    assert_eq!(reply.status(), 200);
                });
            }
        });
        assert_eq!(*seen.lock().unwrap(), at_once);
        drop(server);
    }
}
