//! The skins folder: what is in it, and which folder a name means.
//!
//! `skins/<name>/` is the user's own skin and `skins/<name>@<version>/` a downloaded one. The bar
//! writes and removes only downloaded ones, which it knows by their name together with the marker it
//! put there; it never touches any other folder. An own skin stands before a downloaded one of the
//! same name, also when it does not load, so that nobody wonders which of them is drawn.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use gamebar_core::lua::{ENTRY, VARS_SIZE};
use gamebar_core::skin_manifest::{LONGEST, Manifest, is_name, version_of};
use semver::Version;
use serde_json::{Value, json};

use super::source::{Source, is_sha256};
use crate::files::write_atomic;
use crate::fsx::{is_link, read_file, real_dir};

pub const MANIFEST: &str = "manifest.toml";
/// The file by which the bar knows a folder it made.
pub const MARKER: &str = "skin-marker.json";
/// The largest marker that is read.
const MARKER_SIZE: usize = 4096;

/// Where a downloaded skin is from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub source: String,
    pub package: String,
    pub version: String,
    /// The digest that its archive had.
    pub sha256: String,
}

/// Refuses a package in `folder` that brings a marker, however that is written.
pub fn refuse_marker(folder: &Path) -> Result<(), String> {
    let entries = fs::read_dir(folder).map_err(|e| e.to_string())?;
    let mut names = entries.flatten().map(|entry| entry.file_name());
    match names.any(|name| name.to_string_lossy().eq_ignore_ascii_case(MARKER)) {
        true => Err(format!("it holds a {MARKER}")),
        false => Ok(()),
    }
}

impl Marker {
    /// The marker in `folder`, when it is one that the bar could have written.
    pub(crate) fn read(folder: &Path) -> Option<Marker> {
        let path = folder.join(MARKER);
        if is_link(&fs::symlink_metadata(&path).ok()?) {
            return None;
        }
        let bytes = read_file(&path, MARKER_SIZE).ok()?;
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        let text = |key: &str| Some(value.get(key)?.as_str()?.to_owned());
        let is_source = |s: &String| Source::parse(s).is_some_and(|source| source.as_str() == s);
        Some(Marker {
            source: text("source").filter(is_source)?,
            package: text("package")?,
            version: text("version")?,
            sha256: text("sha256").filter(|s| is_sha256(s))?,
        })
    }

    pub(super) fn write(&self, folder: &Path) -> io::Result<()> {
        let value = json!({
            "source": self.source,
            "package": self.package,
            "version": self.version,
            "sha256": self.sha256,
        });
        write_atomic(&folder.join(MARKER), &format!("{value:#}\n"))
    }
}

/// A folder that the bar made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Downloaded {
    pub name: String,
    pub version: Version,
    pub path: PathBuf,
    pub marker: Marker,
}

impl Downloaded {
    /// The folder `entry` of the skins folder, when the bar made it.
    fn of(skins: &Path, entry: &str) -> Option<Downloaded> {
        let (name, text) = entry.split_once('@')?;
        let version = version_of(text).filter(|_| is_name(name))?;
        let path = skins.join(entry);
        // A link may lead to a folder that is somebody else's.
        real_dir(&path).ok()??;
        let marker = Marker::read(&path)?;
        (marker.package == name && marker.version == text).then(|| Downloaded {
            name: name.into(),
            version,
            path,
            marker,
        })
    }

    /// The one of `sources` that it is from.
    pub fn source_in<'a>(&self, sources: &'a [Source]) -> Option<&'a Source> {
        sources.iter().find(|s| s.as_str() == self.marker.source)
    }
}

/// A skin that can be drawn.
#[derive(Clone, Debug)]
pub struct SkinFolder {
    pub path: PathBuf,
    pub manifest: Manifest,
    /// None for the user's own skin.
    pub marker: Option<Marker>,
}

impl SkinFolder {
    /// Whether it is the skin `name` that was downloaded from `source`.
    pub fn is_from(&self, name: &str, source: &str) -> bool {
        let from = self.marker.as_ref().map(|marker| marker.source.as_str());
        self.manifest.name == name && from == Some(source)
    }
}

pub fn skins_dir(user_dir: &Path) -> PathBuf {
    user_dir.join("skins")
}

