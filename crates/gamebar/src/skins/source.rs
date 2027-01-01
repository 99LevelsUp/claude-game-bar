//! Skin sources: GitHub repositories that offer skins.
//!
//! A source keeps its skins in one release with the tag [`TAG`]: a package
//! `<name>-<version>.tar.gz` for each version of each skin, and the index `skins.json`:
//!
//! ```json
//! { "schema": 1, "skins": [
//!   { "name": "doom", "version": "1.0.0", "contract": 1, "sha256": "…", "preview": "…" }
//! ] }
//! ```
//!
//! `preview` is the digest of the file with the version's preview ([`super::preview`]), for a source
//! that has one.
//!
//! The release is a prerelease or an ordinary one; which release is the latest does not matter, so
//! a repository can publish other things as well. An index with anything wrong in it counts as a
//! whole for nothing.

use std::collections::BTreeSet;
use std::fmt;

use gamebar_core::contract;
use gamebar_core::skin_manifest::{is_name, version_of};
use semver::Version;
use serde_json::Value;

use crate::install::verify::REPOSITORY;

/// The tag of the release that has the skins.
pub const TAG: &str = "skins";
/// The largest index.
pub const INDEX: u64 = 1024 * 1024;
/// The most entries of an index.
const ENTRIES: usize = 1000;
pub const SCHEMA: u64 = 1;
/// The file with the index.
pub const INDEX_FILE: &str = "skins.json";

/// The file of a preview.
pub fn preview_file(name: &str, version: &Version) -> String {
    format!("{name}-{version}.preview.json")
}

/// The file of a package.
pub fn package_file(name: &str, version: &Version) -> String {
    format!("{name}-{version}.tar.gz")
}

/// A repository, as `owner/name`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Source(String);

