//! Fetching files over HTTPS.
//!
//! It goes through rustls with the ring provider and the bundled webpki roots: no OpenSSL, no
//! system TLS library. Every download has a cap on its size, timeouts, and at most [`REDIRECTS`]
//! redirects, none of which leaves HTTPS. The body is taken as the server sends it (no transfer
//! decoding), so the bytes hashed are the archive's bytes. A request says nothing about the user.

use std::sync::Arc;
use std::time::Duration;

use gamebar_core::text::hex;
use sha2::{Digest, Sha256};

/// The largest package.
pub const PACKAGE: u64 = 50 * 1024 * 1024;
/// The time to connect, TLS handshake included.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The time for the whole download.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const REDIRECTS: u32 = 5;

/// The one server that files are fetched from.
#[derive(Clone, Debug)]
pub struct Server {
    base: String,
}

impl Server {
    pub fn github() -> Server {
        Server::at("https://github.com")
    }

    /// Another server, for tests: only one that is not reached over HTTPS itself may redirect
    /// without it. Nothing that a user or a source writes comes here.
    pub fn at(base: impl Into<String>) -> Server {
        Server { base: base.into() }
    }

    /// Downloads the file at `path`, which starts with a slash, of at most `most` bytes. The error
    /// says what went wrong.
    pub fn get(&self, path: &str, most: u64) -> Result<Vec<u8>, String> {
        self.get_within(path, most, TOTAL_TIMEOUT)
    }

    /// The same for a file that is not worth waiting longer for than `time`.
    pub fn get_within(&self, path: &str, most: u64, time: Duration) -> Result<Vec<u8>, String> {
        let describe = |e| match e {
            ureq::Error::StatusCode(code) => format!("the server answered {code}"),
            ureq::Error::BodyExceedsLimit(_) => {
                format!("the download is larger than {} MiB", most >> 20)
            }
            other => format!("the download failed: {other}"),
        };
        let url = format!("{}{path}", self.base);
        let mut response = self.agent(time).get(url).call().map_err(describe)?;
        response
            .body_mut()
            .with_config()
            .limit(most)
            .read_to_vec()
            .map_err(describe)
    }

    fn agent(&self, time: Duration) -> ureq::Agent {
        // rustls marks its ring provider deprecated for lacking post-quantum key exchange. A
        // package's authenticity rests on its SHA-256, not on TLS, and ring needs only a C compiler
        // per target where aws-lc-rs needs CMake as well.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::WebPki)
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(self.base.starts_with("https://"))
            .max_redirects(REDIRECTS)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(time))
            .user_agent(concat!("claude-game-bar/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent()
    }
}

/// The SHA-256 of `bytes` in lowercase hex.
pub fn sha256_of(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_leaves_https() {
        let agent = Server::github().agent(TOTAL_TIMEOUT);
        // The library looks at the address of every redirect as at the first one.
        assert!(agent.config().https_only());
        assert_eq!(agent.config().max_redirects(), REDIRECTS);
        let why = agent.get("http://127.0.0.1:9/").call();
        assert!(matches!(why, Err(ureq::Error::RequireHttpsOnly(_))));
    }
}
