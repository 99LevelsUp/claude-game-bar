//! `vars`: a skin's lasting data and its user's parameters, one plain table.
//!
//! After scripts ran the bar compares the table with a copy of what it held before. What changed waits for
//! [`Script::take_edits`], whose caller keeps it on disk. The parameters are the keys that the
//! manifest declares; a value of another type does not stay in one. Every other key is the
//! script's own, and holds data only.
//!
//! After each reading the table holds exactly what is kept: a function is taken out of it, and a
//! variable that cannot be kept gets its last value back.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use mlua::{Function, Lua, Table, Value};

use super::budget::Budget;
use super::element;
use super::error::{MESSAGES, shortened};
use super::literal::{Key, Literal};
use super::{Script, Surface};

/// The most bytes that all of a skin's variables may take when they are written down.
pub const MOST: usize = 1 << 20;
/// The most entries that all of a skin's variables may have together: each variable is one, and so is
/// each entry of a table in it. A small one takes hundreds of bytes in memory and two in the file.
pub const ENTRIES: usize = 10_000;
/// How deep the tables in one variable may be, its own included.
pub const LEVELS: usize = 32;
/// What an entry takes at most in the file besides its key, twice, and its value: its two lines with
/// their tabs, equals signs and commas, and its time.
const ENTRY: usize = 64;
/// How many times the most that is kept may be read at once: what is refused was read too.
const READ: usize = 4;
/// How long reading may take; far more than what may be read needs.
const TIME: Duration = Duration::from_millis(200);

/// The type of a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Number,
    Text,
    Flag,
    Table,
}

impl ParamKind {
    fn name(self) -> &'static str {
        match self {
            ParamKind::Number => "a number",
            ParamKind::Text => "a string",
            ParamKind::Flag => "a boolean",
            ParamKind::Table => "a table",
        }
    }

    /// Whether `value` is of this type.
    pub fn has(self, value: &Literal) -> bool {
        matches!(
            (self, value),
            (ParamKind::Number, Literal::Number(_))
                | (ParamKind::Text, Literal::Text(_))
                | (ParamKind::Flag, Literal::Flag(_))
                | (ParamKind::Table, Literal::Table(_))
        )
    }
}

/// A variable that the skin's manifest declares.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub default: Option<Literal>,
}

/// What a skin starts with.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    pub params: Vec<Param>,
    pub stored: BTreeMap<Key, Literal>,
}

/// A variable that the script changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub key: Key,
    /// None when it was removed.
    pub value: Option<Literal>,
    /// When, on the clock of the frames.
    pub at: f64,
}

/// What variables take in the file, and how many entries they have.
#[derive(Clone, Copy, Default)]
struct Size {
    bytes: usize,
    entries: usize,
}

/// The most of both.
const ALL: Size = Size {
    bytes: MOST,
    entries: ENTRIES,
};

impl Size {
    /// The most that the variable `key` takes.
    fn of(key: &Key, value: &Literal) -> Size {
        Size {
            bytes: ENTRY + 2 * key.write().len() + value.write().len(),
            entries: 1 + value.entries(),
        }
    }

    fn add(&mut self, other: Size) {
        self.bytes += other.bytes;
        self.entries += other.entries;
    }

    fn take(&mut self, other: Size) {
        self.bytes -= other.bytes;
        self.entries -= other.entries;
    }
}

struct Kept {
    value: Literal,
    size: Size,
}

/// The variables as the bar last saw them.
pub(super) struct State {
    /// Finds the keys under which two tables differ.
    changed: Function,
    /// The table that the script has.
    table: Table,
    /// What the script's table held, as another one.
    copy: Table,
    params: Vec<Param>,
    /// The same as data, defaults too.
    kept: BTreeMap<Key, Kept>,
    /// The keys whose value is not only the default.
    stored: BTreeSet<Key>,
    /// What `kept` takes.
    size: Size,
    edits: BTreeMap<Key, Edit>,
    notices: Vec<String>,
    /// The notices that need no saying again.
    told: BTreeSet<String>,
}