/// The names in the skins folder.
fn entries(skins: &Path) -> Vec<String> {
    let entries = fs::read_dir(skins).into_iter().flatten();
    let names = entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    names.collect()
}

/// Whether the user has an own skin `name`, which stands before a downloaded one.
pub fn is_own(user_dir: &Path, name: &str) -> bool {
    is_name(name) && skins_dir(user_dir).join(name).is_dir()
}

/// The folders that the bar made, the newest version of a skin first.
pub fn downloaded(user_dir: &Path) -> Vec<Downloaded> {
    downloaded_of(user_dir, |_| true)
}

/// The newest downloaded version of the skin `name`.
pub fn downloaded_as(user_dir: &Path, name: &str) -> Option<Downloaded> {
    downloaded_of(user_dir, |n| n == name).into_iter().next()
}

/// The same as [`downloaded`], of the names that `is_wanted`: the others are not even read.
fn downloaded_of(user_dir: &Path, is_wanted: impl Fn(&str) -> bool) -> Vec<Downloaded> {
    let skins = skins_dir(user_dir);
    let names = entries(&skins).into_iter();
    let names = names.filter(|n| n.split_once('@').is_some_and(|(name, _)| is_wanted(name)));
    let mut all: Vec<Downloaded> = names.filter_map(|n| Downloaded::of(&skins, &n)).collect();
    all.sort_by(|a, b| (&a.name, &b.version).cmp(&(&b.name, &a.version)));
    all
}

/// The skin `name` in the folder `path`.
pub fn load(name: &str, path: PathBuf, marker: Option<Marker>) -> Result<SkinFolder, String> {
    let bytes = read_file(&path.join(MANIFEST), VARS_SIZE).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => format!("it has no {MANIFEST}"),
        _ => format!("{MANIFEST}: {e}"),
    })?;
    if bytes.len() > VARS_SIZE {
        return Err(format!("{MANIFEST} is over {VARS_SIZE} bytes"));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{MANIFEST} is not UTF-8"))?;
    let manifest = Manifest::parse(&text).map_err(|why| format!("{MANIFEST}: {why}"))?;
    if manifest.name != name {
        return Err(format!("{MANIFEST} names it {:?}", manifest.name));
    }
    let version = manifest.version.to_string();
    if marker.as_ref().is_some_and(|m| m.version != version) {
        return Err(format!("{MANIFEST} says that it is version {version}"));
    }
    if !path.join(ENTRY).is_file() {
        return Err(format!("it has no {ENTRY}"));
    }
    Ok(SkinFolder {
        path,
        manifest,
        marker,
    })
}

/// The skin that `name` means; the error says why there is none.
pub fn find(user_dir: &Path, name: &str) -> Result<SkinFolder, String> {
    if !is_name(name) {
        // As much of it as can be a name.
        let start: String = name.chars().take(LONGEST).collect();
        return Err(format!("{start:?} is not the name of a skin"));
    }
    let failed = |why: String| format!("the skin {name:?} is not used: {why}");
    let own = skins_dir(user_dir).join(name);
    if own.is_dir() {
        return load(name, own, None).map_err(failed);
    }
    let mut first = None;
    for one in downloaded_of(user_dir, |n| n == name) {
        match load(name, one.path, Some(one.marker)) {
            Ok(skin) => return Ok(skin),
            Err(why) => first = first.or(Some(why)),
        }
    }
    Err(first.map_or_else(|| format!("there is no skin {name:?}"), failed))
}

/// Every skin there is, in the order of their names, and what is wrong with the others.
pub fn list(user_dir: &Path) -> (Vec<SkinFolder>, Vec<String>) {
    let skins = skins_dir(user_dir);
    let own = entries(&skins).into_iter().filter(|name| {
        // Hidden ones are no skins, and one with a version is either downloaded or not touched.
        !name.starts_with('.') && !name.contains('@') && skins.join(name).is_dir()
    });
    let names: BTreeSet<String> = own
        .chain(downloaded(user_dir).into_iter().map(|d| d.name))
        .collect();
    let mut found = Vec::new();
    let mut wrong = Vec::new();
    for name in names {
        match find(user_dir, &name) {
            Ok(skin) => found.push(skin),
            Err(why) => wrong.push(why),
        }
    }
    (found, wrong)
}
