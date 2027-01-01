//! Encrypted sharing between MyWhisper apps without a certificate to
//! install: the password both sides know vouches for the computer.
//!
//! The computer makes a certificate each time sharing starts. Its only name
//! is a random salt and a proof: a MAC over the certificate's public key,
//! with a key derived from the password. TLS shows that the computer owns
//! the public key and the proof that it knows the password, so somebody in
//! between gets neither the sound nor the password. Whoever connects can try
//! passwords against the proof on their own machine: the derivation is slow
//! on purpose, and the passwords MyWhisper makes have 80 random bits.

use aws_lc_rs::{hmac, pbkdf2};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, SignatureScheme};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};

/// A computer that shares says so in its answer to a WebSocket. It then takes
/// `{"language": "es", "prompt": "words, names"}` before the sound, which
/// other speech servers would not understand.
pub const HEADER: &str = "x-mywhisper";
/// Ends the name in the certificate.
const ZONE: &str = "mywhisper-sharing";
/// Keeps proofs of another version or use from passing as this one.
const CONTEXT: &[u8] = b"mywhisper sharing v1";
const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The certificate's name for a public key (its SubjectPublicKeyInfo).
pub fn name(password: &str, salt: &str, public_key: &[u8]) -> String {
    let mut derived = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        ROUNDS,
        salt.as_bytes(),
        password.trim().as_bytes(),
        &mut derived,
    );
    let key = hmac::Key::new(hmac::HMAC_SHA256, &derived);
    let proof = hex(hmac::sign(&key, &[CONTEXT, public_key].concat()).as_ref());
    // A part of a name has 63 letters at most.
    let (start, end) = proof.split_at(32);
    format!("{salt}.{start}.{end}.{ZONE}")
}

/// What a connection says when the password is not the computer's. The
/// phone apps look for "unauthorized".
pub const WRONG_PASSWORD: &str = "unauthorized: wrong or missing sharing password";

/// Trusts what `usual` trusts, and computers that know the password.
#[derive(Debug)]
pub struct Verifier {
    pub usual: Arc<dyn ServerCertVerifier>,
    pub password: String,
}

/// The last proof that held, with its password: deriving it takes a moment
/// and every dictation connects again.
static PROVEN: Mutex<Option<(String, CertificateDer<'static>)>> = Mutex::new(None);

impl Verifier {
    /// `None`: not a computer that shares its model.
    fn proven(&self, certificate: &CertificateDer) -> Option<bool> {
        let parsed = webpki::EndEntityCert::try_from(certificate).ok()?;
        let claimed = parsed
            .valid_dns_names()
            .find(|name| name.strip_suffix(ZONE).is_some_and(|n| n.ends_with('.')))?;
        let known = (self.password.clone(), certificate.clone().into_owned());
        let last = || PROVEN.lock().unwrap_or_else(PoisonError::into_inner);
        if last().as_ref() == Some(&known) {
            return Some(true);
        }
        let salt = claimed.split('.').next()?;
        let holds = !self.password.trim().is_empty()
            && name(&self.password, salt, &parsed.subject_public_key_info()) == claimed;
        if holds {
            *last() = Some(known);
        }
        Some(holds)
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        // First, so that the usual check does not log a failure each time.
        match self.proven(certificate) {
            Some(true) => Ok(ServerCertVerified::assertion()),
            Some(false) => Err(Error::General(WRONG_PASSWORD.into())),
            None => self
                .usual
                .verify_server_cert(certificate, intermediates, server, ocsp, now),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.usual
            .verify_tls12_signature(message, certificate, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.usual
            .verify_tls13_signature(message, certificate, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.usual.supported_verify_schemes()
    }
}
