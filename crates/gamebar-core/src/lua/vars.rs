//! `vars`: a skin's lasting data and its user's parameters, one plain table.
//!
//! After scripts ran the bar compares the table with a copy of what it held before. What changed waits for
//! [`Script::take_edits`], whose caller keeps it on disk. The parameters are the keys that the
//! manifest declares; a value of another type does not stay in one. Every other key is the
//! script's own, and holds data only.
//!
//! After each reading the table holds exactly what is kept: a function is taken out of it, and a
//! variable that cannot be kept gets its last value back.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Instant;

use mlua::{Function, Lua, Table, Value};

use super::budget::Budget;
use super::element;
use super::error::{MESSAGES, shortened};
use super::literal::{Key, Literal, number_size, text_size};
use super::{Script, Surface};

/// The most bytes that all of a skin's variables may take when they are written down.
pub const MOST: usize = 1 << 20;
/// How deep the tables in one variable may be, its own included.
pub const LEVELS: usize = 32;
/// The bytes a table counts for. Written it can take fewer, but many small ones take long to read.
const TABLE: usize = 64;
/// What is around a key and a value when they are written: brackets, an equals sign and a comma.
const AROUND: usize = 7;
/// What an entry takes besides its key, twice, and its value.
const ENTRY: usize = 64;
/// `false`, which is what an entry that is left out counts for too.
const FLAG: usize = 5;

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
    kept: BTreeMap<Key, Literal>,
    /// The keys whose value is not only the default.
    stored: BTreeSet<Key>,
    /// The bytes that `kept` takes.
    size: usize,
    edits: BTreeMap<Key, Edit>,
    notices: Vec<String>,
    /// The notices that need no saying again.
    told: BTreeSet<String>,
}

fn key_size(key: &Key) -> usize {
    match key {
        Key::Index(n) => number_size(*n as f64),
        Key::Name(name) => text_size(name),
    }
}

/// What an entry of a table takes besides its value, when `next` is the number that needs no key.
fn price(key: &Key, next: i64) -> usize {
    match key {
        Key::Index(n) if *n == next => 2,
        _ => AROUND + key_size(key),
    }
}

/// The most bytes that `value` takes when written.
fn size_of(value: &Literal) -> usize {
    match value {
        Literal::Flag(_) => FLAG,
        Literal::Number(n) => number_size(*n),
        Literal::Text(text) => text_size(text),
        Literal::Table(entries) => {
            let mut next = 1;
            let size = |(key, value): (&Key, &Literal)| {
                let size = price(key, next) + size_of(value);
                next += i64::from(*key == Key::Index(next));
                size
            };
            TABLE + entries.iter().map(size).sum::<usize>()
        }
    }
}

/// What the variable `key` takes whose value takes `size`.
fn entry_size(key: &Key, size: usize) -> usize {
    ENTRY + 2 * key_size(key) + size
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
            Skipped::Key => f.write_str("a key that is neither a string nor a whole number"),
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
}

/// What a value would be as data.
#[derive(Clone, Copy)]
struct Extent {
    /// The most bytes it takes when written.
    size: usize,
    /// How many tables lie in each other.
    height: usize,
    skipped: Option<Skipped>,
}

/// What is known of a table.
enum Known {
    All(Extent),
    /// It is at least so high; the rest was not looked at.
    Height(usize),
    Refused(Refused),
}

/// Reads values of the script as data. However often a table is in them, it is gone through once
/// and its data written out only for what is kept, so all of it takes no longer than the script's
/// memory and the variables are large. The values must not change or be freed meanwhile.
#[derive(Default)]
struct Reader {
    /// The tables around the one being read.
    path: Vec<*const c_void>,
    tables: HashMap<*const c_void, Known>,
    texts: HashMap<*const c_void, usize>,
    entries: HashMap<*const c_void, Rc<[(Key, Value)]>>,
}

impl Reader {
    fn text_size(&mut self, text: &mlua::LuaString) -> usize {
        let size = self.texts.entry(text.to_pointer());
        *size.or_insert_with(|| text_size(&text.as_bytes()))
    }