fn key_of(value: &Value) -> Option<Key> {
    match value {
        Value::String(name) => Some(Key::Name(name.as_bytes().to_vec())),
        other => element::number(other).and_then(Key::number),
    }
}

fn key_to_lua(lua: &Lua, key: &Key) -> mlua::Result<Value> {
    Ok(match key {
        Key::Index(n) => Value::Number(*n as f64),
        Key::Name(name) => Value::String(lua.create_string(name)?),
    })
}

fn to_lua(lua: &Lua, literal: &Literal) -> mlua::Result<Value> {
    Ok(match literal {
        Literal::Flag(is) => Value::Boolean(*is),
        Literal::Number(n) => Value::Number(*n),
        Literal::Text(text) => Value::String(lua.create_string(text)?),
        Literal::Table(entries) => {
            let table = lua.create_table()?;
            for (key, value) in entries {
                table.raw_set(key_to_lua(lua, key)?, to_lua(lua, value)?)?;
            }
            Value::Table(table)
        }
    })
}

/// Something that is no data. It is left out, and the rest is kept.
#[derive(Clone, Copy)]
enum Skipped {
    Endless,
    Key,
    Kind(&'static str),
}

impl std::fmt::Display for Skipped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Skipped::Endless => f.write_str("a number that is not finite"),
            Skipped::Key => f.write_str(
                "a key that is neither a string nor a whole number between -2^53 and 2^53",
            ),
            Skipped::Kind(name) => write!(f, "a {name}"),
        }
    }
}

/// Why a variable is not kept at all.
#[derive(Clone, Copy)]
enum Refused {
    Loop,
    Deep,
    Large,
    /// There was too much to read before it.
    Late,
}

/// What the script wrote into a variable.
struct Read {
    /// None when it is no data.
    value: Option<Literal>,
    skipped: Option<Skipped>,
}

/// Reads values of the script as data. A table counts again wherever it is, and nothing is copied
/// that was not counted, so whatever the script made, memory and time have a limit.
struct Reader {
    /// The tables around the one being read.
    path: Vec<*const c_void>,
    /// What this variable may still have, and all that are read.
    left: Size,
    left_for_all: Size,
    /// A table can have room for far more entries than it has, and all of it is gone through.
    until: Instant,
    /// The first thing in this variable that is no data.
    skipped: Option<Skipped>,
}

impl Reader {
    fn new() -> Reader {
        Reader {
            path: Vec::new(),
            left: ALL,
            left_for_all: Size {
                bytes: READ * ALL.bytes,
                entries: READ * ALL.entries,
            },
            until: Instant::now() + TIME,
            skipped: None,
        }
    }

    fn spend(&mut self, bytes: usize, entries: usize) -> Result<(), Refused> {
        let rest = |left: Size| {
            Some(Size {
                bytes: left.bytes.checked_sub(bytes)?,
                entries: left.entries.checked_sub(entries)?,
            })
        };
        self.left = rest(self.left).ok_or(Refused::Large)?;
        self.left_for_all = rest(self.left_for_all).ok_or(Refused::Late)?;
        Ok(())
    }

    fn read(&mut self, value: &Value) -> Result<Read, Refused> {
        self.path.clear();
        self.skipped = None;
        self.left = ALL;
        self.spend(0, 1)?;
        let before = self.left_for_all;
        let value = self.data(value).inspect_err(|_| {
            // How far a table was read depends on the order of its entries, which is chance.
            if value.is_table() {
                self.left_for_all = Size {
                    bytes: before.bytes.saturating_sub(ALL.bytes),
                    entries: before.entries.saturating_sub(ALL.entries),
                };
            }
        })?;
        Ok(Read {
            value,
            skipped: self.skipped,
        })
    }

    fn text(&mut self, text: &mlua::LuaString) -> Result<Vec<u8>, Refused> {
        let text = text.as_bytes();
        self.spend(text.len(), 0)?;
        Ok(text.to_vec())
    }

