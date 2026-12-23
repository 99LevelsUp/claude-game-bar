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
use super::literal::{Key, Literal};
use super::{Script, Surface};

/// The most bytes that all of a skin's variables may take when they are written down.
pub const MOST: usize = 1 << 20;
/// How deep the tables in one variable may be, its own included.
pub const LEVELS: usize = 32;
/// What an entry takes at most in the file besides its key, twice, and its value: its two lines with
/// their tabs, equals signs and commas, and its time.
const ENTRY: usize = 64;
/// What it costs to read or copy an entry of a table; a byte of text costs one.
const SLOT: usize = 16;
/// The most that reading one variable may cost. The file holds none that costs more: an entry takes
/// two bytes there, and all is copied twice.
const READ: usize = 20 * MOST;
/// The most that reading all that changed at once may cost.
const READ_ALL: usize = 2 * READ;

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

/// The value of a variable and what it takes in the file.
struct Kept {
    value: Literal,
    size: usize,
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
    /// The bytes that `kept` takes.
    size: usize,
    edits: BTreeMap<Key, Edit>,
    notices: Vec<String>,
    /// The notices that need no saying again.
    told: BTreeSet<String>,
}

/// The most that the variable `key` takes in the file.
fn size_of(key: &Key, value: &Literal) -> usize {
    ENTRY + 2 * key.write().len() + value.write().len()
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
    /// There was too much to read before it.
    Late,
}

/// A table that was read, with the tables in it, each only once wherever it is.
struct Node {
    entries: Vec<(Key, Data)>,
    /// How many tables lie in each other.
    height: usize,
    skipped: Option<Skipped>,
}

enum Data {
    Plain(Literal),
    Table(Rc<Node>),
}

/// What is known of a table.
enum Known {
    Node(Rc<Node>),
    /// It is at least so high; the rest was not looked at.
    Height(usize),
    Loop,
}

/// What the script wrote into a variable.
struct Read {
    /// None when it is no data.
    value: Option<Literal>,
    skipped: Option<Skipped>,
}

/// Reads values of the script as data. Each table is gone through once, and everything that is
/// copied is paid for, so whatever the script made, the time has a limit. The values must not change
/// or be freed meanwhile.
struct Reader {
    /// The tables around the one being read.
    path: Vec<*const c_void>,
    known: HashMap<*const c_void, Known>,
    /// What may still be spent on this variable, and on all.
    left: usize,
    left_for_all: usize,
}

impl Reader {
    fn new() -> Reader {
        Reader {
            path: Vec::new(),
            known: HashMap::new(),
            left: 0,
            left_for_all: READ_ALL,
        }
    }

    fn spend(&mut self, cost: usize) -> Result<(), Refused> {
        self.left = self.left.checked_sub(cost).ok_or(Refused::Large)?;
        let left = self.left_for_all.checked_sub(cost);
        self.left_for_all = left.ok_or(Refused::Late)?;
        Ok(())
    }

    fn text(&mut self, text: &mlua::LuaString) -> Result<Vec<u8>, Refused> {
        let text = text.as_bytes();
        if text.len() > MOST {
            return Err(Refused::Large);
        }
        self.spend(text.len())?;
        Ok(text.to_vec())
    }

    fn read(&mut self, value: &Value) -> Result<Read, Refused> {
        self.left = READ;
        let (value, skipped) = match self.data(value)? {
            Ok(Data::Table(node)) => (Some(self.table_of(&node)?), node.skipped),
            Ok(Data::Plain(value)) => (Some(value), None),
            Err(skipped) => (None, Some(skipped)),
        };
        Ok(Read { value, skipped })
    }

    fn data(&mut self, value: &Value) -> Result<Result<Data, Skipped>, Refused> {
        Ok(Ok(Data::Plain(match value {
            Value::Boolean(is) => Literal::Flag(*is),
            Value::Integer(n) => Literal::Number(*n as f64),
            Value::Number(n) if n.is_finite() => Literal::Number(*n),
            Value::Number(_) => return Ok(Err(Skipped::Endless)),
            Value::String(text) => Literal::Text(self.text(text)?),
            Value::Table(table) => return Ok(Ok(Data::Table(self.node(table)?))),
            other => return Ok(Err(Skipped::Kind(other.type_name()))),
        })))
    }