    fn extent(&mut self, value: &Value) -> Result<Extent, Refused> {
        let of = |size, skipped| Extent {
            size,
            height: 0,
            skipped,
        };
        Ok(match value {
            Value::Boolean(_) => of(FLAG, None),
            Value::Integer(n) => of(number_size(*n as f64), None),
            Value::Number(n) if n.is_finite() => of(number_size(*n), None),
            Value::Number(_) => of(FLAG, Some(Skipped::Endless)),
            Value::String(text) => of(self.text_size(text), None),
            Value::Table(table) => return self.table_extent(table),
            other => of(FLAG, Some(Skipped::Kind(other.type_name()))),
        })
    }

    fn table_extent(&mut self, table: &Table) -> Result<Extent, Refused> {
        let id = table.to_pointer();
        let around = self.path.len();
        if self.path.contains(&id) {
            return Err(Refused::Loop);
        }
        match self.tables.get(&id) {
            Some(Known::Refused(why)) => return Err(*why),
            Some(Known::All(Extent { height, .. }) | Known::Height(height))
                if around + height > LEVELS =>
            {
                return Err(Refused::Deep);
            }
            Some(Known::All(extent)) => return Ok(*extent),
            _ if around == LEVELS => return Err(Refused::Deep),
            _ => {}
        }
        self.path.push(id);
        let mut all = Extent {
            size: TABLE,
            height: 1,
            skipped: None,
        };
        let mut refused = None;
        let mut next = 1;
        let _ = table.for_each::<Value, Value>(|key, value| {
            let number = element::number(&key).and_then(Key::number);
            let price = match (&key, &number) {
                (Value::String(name), _) => AROUND + self.text_size(name),
                (_, Some(key)) => price(key, next),
                _ => {
                    all.skipped = all.skipped.or(Some(Skipped::Key));
                    return Ok(());
                }
            };
            let inner = self.extent(&value).and_then(|inner| {
                all.size += price + inner.size;
                // After one that is left out the others need their keys.
                let is_left_out = inner.height == 0 && inner.skipped.is_some();
                next += i64::from(number == Some(Key::Index(next)) && !is_left_out);
                all.height = all.height.max(1 + inner.height);
                all.skipped = all.skipped.or(inner.skipped);
                if all.size > MOST {
                    Err(Refused::Large)
                } else {
                    Ok(())
                }
            });
            inner.map_err(|why| {
                refused = Some(why);
                mlua::Error::StackError
            })
        });
        self.path.pop();
        let known = match refused {
            None => Known::All(all),
            // Less deep in another table, it may do.
            Some(Refused::Deep) => Known::Height(LEVELS + 1 - around),
            Some(why) => Known::Refused(why),
        };
        self.tables.insert(id, known);
        refused.map_or(Ok(all), Err)
    }

