//! The bar's own settings: `settings.toml` in the user directory, which every session shares and the
//! user may edit.
//!
//! A change takes the lock beside the file, reads the file again and replaces it with only its own
//! entry changed, so comments and everything else stay as they are. A file that cannot be read is
//! never touched, and a session that runs keeps the settings it has until it can be. A file that is
//! gone counts only when two looks in a row do not find it: an editor may be in the middle of saving.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::skin_manifest::toml;
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, Value};

use crate::files::write_atomic;
use crate::fsx::read_file;
use crate::lock::FileLock;
use crate::skins::source::Source;

const FILE: &str = "settings.toml";
/// The lock of whoever changes them.
pub const LOCK: &str = "settings.lock";
/// The table of the glyph sets that are switched off, by the terminal's name.
const GLYPHS_OFF: &str = "glyphs_off";
/// The largest file that is read or written.
const MOST: usize = 1024 * 1024;
/// How the names of the files begin that say what the user was told already.
pub const TOLD: &str = ".told-";
/// How long a change waits for another process.
const WAIT: Duration = Duration::from_secs(1);

/// What the user chose; an entry that is missing or of the wrong type counts as not there.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The skin of every session that names none itself.
    pub skin: Option<String>,
    /// Where skins are looked for; what names no repository is left out.
    pub sources: Vec<Source>,
    /// The skins that stay as they are, each with its version.
    pub pins: BTreeMap<String, String>,
    /// Whether newer versions of the others are installed.
    pub auto_update: bool,
    /// The glyph sets that each terminal draws, by its name. The file names those that are
    /// switched off, so a set that a later version adds is on.
    pub glyphs: BTreeMap<String, GlyphSets>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            skin: None,
            sources: Vec::new(),
            pins: BTreeMap::new(),
            auto_update: true,
            glyphs: BTreeMap::new(),
        }
    }
}

impl Settings {
    fn of(doc: &DocumentMut) -> Settings {
        let text = |key: &str| doc.get(key).and_then(Item::as_str).map(str::to_owned);
        let sources = doc.get("sources").and_then(Item::as_array);
        let sources = sources.into_iter().flatten().filter_map(Value::as_str);
        let entries = |key: &str| {
            let table = doc.get(key).and_then(Item::as_table_like);
            table.into_iter().flat_map(|table| table.iter())
        };
        // A version that is no text pins the skin all the same.
        let pin = |(name, version): (&str, &Item)| {
            let version = version.as_str().unwrap_or_default();
            (name.to_owned(), version.to_owned())
        };
        let sets = |(terminal, off): (&str, &Item)| {
            let names = off.as_array()?.iter().filter_map(Value::as_str);
            let off = GlyphSets::named(&names.collect::<Vec<_>>().join(" "));
            let all = GlyphSets::all();
            let left = off.map_or(Some(all), |off| all.without(off))?;
            Some((terminal.to_owned(), left))
        };
        Settings {
            skin: text("skin"),
            sources: sources.filter_map(Source::parse).collect(),
            pins: entries("pins").map(pin).collect(),
            auto_update: doc.get("auto_update").and_then(Item::as_bool) != Some(false),
            glyphs: entries(GLYPHS_OFF).filter_map(sets).collect(),
        }
    }
}

/// The text of the file in `dir`, None when there is none.
fn text(dir: &Path) -> Result<Option<String>, String> {
    let bytes = match read_file(&dir.join(FILE), MOST) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if bytes.len() > MOST {
        return Err(format!("it is over {MOST} bytes"));
    }
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    Ok(Some(text))
}

/// Whether the entry `value` names `source`, however it is written.
fn names(value: &Value, source: &Source) -> bool {
    value.as_str().and_then(Source::parse).as_ref() == Some(source)
}

/// The settings as one session sees them.
pub struct SettingsFile {
    dir: PathBuf,
    settings: Settings,
    /// The text that was last looked at.
    last: Option<String>,
    /// Whether the last look did not find a file that was there before.
    is_missing: bool,
    warned: Option<String>,
}