    /// The value as data; None when it is none.
    fn data(&mut self, value: &Value) -> Result<Option<Literal>, Refused> {
        let skipped = match value {
            Value::Boolean(is) => return Ok(Some(Literal::Flag(*is))),
            Value::Integer(n) => return Ok(Some(Literal::Number(*n as f64))),
            Value::Number(n) if n.is_finite() => return Ok(Some(Literal::Number(*n))),
            Value::String(text) => return Ok(Some(Literal::Text(self.text(text)?))),
            Value::Table(table) => return self.table(table).map(Some),
            Value::Number(_) => Skipped::Endless,
            other => Skipped::Kind(other.type_name()),
        };
        self.skipped.get_or_insert(skipped);
        Ok(None)
    }

    fn table(&mut self, table: &Table) -> Result<Literal, Refused> {
        let id = table.to_pointer();
        if self.path.contains(&id) {
            return Err(Refused::Loop);
        }
        if self.path.len() == LEVELS {
            return Err(Refused::Deep);
        }
        if Instant::now() > self.until {
            return Err(Refused::Late);
        }
        self.path.push(id);
        let mut entries = BTreeMap::new();
        let mut refused = None;
        let _ = table.for_each::<Value, Value>(|key, value| {
            let entry = self.entry(&key, &value).map_err(|why| {
                refused = Some(why);
                mlua::Error::StackError
            })?;
            entries.extend(entry);
            Ok(())
        });
        self.path.pop();
        refused.map_or(Ok(Literal::Table(entries)), Err)
    }

    /// The entry as data; None when it is none.
    fn entry(&mut self, key: &Value, value: &Value) -> Result<Option<(Key, Literal)>, Refused> {
        self.spend(0, 1)?;
        let number = element::number(key).and_then(Key::number);
        if number.is_none() && !key.is_string() {
            self.skipped.get_or_insert(Skipped::Key);
            return Ok(None);
        }
        let Some(value) = self.data(value)? else {
            return Ok(None);
        };
        let key = match key {
            Value::String(name) => Some(Key::Name(self.text(name)?)),
            _ => number,
        };
        Ok(key.map(|key| (key, value)))
    }
}

impl State {
    /// The variables a skin starts with, and the table that holds them.
    pub fn new(lua: &Lua, changed: Function, vars: Vars) -> mlua::Result<(State, Table)> {
        let table = lua.create_table()?;
        let mut state = State {
            changed,
            table: table.clone(),
            copy: lua.create_table()?,
            params: vars.params,
            kept: BTreeMap::new(),
            stored: BTreeSet::new(),
            size: Size::default(),
            edits: BTreeMap::new(),
            notices: Vec::new(),
            told: BTreeSet::new(),
        };
        for (key, value) in vars.stored {
            if state.fits(&key, &value) {
                state.stored.insert(key.clone());
                state.put(lua, &key, Some(value))?;
            }
        }
        for param in state.params.clone() {
            let key = Key::from(param.name.as_str());
            if !state.kept.contains_key(&key) {
                state.put(lua, &key, param.default)?;
            }
        }
        Ok((state, table))
    }

    /// What another state would start with to have the same variables.
    pub fn vars(&self) -> Vars {
        let stored = self.kept.iter().filter(|(k, _)| self.stored.contains(k));
        let stored = stored.map(|(k, kept)| (k.clone(), kept.value.clone()));
        Vars {
            params: self.params.clone(),
            stored: stored.collect(),
        }
    }

    /// Takes on what `old` still had to hand over.
    pub fn go_on_from(&mut self, old: &State) {
        self.edits.clone_from(&old.edits);
        self.notices.clone_from(&old.notices);
    }

    fn param(&self, key: &Key) -> Option<&Param> {
        let is_it = |p: &&Param| matches!(key, Key::Name(name) if *name == p.name.as_bytes());
        self.params.iter().find(is_it)
    }

    fn default_of(&self, key: &Key) -> Option<Literal> {
        self.param(key)?.default.clone()
    }

    fn tell(&mut self, notice: String) {
        let notice = shortened(&notice);
        if self.told.len() < MESSAGES && !self.told.contains(notice) {
            self.told.insert(notice.into());
            self.notices.push(notice.into());
        }
    }

    fn tell_kind(&mut self, key: &Key, kind: ParamKind) {
        self.tell(format!("vars.{key} must be {}", kind.name()));
    }