    /// The data in a value whose extent is known, without what is none.
    fn read(&mut self, value: &Value) -> Option<Literal> {
        Some(match value {
            Value::Boolean(is) => Literal::Flag(*is),
            Value::Integer(n) => Literal::Number(*n as f64),
            Value::Number(n) if n.is_finite() => Literal::Number(*n),
            Value::String(text) => Literal::Text(text.as_bytes().to_vec()),
            Value::Table(table) => {
                let id = table.to_pointer();
                let entries = self.entries.entry(id).or_insert_with(|| {
                    let mut entries = Vec::new();
                    let _ = table.for_each::<Value, Value>(|key, value| {
                        entries.extend(key_of(&key).map(|key| (key, value)));
                        Ok(())
                    });
                    entries.into()
                });
                let entries = Rc::clone(entries);
                let read = |(key, value): &(Key, Value)| Some((key.clone(), self.read(value)?));
                Literal::Table(entries.iter().filter_map(read).collect())
            }
            _ => return None,
        })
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
            size: 0,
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
        Vars {
            params: self.params.clone(),
            stored: stored.map(|(k, v)| (k.clone(), v.clone())).collect(),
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

    /// Notes that the table holds `value` now.
    fn keep(&mut self, lua: &Lua, key: &Key, value: Option<Literal>) -> mlua::Result<()> {
        self.know(key, value.as_ref());
        let copy = value.as_ref().map(|value| to_lua(lua, value)).transpose()?;
        self.copy.raw_set(key_to_lua(lua, key)?, copy)
    }

    fn know(&mut self, key: &Key, value: Option<&Literal>) {
        if let Some(old) = self.kept.remove(key) {
            self.size -= entry_size(key, size_of(&old));
        }
        if let Some(value) = value {
            self.size += entry_size(key, size_of(value));
            self.kept.insert(key.clone(), value.clone());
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
        self.keep(lua, key, value)
    }

    /// Finds what the script changed until `now`.
    fn follow(&mut self, lua: &Lua, budget: &Budget, now: f64) -> mlua::Result<()> {
        let names: Vec<Value> = budget.run_own(|| self.changed.call((&self.table, &self.copy)))?;
        self.table.set_readonly(false);
        let mut found = Vec::new();
        for name in names {
            if name.as_string().is_some_and(|s| s.as_bytes().len() > MOST) {
                self.tell("vars: a key is too long".into());
                self.table.raw_set(name, Value::Nil)?;
            } else if let Some(key) = key_of(&name) {
                found.push((key, self.table.raw_get::<Value>(name)?));
            } else {
                self.tell("vars: a key is a string or a whole number".into());
                self.table.raw_set(name, Value::Nil)?;
            }
        }
        // What is gone or became smaller comes first and makes room for the others.
        let mut reader = Reader::default();
        let more = |(key, value): (Key, Value)| {
            let extent = reader.extent(&value);
            let size = match extent {
                Ok(extent) if !value.is_nil() => extent.size as i64,
                _ => 0,
            };
            let old = self.kept.get(&key).map_or(0, size_of) as i64;
            (size - old, key, value, extent)
        };
        let mut found: Vec<_> = found.into_iter().map(more).collect();
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        for (_, key, value, extent) in &found {
            if !value.is_nil() {
                self.change(lua, key, value, *extent, &mut reader, now)?;
                continue;
            }
            if self.stored.remove(key) {
                self.note(key, None, now);
            }
            let default = self.default_of(key);
            self.put(lua, key, default)?;
        }
        Ok(())
    }

    fn note(&mut self, key: &Key, value: Option<Literal>, now: f64) {
        let edit = Edit {
            key: key.clone(),
            value,
            at: now,
        };
        self.edits.insert(key.clone(), edit);
    }

    /// Takes in `value`, which the script wrote into the variable `key`, or puts back what was there.
    fn change(
        &mut self,
        lua: &Lua,
        key: &Key,
        value: &Value,
        extent: Result<Extent, Refused>,
        reader: &mut Reader,
        now: f64,
    ) -> mlua::Result<()> {
        let old = self.kept.get(key).cloned();
        let extent = match extent {
            Ok(extent) => extent,
            Err(why) => {
                self.tell(match why {
                    Refused::Loop => format!("vars.{key}: a table that holds itself is not kept"),
                    Refused::Deep => {
                        format!("vars.{key}: a table more than {LEVELS} levels deep is not kept")
                    }
                    Refused::Large => format!("vars.{key} is not kept: it is too large"),
                });
                return self.put(lua, key, old);
            }
        };
        let before = old.as_ref().map_or(0, |old| entry_size(key, size_of(old)));
        let size = entry_size(key, extent.size);
        // With what others wrote they can be over the limit; what makes them smaller is welcome.
        if size > before && self.size - before + size > MOST {
            self.tell(if size > MOST {
                format!("vars.{key} is not kept: it is too large")
            } else {
                format!("vars.{key} is not kept: all of them would be over {MOST} bytes")
            });
            return self.put(lua, key, old);
        }
        if let Some(what) = extent.skipped {
            self.tell(format!("vars.{key}: {what} is not kept"));
        }
        let new = reader.read(value);
        let is_right = match (&new, self.param(key).map(|p| p.kind)) {
            (Some(new), _) => self.fits(key, new),
            (None, Some(kind)) => {
                self.tell_kind(key, kind);
                false
            }
            (None, None) => false,
        };
        let Some(new) = new.filter(|_| is_right) else {
            return self.put(lua, key, old);
        };
        if old.as_ref() != Some(&new) {
            self.stored.insert(key.clone());
            self.note(key, Some(new.clone()), now);
        }
        if extent.skipped.is_some() {
            return self.put(lua, key, Some(new));
        }
        self.keep(lua, key, Some(new))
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
            if self.kept.get(&key) != value.as_ref() {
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
