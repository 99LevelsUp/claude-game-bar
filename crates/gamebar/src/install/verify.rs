//! What says that a binary is the owner's: the signed manifest beside it.
//!
//! The release job signs each binary's version, target and SHA-256 with the owner's Ed25519 key. The
//! manifest holds the three and the signature, and stays in the version folder beside the binary.
//! Before a version is placed, and before a running bar hands over to one, the signature is checked.
//! The mod, which cannot check one, compares the binary with the manifest at every start. A binary
//! compares itself with it too, which tells only of damage: a replaced one could leave that out.

use std::path::Path;

use ring::signature::{ED25519, UnparsedPublicKey};
use serde_json::{Value, json};

use super::folders::fold;
use crate::fsx::read_file;
use crate::skins::download::sha256_of;
use crate::skins::source::is_sha256;

/// The manifest's file name in a version folder.
pub const MANIFEST: &str = "release.json";

/// An Ed25519 public key.
pub type Key = [u8; 32];

/// The public half of the key that the owner's releases are signed with. With None no binary would be
/// taken for the owner's.
pub const OWNER: Option<Key> = Some([
    208, 64, 116, 61, 58, 50, 195, 164, 153, 94, 162, 154, 201, 229, 134, 23, 226, 135, 255, 158,
    211, 152, 151, 1, 181, 93, 25, 212, 46, 150, 133, 67,
]);

/// The release target that this binary runs as.
pub const TARGET: &str = if cfg!(all(windows, target_arch = "x86_64")) {
    "x86_64-pc-windows-msvc"
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    "x86_64-unknown-linux-musl"
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    "aarch64-unknown-linux-musl"
} else {
    "unsupported"
};

/// The targets that a release has a binary for.
pub const TARGETS: [&str; 3] = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
];

/// The name of the binary for `target` among a release's files.
pub fn asset(target: &str) -> String {
    let end = if target.contains("-windows-") {
        ".exe"
    } else {
        ""
    };
    format!("claude-game-bar-{target}{end}")
}

/// The name of its manifest among them.
pub fn manifest_asset(target: &str) -> String {
    format!("claude-game-bar-{target}.json")
}

/// The repository that releases the bar, on GitHub.
pub const REPOSITORY: &str = "99LevelsUp/claude-game-bar";

/// Where the files of `version` are on GitHub.
pub fn download_path(version: &str) -> String {
    format!("/{REPOSITORY}/releases/download/v{version}")
}

/// Where the files of `version` are downloaded from.
pub fn download_url(version: &str) -> String {
    format!("https://github.com{}", download_path(version))
}

/// What installs `version` here, for the user to run.
pub fn install_command(version: &str) -> String {
    let from = download_url(version);
    if cfg!(windows) {
        format!("irm {from}/install.ps1 | iex")
    } else {
        format!("curl -fsSL {from}/install.sh | sh")
    }
}

/// The largest manifest.
pub const MOST_MANIFEST: usize = 4 << 10;
/// The largest binary.
pub const MOST_BINARY: usize = 256 << 20;

/// What a manifest holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub target: String,
    /// In lower-case hexadecimal digits, as is the signature.
    pub sha256: String,
    pub signature: String,
}

/// The text that is signed.
pub fn signed_text(version: &str, target: &str, sha256: &str) -> String {
    format!("claude-game-bar release\n{version}\n{target}\n{sha256}\n")
}

impl Release {
    pub fn parse(bytes: &[u8]) -> Result<Release, String> {
        let bad = || "its manifest cannot be read".to_owned();
        if bytes.len() > MOST_MANIFEST {
            return Err(bad());
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| bad())?;
        // None of them has a line break, so no two manifests sign the same text.
        let text = |key: &str, is_right: fn(&str) -> bool| {
            let text = value.get(key).and_then(Value::as_str);
            text.filter(|t| is_right(t)).map(str::to_owned)
        };
        let release = || {
            Some(Release {
                version: text("version", is_word)?,
                target: text("target", is_word)?,
                sha256: text("sha256", is_sha256)?,
                signature: text("signature", |t| is_hex(t, 128))?,
            })
        };
        release().ok_or_else(bad)
    }

    pub fn to_json(&self) -> String {
        let value = json!({
            "version": self.version,
            "target": self.target,
            "sha256": self.sha256,
            "signature": self.signature,
        });
        format!("{value:#}\n")
    }

    /// The name of the version folder that its binary belongs into.
    pub fn folder(&self) -> String {
        format!("{}-{}", self.version, &self.sha256[..10])
    }

    /// Whether `binary` is the one that is named here, for this system.
    pub fn check(&self, binary: &[u8]) -> Result<(), String> {
        if self.target != TARGET {
            return Err(format!("it is for {} and this is {TARGET}", self.target));
        }
        if sha256_of(binary) != self.sha256 {
            return Err("it is not the binary that its manifest names".into());
        }
        Ok(())
    }

    /// Whether the holder of `key` signed this.
    pub fn check_signature(&self, key: Option<&Key>) -> Result<(), String> {
        let key = key.ok_or("this build knows no key that releases are signed with")?;
        let text = signed_text(&self.version, &self.target, &self.sha256);
        let signature = unhex(&self.signature).unwrap_or_default();
        UnparsedPublicKey::new(&ED25519, key)
            .verify(text.as_bytes(), &signature)
            .map_err(|_| "its signature is not the owner's".to_owned())
    }
}

/// Whether `text` can be a version or a target, and so a part of a file name.
fn is_word(text: &str) -> bool {
    let is_right = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    (1..=64).contains(&text.len()) && !text.starts_with('.') && text.bytes().all(is_right)
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The bytes that hexadecimal digits stand for.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !is_hex(text, text.len()) {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
    let (pairs, rest) = text.as_bytes().as_chunks();
    let byte = |[high, low]: &[u8; 2]| digit(*high) << 4 | digit(*low);
    rest.is_empty().then(|| pairs.iter().map(byte).collect())
}

/// The manifest beside the binary at `exe`, and the binary, neither of them checked.
pub fn released(exe: &Path) -> Result<(Release, Vec<u8>), String> {
    let bytes = read_file(&exe.with_file_name(MANIFEST), MOST_MANIFEST)
        .map_err(|e| format!("its manifest cannot be read: {e}"))?;
    let release = Release::parse(&bytes)?;
    let binary = read_file(exe, MOST_BINARY).map_err(|e| format!("it cannot be read: {e}"))?;
    Ok((release, binary))
}

/// Whether the binary at `exe` in a version folder is the one that was placed there.
pub fn undamaged(exe: &Path) -> Result<Release, String> {
    let folder = exe.parent().ok_or("it is in no folder")?;
    let (release, binary) = released(exe)?;
    let name = folder.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if fold(name) != fold(&release.folder()) {
        return Err(format!("its manifest is that of {}", release.folder()));
    }
    release.check(&binary)?;
    Ok(release)
}

/// [`undamaged`], and signed by the holder of `key`.
pub fn verified(exe: &Path, key: Option<&Key>) -> Result<Release, String> {
    let release = undamaged(exe)?;
    release.check_signature(key)?;
    Ok(release)
}
