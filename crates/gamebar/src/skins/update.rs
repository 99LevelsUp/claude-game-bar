//! Which package a name means, and the daily look for newer ones.
//!
//! Once a day one session looks for all: the time of the look is a shared measurement
//! ([`crate::lease`]) in the skins folder, `.update.json`, so it survives the runtime directory. A
//! downloaded skin is updated only from the source it came from, and only while the user has that
//! source; one that is pinned is not. A source that did not answer, or whose update found the folder
//! locked, is asked again after [`AGAIN`], the others not before the next day. Once a day the look
//! removes what nobody used for long.
//!
//! The file also remembers the updates that wait for the user's word because of their size, so that
//! each is told of once, by one session, and can be agreed to in any.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gamebar_core::contract;
use gamebar_core::skin_manifest::version_of;
use semver::Version;
use serde_json::{Value, json};

use super::folder::{Downloaded, downloaded, downloaded_as, skins_dir};
use super::source::{Offer, Source, newer, newest};
use super::store::{Confirmed, How, Outcome, Over, Store, after};
use super::unpack::Size;
use crate::lease::{self, Measured, Reading};
use crate::settings::Settings;

/// The time between two looks for updates.
pub const EVERY: Duration = Duration::from_secs(24 * 3600);
/// The time until a source that did not answer is asked again.
pub const AGAIN: Duration = Duration::from_secs(3600);

const FILE: &str = ".update.json";
/// The most updates that are remembered as told of; the file is read up to a size.
const WAITING: usize = 100;

/// A skin that somebody wants.
#[derive(Clone, Copy, Debug)]
pub struct Wish<'a> {
    pub name: &'a str,
    /// Where from; None for wherever it is.
    pub source: Option<&'a Source>,
    /// None for the newest one.
    pub version: Option<&'a Version>,
}

/// What one of the user's sources has of what was wished for.
fn offer_of(offers: &[Offer], wish: Wish) -> Result<Offer, String> {
    let Some(version) = wish.version else {
        return newest(offers, wish.name).cloned();
    };
    let is_it = |o: &&Offer| o.name == wish.name && o.version == *version;
    let found = offers.iter().find(is_it);
    let found = found.ok_or_else(|| format!("there is no {}@{version}", wish.name))?;
    let failed = |why| format!("{}@{version} cannot be used: {why}", wish.name);
    contract::check(found.contract).map_err(failed)?;
    Ok(found.clone())
}

/// The package that `wish` means at `now` (milliseconds since the epoch). A skin that is there is
/// looked for where it came from. The error says why there is none, or that several sources have it.
pub fn find_offer(
    store: &Store,
    sources: &[Source],
    wish: Wish,
    now: i64,
    is_asked: bool,
) -> Result<Offer, String> {
    let there = downloaded_as(store.user_dir(), wish.name);
    let from = there.as_ref().and_then(|d| d.source_in(sources));
    if let (Some(there), None, None) = (&there, from, wish.source) {
        let from = &there.marker.source;
        return Err(format!(
            "{} is from {from}, which is no source of yours",
            wish.name
        ));
    }
    let asked: Vec<&Source> = match wish.source.or(from) {
        Some(source) => vec![source],
        None => sources.iter().collect(),
    };
    if asked.is_empty() {
        return Err(format!(
            "no source is there to have the skin {:?}",
            wish.name
        ));
    }
    let mut found = Vec::new();
    let mut wrong = Vec::new();
    let start = Instant::now();
    for source in &asked {
        match store.offers(source, after(now, start), is_asked) {
            Ok(offers) => match offer_of(&offers, wish) {
                Ok(offer) => found.push(offer),
                Err(why) => wrong.push(format!("{source}: {why}")),
            },
            Err(why) => wrong.push(why),
        }
    }
    if found.len() > 1 {
        let names: Vec<String> = found
            .iter()
            .map(|o| format!("{}/{}", o.source, o.name))
            .collect();
        return Err(format!(
            "several sources have the skin {:?}; choose one of {}",
            wish.name,
            names.join(", ")
        ));
    }
    found.pop().ok_or_else(|| wrong.join("; "))
}

/// What to say of the package of the skin `folder` from `source` that waits for the user's word;
/// `command` is what agrees to it.
pub fn ask(folder: &str, source: &str, size: Size, command: &str) -> String {
    format!("{folder} from {source} takes {size}; to install it all the same: {command}")
}

/// The command that agrees to an update of the skin `name`.
pub fn confirm_command(name: &str) -> String {
    format!("/game-bar skin update {name} confirm")
}

fn file(user_dir: &Path) -> PathBuf {
    skins_dir(user_dir).join(FILE)
}