    /// Whether `value` may be the variable `key`; says so when not.
    fn fits(&mut self, key: &Key, value: &Literal) -> bool {
        match self.param(key).map(|p| p.kind) {
            Some(kind) if !kind.has(value) => {
                self.tell_kind(key, kind);
                false
            }
            _ => true,
        }
    }

    /// Makes the copy of the table hold `value` too.
    fn copy(&mut self, lua: &Lua, key: &Key, value: Option<&Literal>) -> mlua::Result<()> {
        let copy = value.map(|value| to_lua(lua, value)).transpose()?;
        self.copy.raw_set(key_to_lua(lua, key)?, copy)
    }

    fn know(&mut self, key: &Key, value: Option<&Literal>) {
        if let Some(old) = self.kept.remove(key) {
            self.size.take(old.size);
        }
        if let Some(value) = value {
            let size = Size::of(key, value);
            self.size.add(size);
            let value = value.clone();
            self.kept.insert(key.clone(), Kept { value, size });
        }
    }

    /// Writes `value` into the table.
    fn put(&mut self, lua: &Lua, key: &Key, value: Option<Literal>) -> mlua::Result<()> {
        // First, for the state after one whose memory is full starts with what is known here.
        self.know(key, value.as_ref());
        let new = value.as_ref().map(|value| to_lua(lua, value)).transpose()?;
        // The script can have frozen it.
        self.table.set_readonly(false);
        self.table.raw_set(key_to_lua(lua, key)?, new)?;
        self.copy(lua, key, value.as_ref())
    }

    /// Makes the script's table hold what is known, whatever is in it.
    fn put_all_back(&self, lua: &Lua) -> mlua::Result<()> {
        self.table.clear()?;
        for (key, kept) in &self.kept {
            let value = to_lua(lua, &kept.value)?;
            self.table.raw_set(key_to_lua(lua, key)?, value)?;
        }
        Ok(())
    }

    /// What the variable `key` takes once `read`, which takes `size`, was taken in.
    fn size_after(&self, key: &Key, size: Size, read: Option<&Result<Read, Refused>>) -> Size {
        let param = self.param(key);
        match read.map(|read| read.as_ref().map(|read| &read.value)) {
            Some(Ok(Some(new))) if param.is_none_or(|p| p.kind.has(new)) => size,
            Some(_) => self.kept.get(key).map_or(Size::default(), |old| old.size),
            None => {
                let default = param.and_then(|p| p.default.as_ref());
                default.map_or(Size::default(), |value| Size::of(key, value))
            }
        }
    }

