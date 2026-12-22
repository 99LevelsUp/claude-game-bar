//! Fetching a package's archive and checking it against its digest.
//!
//! The download goes over HTTPS through rustls with the ring provider and the bundled webpki roots:
//! no OpenSSL, no system TLS library. Its size is capped and it has timeouts. The body is taken as
//! the server sends it (no transfer decoding), so the bytes hashed are the archive's bytes.

use std::sync::Arc;
use std::time::Duration;

use gamebar_core::js::hex_lower;
use sha2::{Digest, Sha256};

/// The largest archive fetched.
pub const MAX_DOWNLOAD: u64 = 50 * 1024 * 1024;
/// The time to connect, TLS handshake included.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The time for the whole download.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Downloads `url` whole. The error names what went wrong (the network, TLS, the server's answer,
/// the size); it is always a fetch failure, never a statement about the content.
pub fn download(url: &str) -> Result<Vec<u8>, String> {
    // rustls marks its ring provider deprecated for lacking post-quantum key exchange. The
    // archive's authenticity rests on its SHA-256, not on TLS, and ring needs only a C compiler
    // per target where aws-lc-rs needs CMake as well.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        // A server reached over HTTPS is never left for plain HTTP on a redirect.
        .https_only(url.starts_with("https://"))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(TOTAL_TIMEOUT))
        .user_agent(concat!("claude-game-bar/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    let mut response = agent.get(url).call().map_err(describe)?;
    response
        .body_mut()
        .with_config()
        .limit(MAX_DOWNLOAD)
        .read_to_vec()
        .map_err(describe)
}

fn describe(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("the server answered {code}"),
        ureq::Error::BodyExceedsLimit(_) => {
            format!("the download is larger than {} MiB", MAX_DOWNLOAD >> 20)
        }
        other => format!("the download failed: {other}"),
    }
}

/// The SHA-256 of `bytes` in lowercase hex.
pub fn sha256_of(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}
