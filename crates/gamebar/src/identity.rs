//! Which install a binary belongs to, worked out from where the binary itself sits.
//!
//! An install keeps its versions in `<user dir>/installs/<install id>/bin/<version folder>/`.
//! A binary running from such a folder takes the install id from that path, so every version of
//! one install shares one id and one install directory without a lookup, whatever environment
//! the bar process was started with. A binary running from anywhere
//! else (a checkout's build, the copy inside an npm package before it is installed) takes the id
//! of its own folder.
//!
//! The id is the root hash: the first 10 hexadecimal digits of SHA-1 over the absolute path,
//! with forward slashes and in lower case, so one root always has the same id.

use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

/// The length of an install id in hexadecimal digits.
pub const ID_LEN: usize = 10;

/// The folder under the user directory that holds one directory per install.
pub const INSTALLS_DIR: &str = "installs";

/// The folder inside an install directory that holds its version folders.
pub const BIN_DIR: &str = "bin";

/// Where a binary sits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The install id: 10 lowercase hexadecimal digits.
    pub id: String,
    /// The version folder the binary runs from, with the install directory around it; None for
    /// a binary outside any install directory.
    pub placed: Option<Placed>,
}

/// A binary inside an install directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    /// `<user dir>/installs/<install id>`.
    pub install_dir: PathBuf,
    /// The version folder's name, such as `4.0.0-0123456789`.
    pub folder: String,
}

/// The install id of `root`: its root hash.
pub fn install_id(root: &Path) -> String {
    let digest = Sha1::digest(normalize(root).as_bytes());
    let mut hex = gamebar_core::text::hex(&digest);
    hex.truncate(ID_LEN);
    hex
}

/// One spelling per path: absolute, without Windows' verbatim prefix, forward slashes, lower
/// case, no trailing separator (a drive or file-system root keeps its own).
fn normalize(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy();
    let raw = strip_verbatim(&raw);
    let mut s = raw.replace('\\', "/").to_lowercase();
    while s.len() > 1 && s.ends_with('/') && !s.ends_with(":/") {
        s.pop();
    }
    s
}

/// `\\?\C:\x` reads as `C:\x`, `\\?\UNC\host\share` as `\\host\share`.
fn strip_verbatim(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.to_string()
    }
}

/// Whether `s` is a well-formed install id.
pub fn is_install_id(s: &str) -> bool {
    s.len() == ID_LEN
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The identity of the binary at `exe`.
pub fn of_exe(exe: &Path) -> Identity {
    let exe = PathBuf::from(strip_verbatim(&exe.to_string_lossy()));
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    match placed_in(&dir) {
        Some((id, placed)) => Identity {
            id,
            placed: Some(placed),
        },
        None => Identity {
            id: install_id(&dir),
            placed: None,
        },
    }
}

fn placed_in(dir: &Path) -> Option<(String, Placed)> {
    let folder = dir.file_name()?.to_str()?.to_string();
    let bin = dir.parent()?;
    let install_dir = bin.parent()?;
    let installs = install_dir.parent()?;
    let named = |p: &Path, name: &str| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    };
    if !named(bin, BIN_DIR) || !named(installs, INSTALLS_DIR) {
        return None;
    }
    let id = install_dir.file_name()?.to_str()?.to_ascii_lowercase();
    if !is_install_id(&id) {
        return None;
    }
    Some((
        id,
        Placed {
            install_dir: install_dir.to_path_buf(),
            folder,
        },
    ))
}

/// The identity of the running binary. `GAMEBAR_INSTALL_ID` replaces the id when it is a
/// well-formed install id, so tests can give each case an install of its own.
pub fn current() -> Identity {
    let mut me = of_exe(&current_exe());
    if let Some(id) = crate::env::env_nonempty("GAMEBAR_INSTALL_ID") {
        let id = id.to_ascii_lowercase();
        if is_install_id(&id) {
            me.id = id;
        }
    }
    me
}

/// Where the running binary really is: one that is reached through a link in a version folder was not
/// placed there.
pub fn current_exe() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.canonicalize().unwrap_or(exe)
}

/// The install directory for `id` under `user_dir`.
pub fn install_dir(user_dir: &Path, id: &str) -> PathBuf {
    user_dir.join(INSTALLS_DIR).join(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The root hash of a fixed root, pinned.
    #[cfg(windows)]
    #[test]
    fn the_id_is_the_root_hash_of_3x() {
        assert_eq!(install_id(Path::new(r"C:\Users\A\pkg")), "bed04b9186");
    }

    #[cfg(unix)]
    #[test]
    fn the_id_is_the_root_hash_of_3x() {
        assert_eq!(install_id(Path::new("/home/A/pkg/")), "078ab5516b");
    }

    #[cfg(windows)]
    #[test]
    fn spellings_of_one_path_share_an_id() {
        let a = install_id(Path::new(r"C:\Users\A\pkg"));
        assert_eq!(a, install_id(Path::new("c:/users/a/pkg/")));
        assert_eq!(a, install_id(Path::new(r"\\?\C:\Users\A\pkg")));
    }

    #[test]
    fn only_ten_lowercase_hex_digits_are_an_id() {
        assert!(is_install_id("0123456789"));
        assert!(is_install_id("abcdef0123"));
        assert!(!is_install_id("ABCDEF0123"));
        assert!(!is_install_id("012345678"));
        assert!(!is_install_id("0123456789a"));
        assert!(!is_install_id("../../etc0"));
    }
}