impl SettingsFile {
    /// The settings in the user directory `dir`, which need not exist.
    pub fn new(dir: PathBuf) -> SettingsFile {
        SettingsFile {
            dir,
            settings: Settings::default(),
            last: None,
            is_missing: false,
            warned: None,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Reads the file again. Returns what is wrong with it, once for as long as it lasts.
    pub fn look(&mut self) -> Option<String> {
        match self.read() {
            Ok(()) => {
                self.warned = None;
                None
            }
            Err(why) => {
                let path = self.dir.join(FILE);
                let warning = format!("{} is not used: {why}", path.display());
                let is_new = self.warned.as_ref() != Some(&warning);
                self.warned = Some(warning.clone());
                is_new.then_some(warning)
            }
        }
    }

    fn read(&mut self) -> Result<(), String> {
        let text = text(&self.dir)?;
        let was_missing = std::mem::replace(&mut self.is_missing, text.is_none());
        let Some(text) = text else {
            if was_missing {
                self.settings = Settings::default();
                self.last = None;
            }
            return Ok(());
        };
        if self.last.as_ref() != Some(&text) {
            self.settings = Settings::of(&toml(&text)?);
            self.last = Some(text);
        }
        Ok(())
    }
}

/// The settings in the user directory `dir` as they are now.
pub fn read(dir: &Path) -> Result<Settings, String> {
    let text = text(dir).and_then(|text| toml(&text.unwrap_or_default()));
    let failed = |why| format!("{} is not used: {why}", dir.join(FILE).display());
    text.map(|doc| Settings::of(&doc)).map_err(failed)
}

/// Adds `source`, unless it is there.
pub fn add_source(dir: &Path, source: &Source) -> Result<(), String> {
    change(dir, |doc| {
        if doc.get("sources").and_then(Item::as_array).is_none() {
            doc["sources"] = Item::Value(Array::new().into());
        }
        let sources = doc["sources"].as_array_mut().expect("it was put there");
        if !sources.iter().any(|v| names(v, source)) {
            sources.push(source.as_str());
        }
    })
}

pub fn remove_source(dir: &Path, source: &Source) -> Result<(), String> {
    change(dir, |doc| {
        if let Some(sources) = doc.get_mut("sources").and_then(Item::as_array_mut) {
            sources.retain(|v| !names(v, source));
        }
    })
}

/// The table `key`, made anew when there is none.
fn table_in<'a>(doc: &'a mut DocumentMut, key: &str) -> &'a mut dyn TableLike {
    if !doc.get(key).is_some_and(Item::is_table_like) {
        doc[key] = Item::Table(Table::new());
    }
    doc[key].as_table_like_mut().expect("it was put there")
}

/// Pins the skin `name` to `version`, or to none.
pub fn pin(dir: &Path, name: &str, version: Option<&str>) -> Result<(), String> {
    change(dir, |doc| {
        let pins = table_in(doc, "pins");
        match version {
            Some(version) => pins.insert(name, Item::Value(version.into())),
            None => pins.remove(name),
        };
    })
}

/// Changes by `edit` which glyph sets `terminal` draws. That gets the sets chosen so far; when it
/// answers None, nothing is chosen for the terminal any more.
pub fn choose_glyphs(
    dir: &Path,
    terminal: &str,
    edit: impl FnOnce(Option<GlyphSets>) -> Result<Option<GlyphSets>, String>,
) -> Result<(), String> {
    let mut refused = Ok(());
    change(dir, |doc| {
        match edit(Settings::of(doc).glyphs.get(terminal).copied()) {
            Ok(Some(sets)) => {
                let off = GlyphSets::all().without(sets);
                let mut names: Array = off.into_iter().flat_map(GlyphSets::names).collect();
                let table = table_in(doc, GLYPHS_OFF);
                let old = table.get(terminal).and_then(Item::as_array);
                // A newer version may have switched off a set that this one does not know.
                let unknown = old.into_iter().flatten().filter_map(Value::as_str);
                names.extend(unknown.filter(|name| GlyphSets::named(name).is_none()));
                table.insert(terminal, Item::Value(names.into()));
            }
            Ok(None) => {
                if let Some(glyphs) = doc.get_mut(GLYPHS_OFF).and_then(Item::as_table_like_mut) {
                    glyphs.remove(terminal);
                }
            }
            Err(why) => refused = Err(why),
        }
    })?;
    refused
}

/// Notes in the user directory `dir` that the user is told of `what`. Answers whether this is the
/// first time, for one session only of all that ask.
pub fn note_told(dir: &Path, what: &str) -> bool {
    fs::File::create_new(dir.join(format!("{TOLD}{what}"))).is_ok()
}

/// Sets the entry `key`; a comment beside its old value stays.
pub fn put(doc: &mut DocumentMut, key: &str, value: impl Into<Value>) {
    let mut value = value.into();
    if let Some(old) = doc.get(key).and_then(Item::as_value) {
        *value.decor_mut() = old.decor().clone();
    }
    doc[key] = Item::Value(value);
}

/// Changes the settings in the user directory `dir` by `edit`, which sets values with [`put`]: one
/// assigned directly loses the comment beside it.
pub fn change(dir: &Path, edit: impl FnOnce(&mut DocumentMut)) -> Result<(), String> {
    let failed = |why: String| format!("{} is not changed: {why}", dir.join(FILE).display());
    let io_failed = |e: io::Error| failed(e.to_string());
    fs::create_dir_all(dir).map_err(io_failed)?;
    let _lock = FileLock::acquire(&dir.join(LOCK), WAIT).map_err(io_failed)?;
    let old = text(dir).map_err(failed)?.unwrap_or_default();
    let mut doc = toml(&old).map_err(failed)?;
    edit(&mut doc);
    let new = doc.to_string();
    if new.len() > MOST {
        return Err(failed(format!("it would be over {MOST} bytes")));
    }
    if new != old {
        write_atomic(&dir.join(FILE), &new).map_err(io_failed)?;
    }
    Ok(())
}
