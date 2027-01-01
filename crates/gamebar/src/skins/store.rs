//! Downloaded skins on disk: installing, replacing and removing them.
//!
//! In the skins folder, beside the skins:
//! - `.lock` is held by whoever installs or removes something;
//! - `.hashes.json` has the digest of every package at its first install. A later download of the
//!   same version from the same source must have that one, whatever the source's index says by then.
//!   Nothing removes an entry;
//! - `.retry.json` says until when a download that failed is not tried again by itself, and why;
//! - `.offers.json` has the skins that each source had when it was last asked, so that they can be
//!   listed without asking;
//! - `.previews.json` has the preview of each of those skins, by its source and name, and when each
//!   source was asked for them;
//! - `.update.json` is the daily look's ([`super::update`]), with a lock of its own beside it;
//! - `.tmp-<16 hexadecimal digits>/` is a folder on its way in or out. Only the holder of the lock
//!   has any, so whoever takes the lock removes those that are left.
//!
//! There is at most one downloaded folder of a name: a new one takes the place of the one before,
//! whichever source that is from. When a skin was last used is the time of its marker.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use gamebar_core::skin_manifest::{is_name, version_of};
use semver::Version;
use serde_json::{Map, Value, json};

use super::download::{PACKAGE, Server, sha256_of};
use super::folder::{self, Downloaded, MARKER, Marker, downloaded, skins_dir};
use super::preview::{self, Preview};
use super::source::{INDEX, Offer, Source, newest, offers};
use super::unpack::{Size, measure, unpack};
use crate::files::{rename, unguessable, write_atomic};
use crate::fsx::read_file;
use crate::lock::FileLock;
use crate::settings::{self, Settings};

/// A package over this is installed only when its user says so.
pub const ASK: Size = Size {
    bytes: 200 << 20,
    files: 10_000,
};
/// How long a failed download is not tried again by itself.
pub const RETRY: Duration = Duration::from_secs(10 * 60);
/// How long a downloaded skin that nobody uses is kept.
pub const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);
/// How long the skins that a source has are shown before it is asked again.
const SHOWN: Duration = Duration::from_secs(3600);
/// The most previews of a source.
const MOST_PREVIEWS: usize = 50;
/// After this time a look asks a source for no more previews.
const LOOKING: Duration = Duration::from_secs(60);
/// The longest wait for one preview.
const PREVIEW_WAIT: Duration = Duration::from_secs(15);
/// The time of use is noted no more often than this.
const NOTED: Duration = Duration::from_secs(24 * 3600);
/// The largest of the store's own files.
const RECORD: usize = 16 << 20;

/// How long the turn is waited for, which nobody has for longer than it takes to look and act.
const WAIT: Duration = Duration::from_secs(2);

const LOCK: &str = ".lock";
const TURN: &str = ".turn";
const HASHES: &str = ".hashes.json";
const RETRIES: &str = ".retry.json";
const OFFERS: &str = ".offers.json";
const PREVIEWS: &str = ".previews.json";
const TMP: &str = ".tmp-";

/// A package that is so large that the user has to agree to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Large {
    pub sha256: String,
    pub size: Size,
}

impl Large {
    /// What the user writes to agree to this very package, whatever they were asked before and
    /// whatever its source offers by then.
    pub fn code(&self) -> &str {
        code(&self.sha256)
    }
}

/// So long that no source can make two packages with the same one.
fn code(sha256: &str) -> &str {
    sha256.get(..32).unwrap_or(sha256)
}

/// What was so when the user asked for a skin. When another session changed any of it since, that was
/// the later decision, and it counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Basis {
    /// The skin of every session; None when the user did not choose one.
    chosen: Option<Option<String>>,
    pin: Option<String>,
    /// The source of the downloaded one that was there.
    from: Option<String>,
}

impl Basis {
    /// The basis for the skin `name`, which the user chose or only pinned.
    pub fn of(user_dir: &Path, settings: &Settings, name: &str, is_choice: bool) -> Basis {
        Basis {
            chosen: is_choice.then(|| settings.skin.clone()),
            pin: settings.pins.get(name).cloned(),
            from: folder::downloaded_as(user_dir, name).map(|d| d.marker.source),
        }
    }
}

