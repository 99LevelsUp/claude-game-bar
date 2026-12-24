//! The files of a release: each target's binary with its signed manifest, and the install scripts that
//! carry the binaries' hashes.
//!
//! Only the release job has the key. It is refused when it is not the one whose public half the
//! binary knows, for no installed bar would take what it signs.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use gamebar::VERSION;
use gamebar::install::verify::{
    Key, OWNER, Release, TARGETS, asset, download_url, manifest_asset, signed_text, unhex,
};
use gamebar_core::text::hex;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};

/// The variable that holds the key.
const KEY: &str = "GAMEBAR_SIGNING_KEY";

const USAGE: &str = "usage: cargo xtask release sign <tag> <binaries> <folder>
       cargo xtask release key <file>
  sign  writes a release's files into the new <folder>; <binaries> holds a folder
        claude-game-bar-<target> for each target, and GAMEBAR_SIGNING_KEY the key
  key   writes a new key into the new <file> and prints its public half";

const SCRIPTS: [(&str, &str); 2] = [
    (
        "install.ps1",
        include_str!("../../../installers/install.ps1.tmpl"),
    ),
    (
        "install.sh",
        include_str!("../../../installers/install.sh.tmpl"),
    ),
];

/// The key that `text` holds, as [`new_key`] wrote it.
fn read_key(text: &str) -> Result<Ed25519KeyPair, String> {
    let bytes = unhex(text.trim()).ok_or("the key is not in hexadecimal digits")?;
    Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| "the key cannot be read".into())
}

fn new_key() -> Result<(String, Key), String> {
    let failed = |_| "no key can be made".to_owned();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(failed)?;
    let text = hex(pkcs8.as_ref());
    let key = public(&read_key(&text)?);
    Ok((text, key))
}

fn public(key: &Ed25519KeyPair) -> Key {
    let bytes = key.public_key().as_ref();
    bytes.try_into().expect("an Ed25519 key has 32 bytes")
}

/// An install script with the version's address and hashes in it.
fn script(template: &str, releases: &[Release]) -> Result<String, String> {
    let mut text = template
        .replace("{{VERSION}}", VERSION)
        .replace("{{BASE}}", &download_url(VERSION));
    for release in releases {
        let place = format!("{{{{SHA256:{}}}}}", release.target);
        text = text.replace(&place, &release.sha256);
    }
    match text.contains("{{") {
        true => Err("a place in an install script is not filled".into()),
        false => Ok(text),
    }
}

/// Writes the release `tag` of the binaries under `from` into `to`, signed with `key`.
fn sign(
    tag: &str,
    from: &Path,
    to: &Path,
    key: &Ed25519KeyPair,
    owner: Option<&Key>,
) -> Result<(), String> {
    if tag.strip_prefix('v') != Some(VERSION) {
        return Err(format!("{tag} is not the tag of version {VERSION}"));
    }
    if owner != Some(&public(key)) {
        return Err("this is not the key whose public half the binary knows".into());
    }
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    fs::create_dir(to).map_err(|e| failed(to, e))?;
    let write = |name: &str, bytes: &[u8]| {
        let path = to.join(name);
        fs::write(&path, bytes).map_err(|e| failed(&path, e))
    };
    let mut releases = Vec::new();
    for target in TARGETS {
        let is_windows = target.contains("-windows-");
        let name = if is_windows {
            "claude-game-bar.exe"
        } else {
            "claude-game-bar"
        };
        let path = from.join(format!("claude-game-bar-{target}")).join(name);
        let binary = fs::read(&path).map_err(|e| failed(&path, e))?;
        let sha256 = hex(&Sha256::digest(&binary));
        let text = signed_text(VERSION, target, &sha256);
        let release = Release {
            version: VERSION.into(),
            target: target.into(),
            signature: hex(key.sign(text.as_bytes()).as_ref()),
            sha256,
        };
        release.check_signature(owner)?;
        write(&asset(target), &binary)?;
        write(&manifest_asset(target), release.to_json().as_bytes())?;
        releases.push(release);
    }
    for (name, template) in SCRIPTS {
        write(name, script(template, &releases)?.as_bytes())?;
    }
    Ok(())
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    match argv[..] {
        ["sign", tag, from, to] => {
            let key = std::env::var(KEY).map_err(|_| format!("{KEY} holds no key"))?;
            let key = read_key(&key)?;
            sign(tag, from.as_ref(), to.as_ref(), &key, OWNER.as_ref())?;
        }
        ["key", file] => {
            let (text, public) = new_key()?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let written = options
                .open(file)
                .and_then(|mut f| f.write_all(text.as_bytes()));
            written.map_err(|e| format!("{file}: {e}"))?;
            println!("its public half, for OWNER in crates/gamebar/src/install/verify.rs:");
            println!("{public:?}");
        }
        _ => {
            eprintln!("{USAGE}");
            return Ok(ExitCode::from(2));
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn binaries(root: &Path) -> PathBuf {
        for target in TARGETS {
            let folder = root.join(format!("from/claude-game-bar-{target}"));
            fs::create_dir_all(&folder).unwrap();
            let is_windows = target.contains("windows");
            let name = if is_windows {
                "claude-game-bar.exe"
            } else {
                "claude-game-bar"
            };
            fs::write(folder.join(name), target).unwrap();
        }
        root.join("from")
    }

    #[test]
    fn a_release_is_signed_and_its_scripts_carry_its_hashes() {
        let root = tempfile::tempdir().unwrap();
        let from = binaries(root.path());
        let to = root.path().join("to");
        let (text, owner) = new_key().unwrap();
        let key = read_key(&format!("{text}\n")).unwrap();
        sign(&format!("v{VERSION}"), &from, &to, &key, Some(&owner)).unwrap();
        let read = |name: &str| fs::read_to_string(to.join(name)).unwrap();
        let scripts = read("install.sh") + &read("install.ps1");
        for target in TARGETS {
            assert_eq!(read(&asset(target)), target);
            let release = Release::parse(read(&manifest_asset(target)).as_bytes()).unwrap();
            assert_eq!(
                (&release.version[..], &release.target[..]),
                (VERSION, target)
            );
            release.check_signature(Some(&owner)).unwrap();
            assert_eq!(release.sha256, hex(&Sha256::digest(target)));
            assert_eq!(scripts.matches(&release.sha256).count(), 1);
        }
        assert_eq!(scripts.matches(&download_url(VERSION)).count(), 2);
        assert_eq!(fs::read_dir(&to).unwrap().count(), 8);
    }

    #[test]
    fn nothing_is_signed_for_another_tag_or_with_another_key() {
        let root = tempfile::tempdir().unwrap();
        let from = binaries(root.path());
        let to = root.path().join("to");
        let (text, owner) = new_key().unwrap();
        let key = read_key(&text).unwrap();
        let (_, other) = new_key().unwrap();
        let tag = format!("v{VERSION}");
        for (tag, owner, why) in [
            ("v0.0.1", Some(&owner), "not the tag"),
            (VERSION, Some(&owner), "not the tag"),
            (&tag, Some(&other), "not the key"),
            (&tag, None, "not the key"),
        ] {
            let said = sign(tag, &from, &to, &key, owner).unwrap_err();
            assert!(said.contains(why), "{said}");
            assert!(!to.exists());
        }
    }

    #[test]
    fn a_place_that_is_not_filled_is_told_of() {
        assert!(script("{{SHA256:some-target}}", &[]).is_err());
    }
}