impl Source {
    /// The source that `text` names, also by its address on GitHub. GitHub does not tell small
    /// letters from large ones, so neither does this.
    pub fn parse(text: &str) -> Option<Source> {
        let text = text.strip_prefix("https://github.com/").unwrap_or(text);
        let text = text.strip_suffix('/').unwrap_or(text).to_ascii_lowercase();
        let (owner, name) = text.split_once('/')?;
        let is_part = |part: &str, most: usize, others: &str| {
            let is_ok = |c: char| c.is_ascii_alphanumeric() || others.contains(c);
            (1..=most).contains(&part.len()) && part.chars().all(is_ok)
        };
        let is_ok =
            is_part(owner, 39, "-") && is_part(name, 100, "-_.") && !name.chars().all(|c| c == '.');
        is_ok.then_some(Source(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path of the file `asset` in the release with the skins.
    fn path(&self, asset: &str) -> String {
        format!("/{self}/releases/download/{TAG}/{asset}")
    }

    pub fn index_path(&self) -> String {
        self.path(INDEX_FILE)
    }
}

/// The repository of this bar, whose skins are always offered.
pub fn official() -> Source {
    Source::parse(REPOSITORY).expect("it is a repository")
}

/// `sources` and the official one, when that is not among them.
pub fn with_official(sources: &[Source]) -> Vec<Source> {
    let official = Some(official()).filter(|own| !sources.contains(own));
    sources.iter().cloned().chain(official).collect()
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One version of a skin that a source has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub source: Source,
    pub name: String,
    pub version: Version,
    pub contract: i64,
    pub sha256: String,
    /// The digest of its preview.
    pub preview: Option<String>,
}

impl Offer {
    /// The name of its folder.
    pub fn folder(&self) -> String {
        format!("{}@{}", self.name, self.version)
    }

    pub fn path(&self) -> String {
        self.source.path(&package_file(&self.name, &self.version))
    }

    pub fn preview_path(&self) -> String {
        self.source.path(&preview_file(&self.name, &self.version))
    }
}

/// Whether `text` is a digest as this bar writes them.
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn offer(source: &Source, entry: &Value) -> Option<Offer> {
    let text = |key: &str| entry.get(key)?.as_str();
    Some(Offer {
        source: source.clone(),
        name: text("name").filter(|name| is_name(name))?.to_owned(),
        version: version_of(text("version")?)?,
        contract: entry.get("contract")?.as_i64()?,
        sha256: text("sha256").filter(|s| is_sha256(s))?.to_owned(),
        // A skin can be used without one.
        preview: text("preview").filter(|s| is_sha256(s)).map(str::to_owned),
    })
}

/// What the index `bytes` of `source` offers.
pub fn offers(source: &Source, bytes: &[u8]) -> Result<Vec<Offer>, String> {
    let index: Value = serde_json::from_slice(bytes).map_err(|_| "it is no JSON")?;
    if index.get("schema").and_then(Value::as_u64) != Some(SCHEMA) {
        return Err(format!("it does not have the schema {SCHEMA}"));
    }
    let skins = index.get("skins").and_then(Value::as_array);
    let skins = skins.ok_or("it has no list of skins")?;
    if skins.len() > ENTRIES {
        return Err(format!("it has over {ENTRIES} entries"));
    }
    let mut seen = BTreeSet::new();
    let read = |(n, entry)| {
        let offer = offer(source, entry).ok_or(format!("its entry {n} is not right"))?;
        if !seen.insert(offer.folder()) {
            return Err(format!("it has {} twice", offer.folder()));
        }
        Ok(offer)
    };
    (1..).zip(skins).map(read).collect()
}

/// The newest version of the skin `name` in `offers` that this bar can run. The error says why there
/// is none. A version for trying out, like `1.0.0-rc.1`, counts only when there is no other.
pub fn newest<'a>(offers: &'a [Offer], name: &str) -> Result<&'a Offer, String> {
    let of_name = || offers.iter().filter(|o| o.name == name);
    let runs = |o: &&Offer| contract::check(o.contract).is_ok();
    let best = |o: &&Offer| (o.version.pre.is_empty(), o.version.clone());
    if let Some(offer) = of_name().filter(runs).max_by_key(best) {
        return Ok(offer);
    }
    let last = of_name().max_by_key(best);
    let last = last.ok_or_else(|| format!("there is no skin {name:?}"))?;
    let why = contract::check(last.contract).err().unwrap_or_default();
    Err(format!("the skin {name:?} cannot be used: {why}"))
}

/// The version in `offers` that takes the place of the version `there` of the skin `name`. Who has
/// a version for trying out gets the next one like that too, when there is no newer one for all.
pub fn newer<'a>(offers: &'a [Offer], name: &str, there: &Version) -> Option<&'a Offer> {
    let is_it =
        |o: &&Offer| o.name == name && o.version > *there && contract::check(o.contract).is_ok();
    let is_for_all = |o: &&Offer| o.version.pre.is_empty();
    let newest = |o: &&Offer| o.version.clone();
    let all = || offers.iter().filter(is_it);
    let for_all = all().filter(is_for_all).max_by_key(newest);
    for_all.or_else(|| all().filter(|_| !there.pre.is_empty()).max_by_key(newest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn read(entries: &[String]) -> Result<Vec<Offer>, String> {
        let source = Source::parse("a/b").unwrap();
        let text = format!(r#"{{"schema":1,"skins":[{}]}}"#, entries.join(","));
        offers(&source, text.as_bytes())
    }

    fn entry(name: &str, version: &str, contract: i64) -> String {
        format!(
            r#"{{"name":"{name}","version":"{version}","contract":{contract},"sha256":"{SHA}"}}"#
        )
    }

    #[test]
    fn a_source_is_a_repository_and_nothing_else() {
        for text in ["Owner/My.Skins", "https://github.com/owner/my.skins/"] {
            assert_eq!(Source::parse(text).unwrap().as_str(), "owner/my.skins");
        }
        for text in [
            "",
            "a",
            "a/",
            "/b",
            "a/b/c",
            "a/..",
            "../b",
            "a b/c",
            "a/b?x",
            "a/b#x",
            "a/b%2f",
            "a@b/c",
            "http://github.com/a/b",
            "https://example.com/a/b",
        ] {
            assert_eq!(Source::parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_newest_version_that_runs_is_taken() {
        let all = [
            entry("doom", "1.9.0", 1),
            entry("doom", "1.10.0", 1),
            entry("doom", "1.11.0-rc.1", 1),
            entry("doom", "2.0.0", 2),
            entry("later", "1.0.0", 2),
            entry("early", "0.1.0-a", 1),
        ];
        let all = read(&all).unwrap();
        let version = |name| newest(&all, name).map(|o| o.version.to_string());
        assert_eq!(version("doom").unwrap(), "1.10.0");
        assert_eq!(version("early").unwrap(), "0.1.0-a");
        assert_eq!(version("none").unwrap_err(), "there is no skin \"none\"");
        assert!(version("later").unwrap_err().contains("contract 2"));
        let path = newest(&all, "doom").unwrap().path();
        assert_eq!(path, "/a/b/releases/download/skins/doom-1.10.0.tar.gz");
    }

    #[test]
    fn an_index_with_anything_wrong_offers_nothing() {
        let good = entry("doom", "1.0.0", 1);
        for bad in [
            entry("../doom", "1.0.0", 1),
            entry("doom", "1.0", 1),
            entry("doom", "1.0.0/../..", 1),
            good.replace(SHA, &SHA.to_uppercase()),
            good.replace(SHA, ""),
            good.replace("\"contract\":1,", ""),
            "7".into(),
        ] {
            let why = read(&[good.clone(), bad.clone()]).unwrap_err();
            assert_eq!(why, "its entry 2 is not right", "{bad}");
        }
        for (preview, is_there) in [(SHA, true), ("", false)] {
            let with = good.replace("\"name\"", &format!("\"preview\":\"{preview}\",\"name\""));
            let offer = read(&[with]).unwrap().remove(0);
            assert_eq!(offer.preview.is_some(), is_there);
        }
        let twice = read(&[good.clone(), good.clone()]).unwrap_err();
        assert_eq!(twice, "it has doom@1.0.0 twice");
        let many = |n: u32| (0..n).map(|n| entry("a", &format!("1.0.{n}"), 1));
        assert_eq!(read(&many(1000).collect::<Vec<_>>()).unwrap().len(), 1000);
        let why = read(&many(1001).collect::<Vec<_>>()).unwrap_err();
        assert_eq!(why, "it has over 1000 entries");
        let source = Source::parse("a/b").unwrap();
        for text in ["", "[]", r#"{"schema":2,"skins":[]}"#, r#"{"schema":1}"#] {
            assert!(offers(&source, text.as_bytes()).is_err(), "{text}");
        }
    }
}