    /// Finds what the script changed until `now`.
    fn follow(&mut self, lua: &Lua, budget: &Budget, now: f64) -> mlua::Result<()> {
        // One name at a time, for mlua panics when it has to hold too many values.
        let names: Table = budget.run_own(|| self.changed.call((&self.table, &self.copy)))?;
        self.table.set_readonly(false);
        let mut names_of = Vec::new();
        let mut wrong = Vec::new();
        let mut bytes = 0;
        for i in 1..=names.raw_len() {
            let name: Value = names.raw_get(i)?;
            bytes += name.as_string().map_or(0, |s| s.as_bytes().len());
            // To choose among so many would take too long itself.
            if names.raw_len() > READ * ENTRIES || bytes > READ * MOST {
                self.tell("vars: too much changed at once, nothing of it is kept".into());
                return self.put_all_back(lua);
            }
            if name.as_string().is_some_and(|s| s.as_bytes().len() > MOST) {
                wrong.push((i, "vars: a key is too long"));
            } else if let Some(key) = key_of(&name) {
                let is_table = self.table.raw_get::<Value>(name)?.is_table();
                names_of.push((is_table, key, i));
            } else {
                wrong.push((
                    i,
                    "vars: a key is a string or a whole number between -2^53 and 2^53",
                ));
            }
        }
        for (i, notice) in wrong {
            self.tell(notice.into());
            self.table.raw_set(names.raw_get::<Value>(i)?, Value::Nil)?;
        }
        // When there is too much to read, which of it is read must not depend on chance, and plain
        // values must not wait for large tables.
        names_of.sort();
        let mut reader = Reader::new();
        let mut found = Vec::new();
        for (_, key, i) in names_of {
            let old = self.kept.get(&key).map_or(Size::default(), |old| old.size);
            let value: Value = self.table.raw_get(names.raw_get::<Value>(i)?)?;
            let mut size = Size::default();
            let read = (!value.is_nil()).then(|| {
                let read = reader.read(&value)?;
                size = read.value.as_ref().map_or(size, |new| Size::of(&key, new));
                // One from the file can be over the limit, and may become smaller.
                if size.bytes > old.bytes.max(MOST) {
                    return Err(Refused::Large);
                }
                Ok(read)
            });
            let is_larger = size.bytes > old.bytes || size.entries > old.entries;
            let growth = size.bytes as i64 - old.bytes as i64;
            found.push(((is_larger, growth, key), size, read));
        }
        // Together they may fit where one of them alone does not.
        let mut all = self.size;
        for ((_, _, key), _, _) in &found {
            all.take(self.kept.get(key).map_or(Size::default(), |old| old.size));
        }
        for ((_, _, key), size, read) in &found {
            all.add(self.size_after(key, *size, read.as_ref()));
        }
        let do_all_fit =
            all.bytes <= self.size.bytes.max(MOST) && all.entries <= self.size.entries.max(ENTRIES);
        // Else what is gone or became smaller comes first and makes room for the others.
        found.sort_by(|a, b| a.0.cmp(&b.0));
        for ((_, _, key), size, read) in found {
            if let Some(read) = read {
                self.change(lua, &key, (size, do_all_fit), read, now)?;
                continue;
            }
            if self.stored.remove(&key) {
                self.note(&key, None, now);
            }
            let default = self.default_of(&key);
            self.put(lua, &key, default)?;
        }
        self.forget();
        Ok(())
    }

    /// Forgets the oldest removals when there are more than the file would hold: ever new variables
    /// that come and go would pile up.
    fn forget(&mut self) {
        let removed = self.edits.values().filter(|e| e.value.is_none());
        let mut removed: Vec<_> = removed.map(|e| (e.at, &e.key)).collect();
        let length = |key: &Key| match key {
            Key::Name(name) => name.len(),
            Key::Index(_) => 0,
        };
        let mut bytes: usize = removed.iter().map(|(_, key)| length(key)).sum();
        let mut count = removed.len();
        if bytes <= MOST && count <= ENTRIES {
            return;
        }
        removed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut gone = Vec::new();
        for (_, key) in removed {
            if bytes <= MOST && count <= ENTRIES {
                break;
            }
            bytes -= length(key);
            count -= 1;
            gone.push(key.clone());
        }
        for key in gone {
            self.edits.remove(&key);
        }
    }

    fn note(&mut self, key: &Key, value: Option<Literal>, now: f64) {
        let edit = Edit {
            key: key.clone(),
            value,
            at: now,
        };
        self.edits.insert(key.clone(), edit);
    }