/// What a new folder may take the place of. One that the user pinned to another version stays, and
/// nothing comes from a source that is none of theirs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Over {
    #[default]
    Any,
    /// What was there when the user asked for it, also when it is pinned.
    Asked(Basis),
    /// This one, which it updates. By itself, that is only done while the user lets it.
    This(Downloaded),
    /// Nothing that can be drawn. Where there is a damaged one, only its own source may mend it.
    Nothing,
}

/// How something is installed.
#[derive(Clone, Default)]
pub struct How<'a> {
    /// The user asked for it: it is tried even shortly after it failed, and waits for others.
    pub is_asked: bool,
    /// The [`Large::code`] of the package that the user agreed to.
    pub agreed: Option<&'a str>,
    pub over: Over,
    /// Whether it is still wanted.
    pub wanted: Option<&'a dyn Fn() -> bool>,
    /// What is done with it once it is there, before anybody else can decide anything.
    pub commit: Option<&'a dyn Fn() -> Result<(), String>>,
}

/// Where a folder was, and where it is.
type Moved = (PathBuf, PathBuf);

/// What came of an install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    /// It was there already.
    Present,
    /// It is so large that the user has to agree.
    Large(Large),
    /// Another process installs something.
    Busy,
    /// What is there stays as it is, for this reason.
    Changed(&'static str),
    /// It failed a short while ago, for this reason.
    Held(String),
    Failed(String),
    /// Nothing is downloaded here.
    Inert,
}

/// The store of one user.
#[derive(Clone, Debug)]
pub struct Store {
    user_dir: PathBuf,
    server: Server,
    /// Nothing is fetched and nothing written.
    is_inert: bool,
}

/// The object in the store's own file `path`; none when there is no file. A file that is there and
/// cannot be read is an error, for what it knew must not be forgotten.
fn record(path: &Path) -> Result<Map<String, Value>, String> {
    let bytes = match read_file(path, RECORD) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(format!("{} cannot be read", path.display())),
    }
}

