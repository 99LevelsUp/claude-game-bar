//! The skins of this repository as packages, for the release that other bars download them from.
//!
//! A version that the index has already is never packed again: what was once published under a
//! version stays what it was. So a skin is published by raising the version in its manifest. Its
//! preview lies beside the package ([`gamebar::skins::preview`]). A version that was published without
//! one gets it later, while the files are still those of its package.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use flate2::Compression;
use flate2::write::GzEncoder;
use gamebar::bar::show::MINIMAL;
use gamebar::skins::download::{PACKAGE, sha256_of};
use gamebar::skins::folder;
use gamebar::skins::source::{
    INDEX_FILE, Offer, SCHEMA, Source, offers, package_file, preview_file,
};
use gamebar::skins::unpack::{measure, unpack};
use serde_json::{Value, json};
use tar::{Builder, EntryType, Header};

use crate::frames::Skin;
use crate::golden::repository;
use crate::preview;

const USAGE: &str = "usage: cargo xtask skins <index> <folder>
  packs into <folder> each skin whose version <index>, a skins.json, does not have, and writes
  there the previews and the new index; without a file <index> there was none before";

/// Every file under `dir`, as its path from there with `/`, in the order of the paths.
fn files(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let failed = |e| format!("{}: {e}", dir.display());
    let mut all = Vec::new();
    for entry in fs::read_dir(dir).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let path = entry.path();
        let name = entry.file_name().into_string();
        let name = name.map_err(|_| format!("{}: its name is no text", path.display()))?;
        let kind = entry.file_type().map_err(failed)?;
        if kind.is_dir() {
            let inner = files(&path)?.into_iter();
            all.extend(inner.map(|(inner, path)| (format!("{name}/{inner}"), path)));
        } else if kind.is_file() {
            all.push((name, path));
        } else {
            return Err(format!("{} is no plain file", path.display()));
        }
    }
    all.sort();
    Ok(all)
}

/// `path` in capitals, letter by letter as Windows compares names: one whose capital would be more
/// than one letter stays as it is.
fn capitals(path: &str) -> String {
    let capital = |c: char| {
        let mut all = c.to_uppercase();
        all.next().filter(|_| all.next().is_none()).unwrap_or(c)
    };
    path.chars().map(capital).collect()
}

/// Two of `names`, which are paths, that are one and the same where the case of letters does not
/// count, as on Windows. A folder counts as a path too.
fn alike(names: &[String]) -> Option<(&str, &str)> {
    let mut seen = BTreeMap::new();
    for name in names {
        let ends = name.match_indices('/').map(|(at, _)| at);
        for path in ends.chain([name.len()]).map(|end| &name[..end]) {
            let other = *seen.entry(capitals(path)).or_insert(path);
            if other != path {
                return Some((other, path));
            }
        }
    }
    None
}

/// Takes no more than a package may have.
struct Package(Vec<u8>);