    /// Takes in what the script wrote into the variable `key`, or puts back what was there. With its
    /// size comes whether there is room for sure.
    fn change(
        &mut self,
        lua: &Lua,
        key: &Key,
        (size, does_fit): (Size, bool),
        read: Result<Read, Refused>,
        now: f64,
    ) -> mlua::Result<()> {
        let old = self.kept.get(key);
        let before = old.map_or(Size::default(), |old| old.size);
        let old = old.map(|old| old.value.clone());
        let read = match read {
            Ok(read) => read,
            Err(why) => {
                self.tell(match why {
                    Refused::Loop => format!("vars.{key}: a table that holds itself is not kept"),
                    Refused::Deep => {
                        format!("vars.{key}: a table more than {LEVELS} levels deep is not kept")
                    }
                    Refused::Large => format!("vars.{key} is not kept: it is too large"),
                    Refused::Late => format!("vars.{key} is not kept: too much changed at once"),
                });
                return self.put(lua, key, old);
            }
        };
        // With what others wrote they can be over the limit; what makes them smaller is welcome.
        let is_over = |all: usize, before: usize, new: usize, most: usize| {
            new > before && all - before + new > most
        };
        let over = if does_fit {
            None
        } else if is_over(self.size.bytes, before.bytes, size.bytes, MOST) {
            Some(format!("{MOST} bytes"))
        } else if is_over(self.size.entries, before.entries, size.entries, ENTRIES) {
            Some(format!("{ENTRIES} entries"))
        } else {
            None
        };
        if let Some(over) = over {
            self.tell(format!(
                "vars.{key} is not kept: all of them would be over {over}"
            ));
            return self.put(lua, key, old);
        }
        if let Some(what) = read.skipped {
            self.tell(format!("vars.{key}: {what} is not kept"));
        }
        let is_right = match (&read.value, self.param(key).map(|p| p.kind)) {
            (Some(new), _) => self.fits(key, new),
            (None, Some(kind)) => {
                self.tell_kind(key, kind);
                false
            }
            (None, None) => false,
        };
        let Some(new) = read.value.filter(|_| is_right) else {
            return self.put(lua, key, old);
        };
        if old.as_ref() != Some(&new) {
            self.stored.insert(key.clone());
            self.note(key, Some(new.clone()), now);
        }
        if read.skipped.is_some() {
            return self.put(lua, key, Some(new));
        }
        self.know(key, Some(&new));
        self.copy(lua, key, Some(&new))
    }

    /// Takes in what other processes changed. Returns whether anything is new here.
    fn take_over(
        &mut self,
        lua: &Lua,
        changes: BTreeMap<Key, Option<Literal>>,
    ) -> mlua::Result<bool> {
        let mut result = Ok(false);
        for (key, value) in changes {
            if self.edits.contains_key(&key) {
                continue;
            }
            let value = value.filter(|value| self.fits(&key, value));
            if value.is_some() {
                self.stored.insert(key.clone());
            } else {
                self.stored.remove(&key);
            }
            let value = value.or_else(|| self.default_of(&key));
            if self.kept.get(&key).map(|kept| &kept.value) != value.as_ref() {
                // The others are kept even when this one does not fit the memory.
                let put = self.put(lua, &key, value);
                result = result.and(put.map(|()| true));
            }
        }
        result
    }
}

impl Script {
    /// Takes in what the scripts did to `vars` since the last time; `is_all` even when none ran.
    pub(super) fn follow_vars(&self, is_all: bool) {
        if !self.shared.are_vars_touched.replace(false) && !is_all {
            return;
        }
        // What the table holds after the memory was full cannot be trusted.
        if self.is_full() {
            return;
        }
        let start = Instant::now();
        let now = self.times.get().map_or(0.0, |(_, now)| now);
        let mut state = self.vars.borrow_mut();
        let globals = self.lua.globals();
        let is_ours = |v: Value| v.to_pointer() == state.table.to_pointer();
        if !globals.raw_get("vars").is_ok_and(is_ours) {
            state.tell("vars cannot be replaced, only its keys".into());
            let _ = globals.raw_set("vars", &state.table);
        }
        // When this fails, the next time finds the rest.
        if state.follow(&self.lua, &self.budget, now).is_err() {
            self.shared.are_vars_touched.set(true);
        }
        self.budget.charge(start.elapsed());
    }

    /// What the script changed in `vars` since the last call.
    pub fn take_edits(&self) -> Vec<Edit> {
        self.follow_vars(true);
        let edits = std::mem::take(&mut self.vars.borrow_mut().edits);
        edits.into_values().collect()
    }

    /// Takes in what others changed in the skin's variables, a removed one as None. The script's
    /// own changes since the last [`Script::take_edits`] stay. Every surface is built again when
    /// something is new.
    pub fn take_over(&self, changes: BTreeMap<Key, Option<Literal>>) {
        self.follow_vars(true);
        let taken = self.vars.borrow_mut().take_over(&self.lua, changes);
        if taken.unwrap_or(true) {
            self.shared.asked.borrow_mut().extend(Surface::ALL);
        }
    }

    /// What the user should know of the skin's variables, each once.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut self.vars.borrow_mut().notices)
    }
}