    fn node(&mut self, table: &Table) -> Result<Rc<Node>, Refused> {
        let id = table.to_pointer();
        let around = self.path.len();
        if self.path.contains(&id) {
            return Err(Refused::Loop);
        }
        match self.known.get(&id) {
            Some(Known::Loop) => return Err(Refused::Loop),
            Some(Known::Height(height)) if around + height > LEVELS => return Err(Refused::Deep),
            Some(Known::Node(node)) if around + node.height > LEVELS => return Err(Refused::Deep),
            Some(Known::Node(node)) => return Ok(Rc::clone(node)),
            _ if around == LEVELS => return Err(Refused::Deep),
            _ => {}
        }
        self.path.push(id);
        let mut node = Node {
            entries: Vec::new(),
            height: 1,
            skipped: None,
        };
        let mut refused = None;
        let _ = table.for_each::<Value, Value>(|key, value| {
            self.entry(&mut node, &key, &value).map_err(|why| {
                refused = Some(why);
                mlua::Error::StackError
            })
        });
        self.path.pop();
        let node = Rc::new(node);
        let known = match refused {
            None => Known::Node(Rc::clone(&node)),
            // Less deep in another table, it may do.
            Some(Refused::Deep) => Known::Height(LEVELS + 1 - around),
            Some(Refused::Loop) => Known::Loop,
            // That depends on what was read before it.
            Some(why) => return Err(why),
        };
        self.known.insert(id, known);
        refused.map_or(Ok(node), Err)
    }

    fn entry(&mut self, node: &mut Node, key: &Value, value: &Value) -> Result<(), Refused> {
        self.spend(SLOT)?;
        let number = element::number(key).and_then(Key::number);
        if number.is_none() && !key.is_string() {
            node.skipped = node.skipped.or(Some(Skipped::Key));
            return Ok(());
        }
        let data = match self.data(value)? {
            Ok(data) => data,
            Err(skipped) => {
                node.skipped = node.skipped.or(Some(skipped));
                return Ok(());
            }
        };
        if let Data::Table(inner) = &data {
            node.height = node.height.max(1 + inner.height);
            node.skipped = node.skipped.or(inner.skipped);
        }
        let key = match (key, number) {
            (Value::String(name), _) => Key::Name(self.text(name)?),
            (_, Some(number)) => number,
            _ => return Ok(()),
        };
        node.entries.push((key, data));
        Ok(())
    }

    /// The table with all that is in it written out.
    fn table_of(&mut self, node: &Node) -> Result<Literal, Refused> {
        let entries = node.entries.iter().map(|(key, data)| {
            let length = |key: &Key| match key {
                Key::Name(name) => name.len(),
                Key::Index(_) => 0,
            };
            self.spend(SLOT + length(key))?;
            let value = match data {
                Data::Table(node) => self.table_of(node)?,
                Data::Plain(value) => {
                    if let Literal::Text(text) = value {
                        self.spend(text.len())?;
                    }
                    value.clone()
                }
            };
            Ok((key.clone(), value))
        });
        Ok(Literal::Table(entries.collect::<Result<_, _>>()?))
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
            self.size -= old.size;
        }
        if let Some(value) = value {
            let size = size_of(key, value);
            self.size += size;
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

    /// Finds what the script changed until `now`.
    fn follow(&mut self, lua: &Lua, budget: &Budget, now: f64) -> mlua::Result<()> {
        // One name at a time, for mlua panics when it has to hold too many values.
        let names: Table = budget.run_own(|| self.changed.call((&self.table, &self.copy)))?;
        self.table.set_readonly(false);
        let mut reader = Reader::new();
        let mut found = Vec::new();
        let mut wrong = Vec::new();
        for i in 1..=names.raw_len() {
            let name: Value = names.raw_get(i)?;
            if name.as_string().is_some_and(|s| s.as_bytes().len() > MOST) {
                wrong.push((i, "vars: a key is too long"));
                continue;
            }
            let Some(key) = key_of(&name) else {
                wrong.push((i, "vars: a key is a string or a whole number"));
                continue;
            };
            let old = self.kept.get(&key).map_or(0, |old| old.size);
            let value: Value = self.table.raw_get(name)?;
            let (size, read) = if value.is_nil() {
                (0, None)
            } else {
                let read = reader.read(&value);
                let new = read.as_ref().ok().and_then(|read| read.value.as_ref());
                let size = new.map_or(0, |new| size_of(&key, new));
                // One from the file can be over the limit, and may become smaller.
                let is_large = size > old.max(MOST);
                (
                    size,
                    Some(if is_large { Err(Refused::Large) } else { read }),
                )
            };
            found.push((size as i64 - old as i64, key, size, read));
        }
        for (i, notice) in wrong {
            self.tell(notice.into());
            self.table.raw_set(names.raw_get::<Value>(i)?, Value::Nil)?;
        }
        // What is gone or became smaller comes first and makes room for the others.
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        for (_, key, size, read) in found {
            if let Some(read) = read {
                self.change(lua, &key, size, read, now)?;
                continue;
            }
            if self.stored.remove(&key) {
                self.note(&key, None, now);
            }
            let default = self.default_of(&key);
            self.put(lua, &key, default)?;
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

    /// Takes in what the script wrote into the variable `key`, or puts back what was there.
    fn change(
        &mut self,
        lua: &Lua,
        key: &Key,
        size: usize,
        read: Result<Read, Refused>,
        now: f64,
    ) -> mlua::Result<()> {
        let old = self.kept.get(key);
        let before = old.map_or(0, |old| old.size);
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
        if size > before && self.size - before + size > MOST {
            self.tell(format!(
                "vars.{key} is not kept: all of them would be over {MOST} bytes"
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
