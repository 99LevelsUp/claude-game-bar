//! Releases signed with a key of the tests' own.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use gamebar::bar::version::binary_name;
use gamebar::identity::{BIN_DIR, Placed};
use gamebar::install::verify::{Key, MANIFEST, Release, TARGET, signed_text};
use gamebar::install::{InstallLock, ensure_owner_only};
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};

const SEED: u8 = 7;

fn pair(seed: u8) -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
}

/// The key that [`release`] signs with.
pub fn key() -> Key {
    pair(SEED).public_key().as_ref().try_into().unwrap()
}

/// `binary` as version `version` for `target`, signed with the key of `seed`.
pub fn signed(version: &str, target: &str, binary: &[u8], seed: u8) -> Release {
    let hex = |bytes: &[u8]| gamebar_core::text::hex(bytes);
    let sha256 = hex(&Sha256::digest(binary));
    let text = signed_text(version, target, &sha256);
    Release {
        version: version.into(),
        target: target.into(),
        signature: hex(pair(seed).sign(text.as_bytes()).as_ref()),
        sha256,
    }
}

pub fn release(version: &str, binary: &[u8]) -> Release {
    signed(version, TARGET, binary, SEED)
}

/// An owner-only install under `root` without any version.
pub fn empty_install(root: &Path) -> PathBuf {
    let dir = root.join("install");
    ensure_owner_only(&dir).unwrap();
    ensure_owner_only(&dir.join(BIN_DIR)).unwrap();
    dir
}

/// Puts a signed version into the install at `dir` by hand; returns its binary.
pub fn add(dir: &Path, version: &str, binary: &[u8]) -> PathBuf {
    let release = release(version, binary);
    let folder = dir.join(BIN_DIR).join(release.folder());
    ensure_owner_only(&folder).unwrap();
    fs::write(folder.join(MANIFEST), release.to_json()).unwrap();
    let exe = folder.join(binary_name());
    fs::write(&exe, binary).unwrap();
    exe
}

pub fn lock(dir: &Path) -> InstallLock {
    InstallLock::acquire(dir, std::time::Duration::from_secs(5)).unwrap()
}

pub fn placed(dir: &Path) -> Placed {
    Placed {
        install_dir: dir.into(),
        folder: "4.0.0-0123456789".into(),
    }
}

/// Starts a program that this process has just written. Another test's child may hold the file open
/// for writing until it runs its own program, and Linux starts no such file.
#[allow(dead_code)]
pub fn start<T>(mut start: impl FnMut() -> std::io::Result<T>) -> T {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match start() {
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && std::time::Instant::now() < end =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            started => return started.unwrap(),
        }
    }
}
