//! Fetching a pinned package's tarball from the npm registry and checking it against its pin.
//!
//! The download goes over HTTPS through rustls with the ring provider and the bundled webpki roots:
//! no OpenSSL, no system TLS library, no node or npm. Its size is capped and it has timeouts. The
//! body is taken as the registry sends it (no transfer decoding), so the bytes hashed are the
//! tarball's bytes.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha512};

use super::{Pin, SHA512_PREFIX};

/// The registry a tarball is fetched from unless a caller names another.
pub const NPM_REGISTRY: &str = "https://registry.npmjs.org";
/// The largest tarball fetched.
pub const MAX_DOWNLOAD: u64 = 50 * 1024 * 1024;
/// The time to connect, TLS handshake included.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The time for the whole download, as 3.x's npm install timeout.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// The tarball URL of `pin` in the registry at `registry` (no trailing slash needed):
/// `<registry>/@claude-game-bar/<game>/-/<game>-<version>.tgz`.
pub fn tarball_url(registry: &str, pin: &Pin) -> String {
    format!(
        "{}/{}/-/{}-{}.tgz",
        registry.trim_end_matches('/'),
        pin.package,
        pin.game,
        pin.version
    )
}

/// Downloads `url` whole. The error names what went wrong (the network, TLS, the registry's
/// answer, the size); it is always a fetch failure, never a statement about the content.
pub fn download(url: &str) -> Result<Vec<u8>, String> {
    // rustls marks its ring provider deprecated for lacking post-quantum key exchange. The
    // tarball's authenticity rests on its sha512 pin, not on TLS, and ring needs only a C compiler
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
        // A registry reached over HTTPS is never left for plain HTTP on a redirect.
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
        ureq::Error::StatusCode(code) => format!("the registry answered {code}"),
        ureq::Error::BodyExceedsLimit(_) => {
            format!("the download is larger than {} MiB", MAX_DOWNLOAD >> 20)
        }
        other => format!("the download failed: {other}"),
    }
}

/// Does `bytes` hash to `integrity` (`sha512-<base64>`)?
pub fn matches_integrity(bytes: &[u8], integrity: &str) -> bool {
    let Some(want) = integrity
        .strip_prefix(SHA512_PREFIX)
        .and_then(|b64| STANDARD.decode(b64).ok())
    else {
        return false;
    };
    Sha512::digest(bytes).as_slice() == want.as_slice()
}

/// The npm integrity of `bytes`, `sha512-<base64>`.
pub fn integrity_of(bytes: &[u8]) -> String {
    format!("{SHA512_PREFIX}{}", STANDARD.encode(Sha512::digest(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tarball_url_is_npms() {
        let pin = Pin::new(
            "doom",
            "@claude-game-bar/doom",
            "1.0.0",
            &integrity_of(b"x"),
        )
        .unwrap();
        assert_eq!(
            tarball_url(NPM_REGISTRY, &pin),
            "https://registry.npmjs.org/@claude-game-bar/doom/-/doom-1.0.0.tgz"
        );
        assert_eq!(
            tarball_url("http://127.0.0.1:9/", &pin),
            "http://127.0.0.1:9/@claude-game-bar/doom/-/doom-1.0.0.tgz"
        );
    }

    #[test]
    fn integrity_is_the_whole_files_sha512() {
        let sum = integrity_of(b"abc");
        assert!(matches_integrity(b"abc", &sum));
        assert!(!matches_integrity(b"abd", &sum));
        assert!(!matches_integrity(b"abc", "sha512-not base64"));
        assert!(!matches_integrity(
            b"abc",
            "sha1-qZk+NkcGgWq6PiVxeFDCbJzQ2J0="
        ));
        // The well-known digest of "abc".
        assert!(
            sum.starts_with("sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj")
        );
    }
}