fn key(source: &str, name: &str, version: &Version) -> String {
    format!("{source} {name} {version}")
}

/// An update that the user was asked about.
#[derive(Clone)]
struct Told {
    asked: Confirmed,
    /// Whether its source offered it at the last look.
    is_offered: bool,
}

/// What the last look left.
#[derive(Default)]
struct Memory {
    /// When each source last answered, in milliseconds since the epoch; not there when an update from
    /// it found the skins folder locked.
    answered: BTreeMap<String, i64>,
    /// The updates that the user was asked about, by [`key`]: also those that their source took back,
    /// for it may offer them again.
    waiting: BTreeMap<String, Told>,
    /// Whether a source did not answer, or an update found the skins folder locked.
    is_partial: bool,
    /// When what nobody used for long was last removed, in milliseconds since the epoch.
    cleaned: Option<i64>,
}

/// Whether what was done `at` is to be done again at `now`, both in milliseconds since the epoch. A
/// time from after now was noted before the clock was set back.
fn is_due(at: Option<&i64>, now: i64) -> bool {
    !at.is_some_and(|at| (0..EVERY.as_millis() as i64).contains(&now.saturating_sub(*at)))
}

impl Memory {
    fn of(value: &Value) -> Memory {
        let map = |key: &str| value.get(key).and_then(Value::as_object);
        let answered = map("answered").into_iter().flatten();
        let waiting = map("waiting").into_iter().flatten();
        let one = |v: &Value| {
            let size = Size {
                bytes: v["bytes"].as_u64()?,
                files: v["files"].as_u64()?,
            };
            let sha256 = v["sha256"].as_str()?.to_owned();
            Some(Told {
                asked: Confirmed { sha256, size },
                is_offered: v["is_offered"].as_bool().unwrap_or(false),
            })
        };
        Memory {
            answered: answered
                .filter_map(|(k, v)| Some((k.clone(), v.as_i64()?)))
                .collect(),
            waiting: waiting
                .filter_map(|(k, v)| Some((k.clone(), one(v)?)))
                .collect(),
            is_partial: value["is_partial"].as_bool().unwrap_or(false),
            cleaned: value["cleaned"].as_i64(),
        }
    }

    fn value(&self) -> Value {
        let waiting = self.waiting.iter().rev().take(WAITING).map(|(k, told)| {
            let c = &told.asked;
            let v = json!({
                "sha256": c.sha256,
                "bytes": c.size.bytes,
                "files": c.size.files,
                "is_offered": told.is_offered,
            });
            (k.clone(), v)
        });
        json!({
            "answered": self.answered,
            "waiting": waiting.collect::<serde_json::Map<_, _>>(),
            "is_partial": self.is_partial,
            "cleaned": self.cleaned,
        })
    }

    /// The versions of the skin `name` from `source` that the user was asked about.
    fn versions(&self, source: &str, name: &str) -> BTreeMap<Version, &Told> {
        let prefix = format!("{source} {name} ");
        let all = self.waiting.iter();
        all.filter_map(|(key, told)| Some((version_of(key.strip_prefix(&prefix)?)?, told)))
            .collect()
    }
}

/// What the user was asked of the package `offer`, in this session or another one. None when that
/// was a newer version at the last time, which its source took back: a yes meant that one.
pub fn asked_of(user_dir: &Path, offer: &Offer) -> Option<Confirmed> {
    let memory = Memory::of(&lease::read(&file(user_dir))?.value);
    let versions = memory.versions(offer.source.as_str(), &offer.name);
    let (last, told) = versions.last_key_value()?;
    (*last == offer.version).then(|| told.asked.clone())
}

/// What the user was asked of an update of `skin` that they can have, for as long as they did not say
/// yes.
pub fn waiting_for(user_dir: &Path, settings: &Settings, skin: &Downloaded) -> Option<String> {
    let name = &skin.name;
    let source = skin.source_in(&settings.sources)?.as_str();
    if settings.pins.contains_key(name) {
        return None;
    }
    let memory = Memory::of(&lease::read(&file(user_dir))?.value);
    let versions = memory.versions(source, name).into_iter().rev();
    let (version, told) = versions
        .take_while(|(version, _)| *version > skin.version)
        .find(|(_, told)| told.is_offered)?;
    let folder = format!("{name}@{version}");
    let command = confirm_command(name);
    Some(ask(&folder, source, told.asked.size, &command))
}

