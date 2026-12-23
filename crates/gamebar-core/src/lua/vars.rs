//! `vars`: a skin's lasting data and its user's parameters, one plain table.
//!
//! After scripts ran the bar compares the table with a copy of what it held before. What changed waits for
//! [`Script::take_edits`], whose caller keeps it on disk. The parameters are the keys that the
//! manifest declares; a value of another type does not stay in one. Every other key is the
//! script's own, and holds data only.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::time::Instant;

use mlua::{Function, Lua, Table, Value};

use super::budget::Budget;
use super::element;
use super::error::{MESSAGES, shortened};
use super::literal::{Key, Literal};
use super::{Script, Surface};

/// The most bytes that all of a skin's variables may take when they are written down.
pub const MOST: usize = 1 << 20;
/// The most bytes read of the changed ones at once; the next frame goes on with the others.
const PASS: usize = 2 * MOST;
/// How deep the tables in one variable may be, its own included.
pub const LEVELS: usize = 32;
/// The bytes a table counts for. Written it can take fewer, but many small ones take long to read.
const TABLE: usize = 64;
/// The seconds after which a variable that was not kept whole is looked at again.
const AGAIN: f64 = 1.0;
/// What an entry takes besides its key, twice, and its value.
const ENTRY: usize = 64;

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
    /// The variables that were not kept whole, which differ from the copy ever after, and when
    /// they are looked at again.
    refused: BTreeMap<Key, f64>,
    /// The changed variables that no pass has read yet, and when they were found.
    waiting: BTreeMap<Key, f64>,
    /// The notices that need no saying again.
    told: BTreeSet<String>,
}

