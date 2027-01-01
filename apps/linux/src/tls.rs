//! TLS for speech servers: what the system trusts, and computers that share
//! their model, which prove themselves with the password.

#[path = "../../../shared/sharing_tls.rs"]
pub mod sharing_tls;

use std::sync::Arc;

/// `key` is what the request will carry: the sharing password if the server
/// is a computer that shares.
pub fn client_config(key: &str) -> Result<rustls::ClientConfig, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let usual = rustls_platform_verifier::Verifier::new(provider.clone())
        .map_err(|e| format!("tls roots: {e}"))?;
    let verifier = sharing_tls::Verifier {
        usual: Arc::new(usual),
        password: key.to_string(),
    };
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("tls versions: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok(config)
}

/// Whether a connection failed because of the sharing password.
pub fn wrong_password(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |e| e.source())
        .any(|e| e.to_string().contains(sharing_tls::WRONG_PASSWORD))
}

/// A certificate for one run of the sharing server.
pub fn server_config(password: &str) -> Result<rustls::ServerConfig, String> {
    let fail = |e: rcgen::Error| format!("certificate: {e}");
    let key = rcgen::KeyPair::generate().map_err(fail)?;
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| format!("rng: {e}"))?;
    let salt: String = salt.iter().map(|byte| format!("{byte:02x}")).collect();
    let public = rcgen::PublicKeyData::subject_public_key_info(&key);
    let name = sharing_tls::name(password, &salt, &public);
    let mut params = rcgen::CertificateParams::new([name]).map_err(fail)?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    let common = rcgen::DnType::CommonName;
    params.distinguished_name.push(common, "MyWhisper");
    let certificate = params.self_signed(&key).map_err(fail)?;
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("tls versions: {e}"))?
        .with_no_client_auth()
        .with_single_cert(vec![certificate.der().clone()], key.into())
        .map_err(|e| format!("certificate: {e}"))
}
