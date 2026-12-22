//! The package store: how a package that is not on this machine is downloaded, checked and kept.
//! Nothing calls it yet; skins from added sources will.
//!
//! A [`Package`] names its archive's address and the SHA-256 the archive must have. The whole
//! archive is downloaded over HTTPS ([`fetch`]) and must hash to that before anything is
//! decompressed. It is unpacked into a temporary folder inside the store ([`unpack`]) that takes
//! only plain files and folders, then renamed to `<name>@<version>` under the store's lock, never
//! over one that exists ([`store`]).

pub mod fetch;
mod lock;
pub mod store;
pub mod unpack;

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use lock::{write_atomic, write_atomic_bytes};
pub(crate) use store::read_json;
pub use store::{Failure, FailureKind, Install, Retry, Store};

/// One version of a package, as the store takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    url: String,
    sha256: String,
    /// The store folder's name, `<name>@<version>`.
    key: String,
}

impl Package {
    /// The package `name` at `version`, its archive at `url` with the SHA-256 `sha256` (64
    /// lowercase hex digits). `None` when the name or the version could not name a folder of the
    /// store, or the digest is not a SHA-256: a package without one is never installed.
    pub fn new(name: &str, version: &str, url: &str, sha256: &str) -> Option<Package> {
        let digest = sha256.len() == 64
            && sha256
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        (is_name(name) && is_version(version) && digest).then(|| Package {
            url: url.to_owned(),
            sha256: sha256.to_owned(),
            key: format!("{name}@{version}"),
        })
    }

    /// The store folder's name, `<name>@<version>`.
    pub fn key(&self) -> &str {
        &self.key
    }
}

/// The time now in milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// `^[A-Za-z0-9][A-Za-z0-9_-]*$`
fn is_name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// `^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$`
fn is_version(s: &str) -> bool {
    let idents = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
    };
    let (rest, build) = s.split_once('+').map_or((s, None), |(r, b)| (r, Some(b)));
    let (core, pre) = rest
        .split_once('-')
        .map_or((rest, None), |(c, p)| (c, Some(p)));
    core.split('.').count() == 3
        && core
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        && pre.is_none_or(idents)
        && build.is_none_or(idents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_needs_a_plain_name_a_version_and_a_sha256() {
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(fetch::sha256_of(b"abc"), sha);
        let new = |name, version, sha| Package::new(name, version, "https://example.com/x", sha);
        assert_eq!(new("doom", "1.0.0", sha).unwrap().key(), "doom@1.0.0");
        assert!(new("a_b-c", "1.2.3-rc.1+b.5", sha).is_some());
        // A name or a version that could leave the store.
        for name in ["", "../x", "-x", "a/b", "a.b", "a@b"] {
            assert!(new(name, "1.0.0", sha).is_none(), "{name}");
        }
        for v in [
            "",
            "1.0",
            "1.0.0.0",
            "v1.0.0",
            "1.0.0-",
            "1.0.0+",
            "1.0.0-a/../x",
        ] {
            assert!(new("doom", v, sha).is_none(), "{v}");
        }
        // No digest, another one, or one that is not lowercase hex.
        let upper = sha.to_uppercase();
        for digest in ["", "sha512-abc=", &sha[1..], &upper] {
            assert!(new("doom", "1.0.0", digest).is_none(), "{digest}");
        }
    }
}