/// Looks for updates at `now` (milliseconds since the epoch) when that is due and no other session
/// does. Returns what the user should know.
pub fn check(store: &Store, settings: &Settings, now: i64) -> Vec<String> {
    let there = downloaded(store.user_dir());
    if store.is_inert() || there.is_empty() {
        return Vec::new();
    }
    let file = file(store.user_dir());
    let seconds = now as f64 / 1000.0;
    let due = |r: &Reading| {
        let is_partial = r.failures > 0 || Memory::of(&r.value).is_partial;
        let every = if is_partial { AGAIN } else { EVERY };
        // One from after now was made before the clock was set back.
        !(0.0..every.as_secs_f64()).contains(&(seconds - r.tried))
    };
    let mut told = Vec::new();
    let start = Instant::now();
    let look = || {
        let old = lease::read(&file).map(|r| Memory::of(&r.value));
        let mut memory = old.unwrap_or_default();
        // First, so that nothing is downloaded for a skin that nobody uses.
        if is_due(memory.cleaned.as_ref(), now) {
            store.clean();
            memory.cleaned = Some(now);
        }
        let there = downloaded(store.user_dir());
        let memory = update(store, settings, (now, start), there, memory, &mut told);
        Measured::Value(memory.value())
    };
    lease::take(
        Some(&file),
        None,
        EVERY.as_secs_f64(),
        || seconds,
        due,
        look,
    );
    told
}

/// Updates the skins of `there` that may be, and returns what to remember. The look is that of
/// `now`, which was at `start`.
fn update(
    store: &Store,
    settings: &Settings,
    (now, start): (i64, Instant),
    there: Vec<Downloaded>,
    mut memory: Memory,
    told: &mut Vec<String>,
) -> Memory {
    memory.is_partial = false;
    let is_newer = |k: &String| {
        there.iter().any(|d| {
            let version = k.strip_prefix(&format!("{} {} ", d.marker.source, d.name));
            version.and_then(version_of).is_some_and(|v| v > d.version)
        })
    };
    memory.waiting.retain(|k, _| is_newer(k));
    memory
        .answered
        .retain(|s, _| there.iter().any(|d| d.marker.source == *s));
    if !settings.auto_update {
        return memory;
    }
    for source in &settings.sources {
        let mut skins = there
            .iter()
            .filter(|d| d.marker.source == source.as_str() && !settings.pins.contains_key(&d.name))
            .peekable();
        if skins.peek().is_none() || !is_due(memory.answered.get(source.as_str()), now) {
            continue;
        }
        let Ok(offers) = store.offers(source, after(now, start), false) else {
            // Without a network there is nothing to say.
            memory.is_partial = true;
            continue;
        };
        memory.answered.insert(source.to_string(), now);
        for skin in skins {
            let prefix = format!("{source} {} ", skin.name);
            for (_, told) in memory
                .waiting
                .iter_mut()
                .filter(|(k, _)| k.starts_with(&prefix))
            {
                told.is_offered = false;
            }
            let Some(offer) = newer(&offers, &skin.name, &skin.version) else {
                continue;
            };
            let key = key(source.as_str(), &skin.name, &offer.version);
            // The user knows of it. Should its source have put another package in its place, they
            // agreed to nothing yet, and are asked again when they install it.
            if let Some(told) = memory.waiting.get_mut(&key) {
                told.is_offered = true;
                continue;
            }
            let how = How {
                over: Over::This(skin.clone()),
                ..How::default()
            };
            match store.install(offer, after(now, start), &how) {
                Outcome::Large(large) => {
                    let command = confirm_command(&skin.name);
                    let folder = offer.folder();
                    told.push(ask(&folder, source.as_str(), large.size, &command));
                    let one = Told {
                        asked: large,
                        is_offered: true,
                    };
                    memory.waiting.insert(key, one);
                }
                Outcome::Failed(why) => told.push(why),
                Outcome::Busy => {
                    memory.answered.remove(source.as_str());
                    memory.is_partial = true;
                }
                _ => {}
            }
        }
    }
    memory
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_remembered_can_be_read_again() {
        let size = Size {
            bytes: u64::MAX,
            files: u64::MAX,
        };
        let one = Told {
            asked: Confirmed {
                sha256: "0".repeat(64),
                size,
            },
            is_offered: false,
        };
        let names = (0..400).map(|n| (format!("{}{n:03}", "x".repeat(250)), one.clone()));
        let memory = Memory {
            waiting: names.collect(),
            ..Memory::default()
        };
        let tmp = tempfile::tempdir().unwrap();
        let file = file(tmp.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let look = || Measured::Value(memory.value());
        lease::take(Some(&file), None, 1.0, || 1.0, |_| true, look);
        let read = Memory::of(&lease::read(&file).unwrap().value);
        assert_eq!(read.waiting.len(), WAITING);
    }
}