fn entry_size(key: &Key, value: &Literal) -> usize {
    let name = match key {
        Key::Index(_) => 16,
        Key::Name(name) => 4 * name.len(),
    };
    ENTRY + 2 * name + value.write(0).len()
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

/// The fewest bytes a value takes when written, with what is between two of them.
const LEAST: usize = 4;

/// Takes the data out of a value.
struct Taker {
    /// The tables around the one being read.
    path: Vec<*const c_void>,
    /// The bytes that may still come.
    room: usize,
    /// Something that is no data and was left out.
    skipped: Option<String>,
}

/// The value is larger than all variables may be.
struct TooLarge;

impl Taker {
    fn skip(&mut self, what: impl Into<String>) -> Result<Option<Literal>, TooLarge> {
        self.skipped.get_or_insert(what.into());
        Ok(None)
    }

    fn pay(&mut self, bytes: usize) -> Result<(), TooLarge> {
        self.room = self.room.checked_sub(bytes).ok_or(TooLarge)?;
        Ok(())
    }

    fn take(&mut self, value: &Value) -> Result<Option<Literal>, TooLarge> {
        self.pay(LEAST)?;
        Ok(Some(match value {
            Value::Boolean(is) => Literal::Flag(*is),
            Value::Integer(n) => Literal::Number(*n as f64),
            Value::Number(n) if n.is_finite() => Literal::Number(*n),
            Value::Number(_) => return self.skip("a number that is not finite"),
            Value::String(text) => {
                let text = text.as_bytes();
                self.pay(text.len())?;
                Literal::Text(text.to_vec())
            }
            Value::Table(table) if self.path.contains(&table.to_pointer()) => {
                return self.skip("a table that holds itself");
            }
            Value::Table(_) if self.path.len() == LEVELS => {
                return self.skip(format!("a table more than {LEVELS} levels deep"));
            }
            Value::Table(table) => {
                self.pay(TABLE)?;
                self.path.push(table.to_pointer());
                let entries = self.entries(table);
                self.path.pop();
                Literal::Table(entries?)
            }
            other => return self.skip(format!("a {}", other.type_name())),
        }))
    }

    fn entries(&mut self, table: &Table) -> Result<BTreeMap<Key, Literal>, TooLarge> {
        let mut entries = BTreeMap::new();
        let mut is_too_large = false;
        let _ = table.for_each::<Value, Value>(|key, value| {
            let size = key.as_string().map_or(0, |key| key.as_bytes().len());
            let key = self.pay(size).map(|()| key_of(&key));
            let taken = match key {
                Err(TooLarge) => Err(TooLarge),
                Ok(Some(key)) => self.take(&value).map(|value| Some(key).zip(value)),
                // Reading it takes as long as another, so it is not for nothing.
                Ok(None) => self.pay(LEAST).and_then(|()| {
                    self.skip("a key that is neither a string nor a whole number")
                        .map(|_| None)
                }),
            };
            match taken {
                Ok(entry) => {
                    entries.extend(entry);
                    Ok(())
                }
                Err(TooLarge) => {
                    is_too_large = true;
                    Err(mlua::Error::StackError)
                }
            }
        });
        if is_too_large {
            return Err(TooLarge);
        }
        Ok(entries)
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
            refused: BTreeMap::new(),
            waiting: BTreeMap::new(),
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
            self.size -= entry_size(key, &old);
        }
        if let Some(value) = value {
            self.size += entry_size(key, value);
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

    /// Finds what the script changed until `now`; `is_all` with what was not kept a moment ago.
    /// Returns whether there is more than one pass takes in.
    fn follow(&mut self, lua: &Lua, budget: &Budget, now: f64, is_all: bool) -> mlua::Result<bool> {
        let found: Vec<Value> = budget.run_own(|| self.changed.call((&self.table, &self.copy)))?;
        let mut keys = BTreeMap::new();
        for name in found {
            if name.as_string().is_some_and(|s| s.as_bytes().len() > MOST) {
                self.tell("vars: a key is too long".into());
            } else if let Some(key) = key_of(&name) {
                keys.insert(key, name);
            } else {
                self.tell("vars: a key is a string or a whole number".into());
            }
        }
        self.refused.retain(|key, _| keys.contains_key(key));
        self.waiting.retain(|key, _| keys.contains_key(key));
        // Whoever waited longest since the last try comes first, those without one before all, or
        // some that are too large would always be in the way.
        let mut keys: Vec<_> = keys.into_iter().collect();
        let tried = |key: &Key| self.refused.get(key).copied().unwrap_or(f64::NEG_INFINITY);
        keys.sort_by(|(a, _), (b, _)| tried(a).total_cmp(&tried(b)));
        let mut room = PASS;
        let mut is_more = false;
        for (key, name) in keys {
            if room == 0 {
                is_more = true;
                // One that was refused may have been so for long, so its change has no time yet.
                if !self.refused.contains_key(&key) {
                    self.waiting.entry(key).or_insert(now);
                }
                continue;
            }
            let value: Value = self.table.raw_get(name)?;
            let is_due = self.refused.get(&key).is_none_or(|again| now >= *again);
            if is_all || is_due || value.is_nil() {
                self.read(lua, &key, &value, now, &mut room)?;
            }
        }
        Ok(is_more)
    }

    /// Takes in the variable `key`, which is `value` in the script's table.
    fn read(
        &mut self,
        lua: &Lua,
        key: &Key,
        value: &Value,
        now: f64,
        room: &mut usize,
    ) -> mlua::Result<()> {
        // A later time would let it win over what another session changed since.
        let now = self.waiting.remove(key).unwrap_or(now);
        if !value.is_nil() {
            self.refused.remove(key);
            return self.change(lua, key, value, now, room);
        }
        if self.stored.remove(key) {
            self.note(key, None, now);
        }
        let default = self.default_of(key);
        self.put(lua, key, default)
    }

    fn note(&mut self, key: &Key, value: Option<Literal>, now: f64) {
        let edit = Edit {
            key: key.clone(),
            value,
            at: now,
        };
        self.edits.insert(key.clone(), edit);
    }

    /// Takes in what the script wrote into the variable `key`, and takes the bytes read from
    /// `room`.
    fn change(
        &mut self,
        lua: &Lua,
        key: &Key,
        value: &Value,
        now: f64,
        room: &mut usize,
    ) -> mlua::Result<()> {
        let mut taker = Taker {
            path: Vec::new(),
            room: MOST,
            skipped: None,
        };
        let taken = taker.take(value);
        let read = if taken.is_ok() {
            MOST - taker.room
        } else {
            MOST
        };
        *room = room.saturating_sub(read);
        if let Some(what) = taker.skipped {
            self.tell(format!("vars.{key}: {what} is not kept"));
            self.refused.insert(key.clone(), now + AGAIN);
        }
        let is_param = self.param(key).is_some();
        let Ok(taken) = taken else {
            self.refused.insert(key.clone(), now + AGAIN);
            self.tell(format!("vars.{key} is not kept: it is too large"));
            return Ok(());
        };
        let is_right = match &taken {
            Some(value) => self.fits(key, value),
            None => {
                if let Some(kind) = self.param(key).map(|p| p.kind) {
                    self.tell_kind(key, kind);
                }
                false
            }
        };
        let Some(taken) = taken.filter(|_| is_right) else {
            if is_param {
                let before = self.kept.get(key).cloned();
                self.put(lua, key, before)?;
            }
            return Ok(());
        };
        let old = self.kept.get(key);
        if old == Some(&taken) {
            return Ok(());
        }
        let size = self.size - old.map_or(0, |old| entry_size(key, old));
        if size + entry_size(key, &taken) > MOST {
            self.refused.insert(key.clone(), now + AGAIN);
            self.tell(format!(
                "vars.{key} is not kept: all of them would be over {MOST} bytes"
            ));
            return Ok(());
        }
        self.stored.insert(key.clone());
        self.note(key, Some(taken.clone()), now);
        self.keep(lua, key, Some(taken))
    }

    /// Takes in what other processes changed. Returns whether anything is new here.
    fn take_over(
        &mut self,
        lua: &Lua,
        changes: BTreeMap<Key, Option<Literal>>,
    ) -> mlua::Result<bool> {
        let mut result = Ok(false);
        let mut room = PASS;
        for (key, value) in changes {
            // The script's own change counts only if it can be kept.
            if room > 0
                && let Some(at) = self.waiting.get(&key).copied()
            {
                let own: Value = self.table.raw_get(key_to_lua(lua, &key)?)?;
                self.read(lua, &key, &own, at, &mut room)?;
            }
            if self.edits.contains_key(&key) {
                continue;
            }
            self.waiting.remove(&key);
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
    /// Takes in what the scripts did to `vars` since the last time.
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
        // When this ends early, the next time finds the rest.
        let followed = state.follow(&self.lua, &self.budget, now, is_all);
        if !matches!(followed, Ok(false)) {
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