impl Write for Package {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if (self.0.len() + bytes.len()) as u64 > PACKAGE {
            let why = format!("its package is over {} MiB", PACKAGE >> 20);
            return Err(io::Error::other(why));
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The folder `dir` as a package. The same files always give the same bytes.
fn pack(dir: &Path) -> Result<Vec<u8>, String> {
    let mut tar = Builder::new(GzEncoder::new(Package(Vec::new()), Compression::best()));
    let files = files(dir)?;
    let names: Vec<String> = files.iter().map(|(name, _)| name.clone()).collect();
    if let Some((one, other)) = alike(&names) {
        return Err(format!("{one} and {other} are one file on Windows"));
    }
    for (name, path) in files {
        let failed = |e| format!("{}: {e}", path.display());
        let file = fs::File::open(&path).map_err(failed)?;
        let size = file.metadata().map_err(failed)?.len();
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_mode(0o644);
        header.set_size(size);
        let name = format!("package/{name}");
        tar.append_data(&mut header, name, file.take(size))
            .map_err(failed)?;
    }
    let gz = tar.into_inner().map_err(|e| e.to_string())?;
    let package = gz.finish().map_err(|e| e.to_string())?;
    Ok(package.0)
}

/// Refuses the package `bytes` of the skin `name` when a bar would. It is unpacked into the new
/// folder `at`, which is gone afterwards.
fn check(bytes: &[u8], name: &str, at: &Path) -> Result<(), String> {
    fs::create_dir(at).map_err(|e| format!("{}: {e}", at.display()))?;
    let checked = measure(bytes).and_then(|size| {
        unpack(bytes, at, size)?;
        folder::refuse_marker(at)?;
        folder::load(name, at.into(), None).map(|_| ())
    });
    fs::remove_dir_all(at).map_err(|e| format!("{}: {e}", at.display()))?;
    checked
}

/// Packs the skins in `skins` that `index` lacks into `out`, with their previews. Returns the names of
/// the new files, but for the index.
fn publish(skins: &Path, index: Option<&[u8]>, out: &Path) -> Result<Vec<String>, String> {
    let source = Source::parse("this/repository").expect("it is one");
    let empty = json!({ "schema": SCHEMA, "skins": [] });
    let (old, mut index): (_, Value) = match index {
        Some(bytes) => {
            let old = offers(&source, bytes).map_err(|why| format!("the index: {why}"))?;
            let index = serde_json::from_slice(bytes);
            (old, index.map_err(|e| e.to_string())?)
        }
        None => (Vec::new(), empty),
    };
    let failed = |e| format!("{}: {e}", out.display());
    fs::create_dir_all(out).map_err(failed)?;
    let mut names = Vec::new();
    let dirs = fs::read_dir(skins).map_err(|e| format!("{}: {e}", skins.display()))?;
    let mut dirs: Vec<PathBuf> = dirs.flatten().map(|entry| entry.path()).collect();
    dirs.sort();
    for dir in dirs {
        // It opens only what a bar would draw.
        let skin = Skin::open(&dir)?;
        if skin.name == MINIMAL {
            continue; // a part of the program
        }
        skin.load().map_err(|e| format!("{}: {e}", skin.name))?;
        let version = &skin.manifest.version;
        let is_it = |o: &Offer| o.name == skin.name && o.version == *version;
        let at = old.iter().position(is_it);
        if at.is_some_and(|at| old[at].preview.is_some()) {
            continue;
        }
        let bytes = pack(&dir)?;
        let sha256 = sha256_of(&bytes);
        if at.is_some_and(|at| old[at].sha256 != sha256) {
            continue; // the files are another version's by now
        }
        let preview = preview::file(&skin)?;
        let preview_name = preview_file(&skin.name, version);
        let preview_sha256 = sha256_of(preview.as_bytes());
        let all = index["skins"].as_array_mut().ok_or("the index: no list")?;
        if let Some(at) = at {
            all[at]["preview"] = json!(preview_sha256);
            fs::write(out.join(&preview_name), preview).map_err(failed)?;
            names.push(preview_name);
            continue;
        }
        check(&bytes, &skin.name, &out.join("checked"))
            .map_err(|why| format!("{}: {why}", skin.name))?;
        let name = package_file(&skin.name, version);
        fs::write(out.join(&name), &bytes).map_err(failed)?;
        fs::write(out.join(&preview_name), preview).map_err(failed)?;
        let entry = json!({
            "name": skin.name,
            "version": version.to_string(),
            "contract": skin.manifest.contract,
            "sha256": sha256,
            "preview": preview_sha256,
        });
        all.push(entry);
        names.extend([name, preview_name]);
    }
    let text = format!("{index:#}\n");
    offers(&source, text.as_bytes()).map_err(|why| format!("the new index: {why}"))?;
    fs::write(out.join(INDEX_FILE), text).map_err(failed)?;
    Ok(names)
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let [index, out] = argv else {
        return Err(USAGE.into());
    };
    let index = match fs::read(index) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{index}: {e}")),
    };
    let skins = repository().join("skins");
    for name in publish(&skins, index.as_deref(), Path::new(out))? {
        println!("{name}");
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "surfaces.under = function() return text { value = 'hi' } end";

    fn skin(skins: &Path, version: &str) {
        let dir = skins.join("mine");
        fs::create_dir_all(dir.join("img")).unwrap();
        fs::write(dir.join("skin.luau"), SCRIPT).unwrap();
        fs::write(dir.join("img/a.png"), b"\0PNG").unwrap();
        let manifest =
            format!("name = 'mine'\nversion = '{version}'\ndescription = ''\ncontract = 1\n");
        fs::write(dir.join("manifest.toml"), manifest).unwrap();
    }

    #[test]
    fn a_new_version_is_packed_and_an_old_one_stays_as_it_was() {
        let tmp = tempfile::tempdir().unwrap();
        let (skins, out) = (tmp.path().join("skins"), tmp.path().join("out"));
        skin(&skins, "1.0.0");
        let files = ["mine-1.0.0.tar.gz", "mine-1.0.0.preview.json"];
        assert_eq!(publish(&skins, None, &out).unwrap(), files);
        let first = fs::read(out.join("skins.json")).unwrap();
        let bytes = fs::read(out.join("mine-1.0.0.tar.gz")).unwrap();
        let source = Source::parse("a/b").unwrap();
        let offer = offers(&source, &first).unwrap().remove(0);
        assert_eq!(offer.sha256, sha256_of(&bytes));
        assert_eq!(
            offer.path(),
            "/a/b/releases/download/skins/mine-1.0.0.tar.gz"
        );
        assert_eq!(pack(&skins.join("mine")).unwrap(), bytes, "packed again");

        // It is what a bar unpacks and draws.
        let there = tmp.path().join("mine");
        fs::create_dir(&there).unwrap();
        unpack(&bytes, &there, measure(&bytes).unwrap()).unwrap();
        assert_eq!(fs::read(there.join("img/a.png")).unwrap(), b"\0PNG");
        folder::load("mine", there, None).unwrap();

        // Without a new version nothing is published, whatever is in the folder.
        fs::write(skins.join("mine/more.txt"), "x").unwrap();
        assert!(publish(&skins, Some(&first), &out).unwrap().is_empty());
        assert_eq!(fs::read(out.join("skins.json")).unwrap(), first);
        skin(&skins, "1.1.0");
        let names = publish(&skins, Some(&first), &out).unwrap();
        assert_eq!(names, ["mine-1.1.0.tar.gz", "mine-1.1.0.preview.json"]);
        let both = fs::read(out.join("skins.json")).unwrap();
        let both = offers(&source, &both).unwrap();
        assert_eq!(both[0], offer);
        assert_eq!(both[1].version.to_string(), "1.1.0");
    }

    #[test]
    fn a_version_without_a_preview_gets_one_while_its_files_are_the_same() {
        let tmp = tempfile::tempdir().unwrap();
        let (skins, out) = (tmp.path().join("skins"), tmp.path().join("out"));
        skin(&skins, "1.0.0");
        publish(&skins, None, &out).unwrap();
        let index = fs::read(out.join("skins.json")).unwrap();
        let mut without: Value = serde_json::from_slice(&index).unwrap();
        let entry = without["skins"][0].as_object_mut().unwrap();
        let sha256 = entry.remove("preview").unwrap();
        let without = without.to_string();
        let names = publish(&skins, Some(without.as_bytes()), &out).unwrap();
        assert_eq!(names, ["mine-1.0.0.preview.json"]);
        assert_eq!(fs::read(out.join("skins.json")).unwrap(), index);
        let preview = fs::read(out.join(&names[0])).unwrap();
        assert_eq!(json!(sha256_of(&preview)), sha256);

        fs::write(skins.join("mine/more.txt"), "x").unwrap();
        let names = publish(&skins, Some(without.as_bytes()), &out).unwrap();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn what_no_bar_would_draw_is_not_published() {
        let tmp = tempfile::tempdir().unwrap();
        let (skins, out) = (tmp.path().join("skins"), tmp.path().join("out"));
        skin(&skins, "1.0.0");
        assert!(publish(&skins, Some(b"[]"), &out).is_err());
        fs::write(skins.join("mine/skin.luau"), "surfaces.under = ").unwrap();
        let why = publish(&skins, None, &out).unwrap_err();
        assert!(why.starts_with("mine: skin.luau:1"), "{why}");
        // What a bar draws from a folder and refuses as a package.
        skin(&skins, "1.0.0");
        fs::write(skins.join("mine/Skin-Marker.JSON"), "{}").unwrap();
        let why = publish(&skins, None, &out).unwrap_err();
        assert_eq!(why, "mine: it holds a skin-marker.json");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    }

    #[test]
    fn names_that_are_one_on_windows_are_found() {
        let alike = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| (*n).into()).collect();
            super::alike(&names).is_some()
        };
        assert!(alike(&["img/CPU.png", "img/cpu.png"]));
        assert!(alike(&["Img/a", "img/b"]));
        assert!(alike(&["A/x", "a"]));
        assert!(alike(&["\u{c9}", "\u{e9}"]));
        // The two small forms of the Greek sigma.
        assert!(alike(&["\u{3c3}.png", "\u{3c2}.png"]));
        assert!(!alike(&["stra\u{df}e.png", "strasse.png"]));
        assert!(!alike(&["\u{df}.png", "s.png"]));
        assert!(!alike(&["img/a", "img/b", "imga", "a/img/a"]));
    }

    #[test]
    fn a_package_grows_no_larger_than_a_bar_takes() {
        let mut package = Package(vec![0; PACKAGE as usize - 1]);
        package.write_all(b"1").unwrap();
        let why = package.write_all(b"2").unwrap_err().to_string();
        assert_eq!(why, "its package is over 50 MiB");
    }

    #[test]
    fn the_skins_of_this_repository_can_be_published() {
        let tmp = tempfile::tempdir().unwrap();
        let names = publish(&repository().join("skins"), None, tmp.path()).unwrap();
        assert!(names.iter().any(|n| n.starts_with("test-")), "{names:?}");
        let minimal = format!("{MINIMAL}-");
        assert!(!names.iter().any(|n| n.starts_with(&minimal)), "{names:?}");
    }
}