fn write_record(path: &Path, map: Map<String, Value>) -> Result<(), String> {
    let text = format!("{:#}\n", Value::Object(map));
    write_atomic(path, &text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The skins that each source had when it was last asked, with their newest versions.
pub fn known_offers(user_dir: &Path) -> BTreeMap<String, BTreeMap<String, Version>> {
    let all = record(&skins_dir(user_dir).join(OFFERS)).unwrap_or_default();
    let skins = |(source, skins): (String, Value)| {
        let skins = skins.as_object()?.iter();
        let skin = |(name, version): (&String, &Value)| {
            let version = version.as_str().and_then(version_of)?;
            is_name(name).then(|| (name.clone(), version))
        };
        Some((source, skins.filter_map(skin).collect()))
    };
    all.into_iter().filter_map(skins).collect()
}

fn preview_key(source: &str, name: &str) -> String {
    format!("{source} {name}")
}

/// The previews that were downloaded.
pub struct Previews(Map<String, Value>);

impl Previews {
    pub fn read(user_dir: &Path) -> Previews {
        let all = record(&skins_dir(user_dir).join(PREVIEWS)).unwrap_or_default();
        let previews = all.get("previews").and_then(Value::as_object);
        Previews(previews.cloned().unwrap_or_default())
    }

    /// The preview of the newest version of the skin `name` that `source` had.
    pub fn of(&self, source: &str, name: &str) -> Option<Preview> {
        Preview::of(self.0.get(&preview_key(source, name))?.get("preview")?)
    }
}

/// When the files last changed that say which skins there are. While none did, a list of them is as it
/// was, but for what the user changed in an own skin.
pub fn changed(user_dir: &Path) -> [Option<SystemTime>; 3] {
    let skins = skins_dir(user_dir);
    let at = |path: PathBuf| fs::metadata(path).and_then(|m| m.modified()).ok();
    [
        at(skins.clone()),
        at(skins.join(OFFERS)),
        at(skins.join(PREVIEWS)),
    ]
}

/// The newest version of each skin in `offers`, by name.
fn newest_of_each(offers: &[Offer]) -> impl Iterator<Item = &Offer> {
    let names: BTreeSet<&str> = offers.iter().map(|o| o.name.as_str()).collect();
    names.into_iter().filter_map(|n| newest(offers, n).ok())
}

/// Why nothing can be done with the skins folder while something is installed into it.
pub const BUSY: &str = "another session is installing a skin; try it again";

/// Deletes the downloaded skin `name`, unless it is the one that is chosen. What is set in it stays.
pub fn delete(user_dir: &Path, name: &str) -> Result<(), String> {
    let skins = skins_dir(user_dir);
    let _lock = lock(&skins, Duration::from_secs(1)).map_err(|e| match e.kind() {
        io::ErrorKind::TimedOut => BUSY.into(),
        _ => format!("the skins folder: {e}"),
    })?;
    let mut gone = Vec::new();
    let moved = {
        let _turn = turn(user_dir)?;
        if settings::read(user_dir)?.skin.as_deref() == Some(name) {
            return Err(format!("{name} is the skin now; choose another one first"));
        }
        let mut all = downloaded(user_dir).into_iter().filter(|d| d.name == name);
        all.try_for_each(|skin| {
            let aside = tmp(&skins);
            fs::rename(&skin.path, &aside)?;
            gone.push(aside);
            Ok::<(), io::Error>(())
        })
    };
    // That can take long, so nobody else waits for it. What is left goes with the next lock.
    for folder in gone {
        let _ = fs::remove_dir_all(folder);
    }
    moved.map_err(|e| format!("{name} is not deleted: {e}"))
}

/// The time now, when it was `now` at `start`.
pub(super) fn after(now: i64, start: Instant) -> i64 {
    now.saturating_add(start.elapsed().as_millis() as i64)
}

/// Takes the lock of the skins folder and removes what a process that ended in the middle left.
pub(super) fn lock(skins: &Path, wait: Duration) -> io::Result<FileLock> {
    fs::create_dir_all(skins)?;
    let lock = FileLock::acquire(&skins.join(LOCK), wait)?;
    for entry in fs::read_dir(skins)?.flatten() {
        if is_tmp(&entry.file_name().to_string_lossy()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    Ok(lock)
}

/// The turn of whoever decides which skin of a name is there, or which one stays or is chosen: they
/// look and act while they hold it, so what they saw is still so. It is held for a moment only, and
/// nobody who has it takes the lock of the skins folder, which is held while something downloads.
pub fn turn(user_dir: &Path) -> Result<FileLock, String> {
    let skins = skins_dir(user_dir);
    let taken =
        fs::create_dir_all(&skins).and_then(|()| FileLock::acquire(&skins.join(TURN), WAIT));
    taken.map_err(|e| match e.kind() {
        io::ErrorKind::TimedOut => "other sessions are changing the skins; try it again".into(),
        _ => format!("the skins folder: {e}"),
    })
}

/// Whether `name` in the skins folder is the bar's own, and no skin.
pub fn is_its_own(name: &str) -> bool {
    let files = [
        LOCK,
        TURN,
        HASHES,
        RETRIES,
        OFFERS,
        PREVIEWS,
        super::update::FILE,
    ];
    // A dot comes before what is added to the name for a lock, or while the file is written.
    let is_of = |file: &str| {
        name.strip_prefix(file)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    is_tmp(name) || files.into_iter().any(is_of)
}

fn is_tmp(name: &str) -> bool {
    let is_digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    name.strip_prefix(TMP)
        .is_some_and(|random| random.len() == 16 && random.bytes().all(is_digit))
}

/// The name of a new folder that is on its way.
pub(super) fn tmp(skins: &Path) -> PathBuf {
    skins.join(format!("{TMP}{}", unguessable()))
}

/// Notes that the downloaded skin in `folder` is used. Returns whether it is still there.
pub fn note_use(folder: &Path) -> bool {
    let marker = folder.join(MARKER);
    let Ok(modified) = fs::metadata(&marker).and_then(|m| m.modified()) else {
        return false;
    };
    let now = SystemTime::now();
    // One from after now was noted before the clock was set back.
    if now.duration_since(modified).is_ok_and(|age| age >= NOTED) {
        let marker = File::options().write(true).open(marker);
        // The next look tries again.
        let _ = marker.and_then(|file| file.set_modified(now));
    }
    true
}

/// Notes the last use of the skin in `old` as that of the one in `new`: an update by itself is none.
fn keep_use(old: &Path, new: &Path) {
    let used = fs::metadata(old.join(MARKER)).and_then(|m| m.modified());
    let marker = File::options().write(true).open(new.join(MARKER));
    if let (Ok(used), Ok(marker)) = (used, marker) {
        let _ = marker.set_modified(used);
    }
}

impl Store {
    pub fn new(user_dir: impl Into<PathBuf>, server: Server, is_inert: bool) -> Store {
        Store {
            user_dir: user_dir.into(),
            server,
            is_inert,
        }
    }

    pub fn user_dir(&self) -> &Path {
        &self.user_dir
    }

    pub fn is_inert(&self) -> bool {
        self.is_inert
    }

    fn at(&self, name: &str) -> PathBuf {
        skins_dir(&self.user_dir).join(name)
    }

    fn lock(&self, wait: Duration) -> io::Result<FileLock> {
        lock(&skins_dir(&self.user_dir), wait)
    }

    fn tmp(&self) -> PathBuf {
        tmp(&skins_dir(&self.user_dir))
    }

    /// Why the download `key` is not tried again at `now` (milliseconds since the epoch).
    fn held(&self, key: &str, now: i64) -> Option<String> {
        // One that cannot be read holds nothing back.
        let retries = record(&self.at(RETRIES)).ok()?;
        let entry = retries.get(key)?;
        let until = entry.get("until")?.as_i64()?;
        let is_held = now < until && until <= now.saturating_add(RETRY.as_millis() as i64);
        is_held.then(|| entry["reason"].as_str().unwrap_or("it failed").to_owned())
    }

    /// Notes at `now` that the download `key` failed, or that it did not. The caller has the turn.
    fn note(&self, key: &str, failed: Option<&str>, now: i64) {
        let old = record(&self.at(RETRIES)).unwrap_or_default();
        let mut new = old.clone();
        new.retain(|k, v| k != key && v["until"].as_i64().is_some_and(|until| until > now));
        if let Some(reason) = failed {
            let until = now.saturating_add(RETRY.as_millis() as i64);
            new.insert(key.into(), json!({ "until": until, "reason": reason }));
        }
        if new != old {
            // What cannot be noted is tried again sooner.
            let _ = write_record(&self.at(RETRIES), new);
        }
    }

    /// What `source`, one of the user's, offers at `now`.
    pub fn offers(&self, source: &Source, now: i64, is_asked: bool) -> Result<Vec<Offer>, String> {
        if !settings::read(&self.user_dir)?.sources.contains(source) {
            return Err(format!("{source} is no source of yours"));
        }
        self.offers_of_any(source, now, is_asked)
    }

    /// What `source` offers at `now`, also when the user is only about to add it.
    pub fn offers_of_any(
        &self,
        source: &Source,
        now: i64,
        is_asked: bool,
    ) -> Result<Vec<Offer>, String> {
        if self.is_inert {
            return Err("nothing is downloaded here".into());
        }
        let key = format!("{source} index");
        let start = Instant::now();
        if let Some(why) = self.held(&key, now).filter(|_| !is_asked) {
            return Err(why);
        }
        let index = self.server.get(&source.index_path(), INDEX);
        let found = index.and_then(|bytes| {
            offers(source, &bytes).map_err(|why| format!("its skins.json is not used: {why}"))
        });
        let found = found.map_err(|why| format!("{source}: {why}"));
        if let Ok(_turn) = turn(&self.user_dir) {
            let failed = found.as_ref().err().map(String::as_str);
            self.note(&key, failed, after(now, start));
            if let Ok(offers) = &found {
                self.remember(source, offers);
            }
        }
        found
    }

    /// Notes what `source` has. The caller has the turn.
    fn remember(&self, source: &Source, offers: &[Offer]) {
        let old = record(&self.at(OFFERS)).unwrap_or_default();
        let best = newest_of_each(offers).map(|o| (o.name.clone(), json!(o.version.to_string())));
        let mut new = old.clone();
        new.insert(source.to_string(), Value::Object(best.collect()));
        if new != old {
            // Without it the list lacks what is not installed.
            let _ = write_record(&self.at(OFFERS), new);
        }
    }

    /// Asks each of `sources` at `now` for its skins and their previews, unless that was done a short
    /// while ago. A skin whose preview cannot be had is shown without one.
    pub fn look_at(&self, sources: &[Source], now: i64) {
        let old = record(&self.at(PREVIEWS)).unwrap_or_default();
        let part = |map: &Map<String, Value>, key: &str| {
            let part = map.get(key).and_then(Value::as_object);
            part.cloned().unwrap_or_default()
        };
        let (asked, there) = (part(&old, "asked"), part(&old, "previews"));
        let start = Instant::now();
        for source in sources {
            let at = asked.get(source.as_str()).and_then(Value::as_i64);
            // A time from after now was noted before the clock was set back.
            let is_new = |at: i64| (0..SHOWN.as_millis() as i64).contains(&now.saturating_sub(at));
            if at.is_some_and(is_new) {
                continue;
            }
            let Ok(offers) = self.offers_of_any(source, after(now, start), true) else {
                continue;
            };
            let mut previews = Map::new();
            let began = Instant::now();
            let mut is_whole = true;
            for offer in newest_of_each(&offers).take(MOST_PREVIEWS) {
                let Some(sha256) = &offer.preview else {
                    continue;
                };
                let key = preview_key(source.as_str(), &offer.name);
                let known = there.get(&key).filter(|p| p["sha256"] == json!(sha256));
                let preview = known.cloned().or_else(|| {
                    let path = offer.preview_path();
                    let is_late = began.elapsed() > LOOKING;
                    let get = || self.server.get_within(&path, preview::MOST, PREVIEW_WAIT);
                    let got = (!is_late).then(get).and_then(Result::ok);
                    is_whole &= got.is_some();
                    let bytes = got?;
                    let value = serde_json::from_slice(&bytes).ok();
                    let value: Value = value.filter(|_| sha256_of(&bytes) == *sha256)?;
                    let preview = Preview::of(&value)?.value();
                    Some(json!({ "sha256": sha256, "preview": preview }))
                });
                if let Some(preview) = preview {
                    previews.insert(key, preview);
                }
            }
            let Ok(_turn) = turn(&self.user_dir) else {
                continue;
            };
            // As it is by now: another session may have asked another source.
            let mut all = record(&self.at(PREVIEWS)).unwrap_or_default();
            let (mut asked, mut there) = (part(&all, "asked"), part(&all, "previews"));
            // What is missing is asked for again sooner.
            let again = if is_whole { SHOWN } else { RETRY };
            let at = now - (SHOWN - again).as_millis() as i64;
            asked.insert(source.to_string(), json!(at));
            let of_source = preview_key(source.as_str(), "");
            there.retain(|key, _| !key.starts_with(&of_source));
            there.extend(previews);
            all.insert("asked".into(), Value::Object(asked));
            all.insert("previews".into(), Value::Object(there));
            // What cannot be noted is asked for again.
            let _ = write_record(&self.at(PREVIEWS), all);
        }
    }

    /// Installs `offer` at `now`, in the place of any other downloaded skin of its name.
    pub fn install(&self, offer: &Offer, now: i64, how: &How) -> Outcome {
        if self.is_inert {
            return Outcome::Inert;
        }
        let wait = Duration::from_secs(if how.is_asked { 10 } else { 0 });
        let _lock = match self.lock(wait) {
            Ok(lock) => lock,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Outcome::Busy,
            Err(e) => return Outcome::Failed(format!("the skins folder: {e}")),
        };
        let is_it = |d: &Downloaded| {
            d.path == self.at(&offer.folder())
                && d.marker.source == offer.source.as_str()
                // One that lost a file is downloaded again.
                && folder::load(&d.name, d.path.clone(), Some(d.marker.clone())).is_ok()
        };
        if downloaded(&self.user_dir).iter().any(is_it) {
            let Some(commit) = how.commit else {
                return Outcome::Present;
            };
            // It stays there while the lock is held.
            let committed = || {
                let _turn = turn(&self.user_dir)?;
                if let Some(why) = self.against(offer, how)? {
                    return Ok(Outcome::Changed(why));
                }
                commit().map(|()| Outcome::Present)
            };
            return committed().unwrap_or_else(Outcome::Failed);
        }
        // Before anything is downloaded; what counts is the look before it takes its place.
        match self.against(offer, how) {
            Ok(None) => {}
            Ok(Some(why)) => return Outcome::Changed(why),
            Err(why) => return Outcome::Failed(why),
        }
        let key = format!("{} {}", offer.source, offer.folder());
        let start = Instant::now();
        if let Some(why) = self.held(&key, now).filter(|_| !how.is_asked) {
            return Outcome::Held(why);
        }
        let outcome = self.fetch(offer, &key, how);
        let outcome = outcome.unwrap_or_else(|why| Outcome::Failed(format!("{key}: {why}")));
        let failed = match &outcome {
            Outcome::Failed(why) => Some(why.as_str()),
            _ => None,
        };
        if let Ok(_turn) = turn(&self.user_dir) {
            self.note(&key, failed, after(now, start));
        }
        outcome
    }

    /// What speaks against `offer` taking its place now. Everything that does is here.
    fn against(&self, offer: &Offer, how: &How) -> Result<Option<&'static str>, String> {
        let settings = settings::read(&self.user_dir)?;
        let pin = settings.pins.get(&offer.name);
        let there = folder::downloaded_as(&self.user_dir, &offer.name);
        let is_from = |d: &Downloaded| d.marker.source == offer.source.as_str();
        let is_drawn = || folder::find(&self.user_dir, &offer.name).is_ok();
        let is_by_itself = !how.is_asked && matches!(how.over, Over::This(_));
        let is_pinned_so = match &how.over {
            // Another version was asked for just to be pinned.
            Over::Asked(was) if was.chosen.is_none() => true,
            _ => pin.is_none_or(|v| version_of(v).as_ref() == Some(&offer.version)),
        };
        let is_there_so = match &how.over {
            Over::Any | Over::Asked(_) => true,
            Over::This(it) => there.as_ref() == Some(it),
            Over::Nothing => there.as_ref().is_none_or(is_from) && !is_drawn(),
        };
        let is_based = match &how.over {
            Over::Asked(was) => {
                let is_choice = was.chosen.is_some();
                let mut now = Basis::of(&self.user_dir, &settings, &offer.name, is_choice);
                // One from the source that they asked for speaks for it, whoever got it.
                if there.as_ref().is_some_and(is_from) {
                    now.from.clone_from(&was.from);
                }
                *was == now
            }
            _ => true,
        };
        Ok(
            if !is_based || how.wanted.is_some_and(|is_wanted| !is_wanted()) {
                Some("you asked for something else meanwhile")
            } else if !settings.sources.contains(&offer.source) {
                Some("its source is none of yours any more")
            } else if is_by_itself && !settings.auto_update {
                Some("automatic updates are off")
            } else if !is_pinned_so {
                Some("it was pinned or unpinned meanwhile")
            } else if !is_there_so {
                Some("another one is there by now")
            } else {
                None
            },
        )
    }

    /// Downloads `offer` and checks everything before it takes its place. The caller has the lock.
    fn fetch(&self, offer: &Offer, key: &str, how: &How) -> Result<Outcome, String> {
        let hashes = record(&self.at(HASHES))?;
        let remembered = match hashes.get(key) {
            Some(hash) => Some(hash.as_str().ok_or(format!("{HASHES} is damaged"))?),
            None => None,
        };
        let bytes = self.server.get(&offer.path(), PACKAGE)?;
        let sha256 = sha256_of(&bytes);
        if sha256 != remembered.unwrap_or(&offer.sha256) {
            return Err(match remembered {
                Some(_) => "it is not the package that this version was at its first install",
                None => "its SHA-256 is not the one in skins.json",
            }
            .into());
        }
        let size = measure(&bytes)?;
        // The digest says which package it is, and with it all that is in it.
        let is_agreed = how.agreed == Some(code(&sha256));
        // Nobody is asked about what they decided against meanwhile.
        let ask = |size| {
            let _turn = turn(&self.user_dir)?;
            let sha256 = sha256.clone();
            let large = Outcome::Large(Large { sha256, size });
            Ok(self.against(offer, how)?.map_or(large, Outcome::Changed))
        };
        if !size.is_within(ASK) && !is_agreed {
            return ask(size);
        }
        let is_new = remembered.is_none();
        let tmp = self.tmp();
        let mut gone = Vec::new();
        let mut place = || {
            // With the folders that only the paths in it name.
            let size = self.unpack(offer, &bytes, &sha256, size, &tmp)?;
            if !size.is_within(ASK) && !is_agreed {
                return ask(size);
            }
            let _turn = turn(&self.user_dir)?;
            if let Some(why) = self.against(offer, how)? {
                return Ok(Outcome::Changed(why));
            }
            if let (Over::This(old), false) = (&how.over, how.is_asked) {
                keep_use(&old.path, &tmp);
            }
            if is_new {
                let mut new = hashes.clone();
                new.insert(key.into(), json!(sha256));
                write_record(&self.at(HASHES), new)?;
            }
            let forget = || {
                if is_new {
                    // It was no install, so the next one is the first.
                    let _ = write_record(&self.at(HASHES), hashes.clone());
                }
            };
            let aside = self.replace(offer, &tmp).inspect_err(|_| forget())?;
            let committed = how.commit.map_or(Ok(()), |commit| commit());
            if let Err(why) = committed {
                if self.put_back(offer, &tmp, &aside) {
                    forget();
                    return Err(why);
                }
                gone = aside.into_iter().map(|(_, at)| at).collect();
                return Err(format!("{why}; {} is there all the same", offer.folder()));
            }
            gone = aside.into_iter().map(|(_, at)| at).collect();
            Ok(Outcome::Installed)
        };
        let placed = place();
        if placed != Ok(Outcome::Installed) {
            gone.push(tmp);
        }
        // That can take long, so nobody else waits for it.
        for folder in gone {
            let _ = fs::remove_dir_all(folder);
        }
        placed
    }

    fn unpack(
        &self,
        offer: &Offer,
        bytes: &[u8],
        sha256: &str,
        size: Size,
        tmp: &Path,
    ) -> Result<Size, String> {
        fs::create_dir(tmp).map_err(|e| e.to_string())?;
        let size = unpack(bytes, tmp, size)?;
        folder::refuse_marker(tmp)?;
        let marker = Marker {
            source: offer.source.to_string(),
            package: offer.name.clone(),
            version: offer.version.to_string(),
            sha256: sha256.into(),
        };
        folder::load(&offer.name, tmp.into(), Some(marker.clone()))?;
        marker.write(tmp).map_err(|e| e.to_string())?;
        Ok(size)
    }

    /// Puts the folder `tmp` where `offer` belongs, and the others of its name aside. Returns where
    /// these were and where they are now. The caller has the turn.
    fn replace(&self, offer: &Offer, tmp: &Path) -> Result<Vec<Moved>, String> {
        let target = self.at(&offer.folder());
        let mut others = downloaded(&self.user_dir);
        others.retain(|d| d.name == offer.name);
        if target.exists() && !others.iter().any(|d| d.path == target) {
            return Err(format!(
                "{} is there and is not the bar's",
                target.display()
            ));
        }
        // They go aside first, so that they are back when something fails.
        let mut aside = Vec::new();
        let moved = others.into_iter().try_for_each(|other| {
            let to = self.tmp();
            fs::rename(&other.path, &to)?;
            aside.push((other.path, to));
            Ok(())
        });
        if let Err(e) = moved.and_then(|()| fs::rename(tmp, &target)) {
            for (path, at) in aside {
                let _ = fs::rename(at, path);
            }
            let e: io::Error = e;
            return Err(format!("the skin that is there cannot be replaced: {e}"));
        }
        Ok(aside)
    }

    /// Undoes [`Store::replace`]. When the system does not let it, the new folder stays, and this is
    /// false.
    fn put_back(&self, offer: &Offer, tmp: &Path, aside: &[Moved]) -> bool {
        let target = self.at(&offer.folder());
        if rename(&target, tmp).is_err() {
            return false;
        }
        let back = aside.iter().filter(|(path, at)| rename(at, path).is_ok());
        // With none of them there, the new one is better than nothing.
        back.count() > 0 || aside.is_empty() || rename(tmp, &target).is_err()
    }

    /// Removes the downloaded skins that nobody used for [`KEPT`], except those that are pinned.
    pub fn clean(&self) {
        if self.is_inert || !skins_dir(&self.user_dir).is_dir() {
            return;
        }
        let Ok(_lock) = self.lock(Duration::ZERO) else {
            return;
        };
        let is_old = |d: &Downloaded| {
            let used = fs::metadata(d.path.join(MARKER)).and_then(|m| m.modified());
            used.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT))
        };
        let mut gone = Vec::new();
        {
            let Ok(_turn) = turn(&self.user_dir) else {
                return;
            };
            // Nobody knows what is pinned when the settings cannot be read.
            let Ok(settings) = settings::read(&self.user_dir) else {
                return;
            };
            for old in downloaded(&self.user_dir) {
                let aside = self.tmp();
                if !settings.pins.contains_key(&old.name)
                    && is_old(&old)
                    && fs::rename(&old.path, &aside).is_ok()
                {
                    gone.push(aside);
                }
            }
        }
        for folder in gone {
            let _ = fs::remove_dir_all(folder);
        }
    }
}
