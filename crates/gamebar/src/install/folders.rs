//! Version folders: named for the binary they hold, created owner-only, never overwritten.
//!
//! A folder is named `<version>-<10 hex digits of SHA-256 over the binary>`, so a rebuilt binary
//! of the same version gets a folder of its own.

use sha2::{Digest, Sha256};

/// The folder name for `binary` of `version`.
pub fn folder_name(version: &str, binary: &[u8]) -> String {
    let mut hash = gamebar_core::js::hex_lower(&Sha256::digest(binary));
    hash.truncate(10);
    format!("{version}-{hash}")
}

/// The version of a folder named by [`folder_name`]; None for any other name.
pub fn version_of(folder: &str) -> Option<&str> {
    let (version, hash) = folder.rsplit_once('-')?;
    let hex = hash.len() == 10
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b.to_ascii_lowercase()));
    (hex && !version.is_empty()).then_some(version)
}

/// One spelling of a folder name for comparing: Windows file names ignore case.
pub fn fold(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}
