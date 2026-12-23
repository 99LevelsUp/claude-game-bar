//! `vars`: a skin's lasting data and its user's parameters, one plain table that scripts write into.
//!
//! At most once a second the bar reads the table ([`Script::read_vars`]) and finds the variables that
//! differ from the file as it last saw it. The file's side puts them together with what others
//! changed, and what comes of it goes back into the table ([`Script::take_vars`]). The parameters are
//! the keys that the manifest declares, with a type and a default; every other key is the script's
//! own, and holds data only.
//!
//! What cannot be saved stays in the table as the script wrote it, and is only not saved.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mlua::{Lua, Table, Value};

use super::element;
use super::error::{MESSAGES, shortened};
use super::literal::{Key, Literal};
use super::vars_merge::{Changes, ENTRIES, MOST, Over, Stored};
use super::{Script, Surface};

/// How deep the tables in one variable may be, its own included.
pub const LEVELS: usize = 32;
/// How many times the most that can be saved may be read at once.
const READ: usize = 4;
/// The most names in the table that are looked at, twice as many as can be saved.
const NAMES: usize = 2 * ENTRIES;
/// A text that is no longer is read each time, as numbers are; larger values take turns.
const SHORT: usize = 100;
/// How long the larger values may take at once; far more than what can be saved needs.
const TIME: Duration = Duration::from_millis(50);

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
    pub stored: Arc<Stored>,
    /// What a state before changed against that, and nobody saved yet.
    pub changes: Changes,
}

/// Why a variable cannot be saved.
#[derive(Clone, Copy)]
enum Refused {
    Kind(ParamKind),
    /// Something in it is no data.
    Holds(&'static str),
    Endless,
    Key,
    Loop,
    Deep,
    Large,
    Slow,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Kind(kind) => write!(f, "it must be {}", kind.name()),
            Refused::Holds(name) => write!(f, "a {name} is no data"),
            Refused::Endless => f.write_str("a number in it is not finite"),
            Refused::Key => f.write_str(
                "a key in it is neither a string nor a whole number between -2^53 and 2^53",
            ),
            Refused::Loop => f.write_str("a table in it holds itself"),
            Refused::Deep => write!(f, "it is more than {LEVELS} levels deep"),
            Refused::Large => f.write_str("it is too large"),
            Refused::Slow => f.write_str("it takes too long to read"),
        }
    }
}

/// Why reading a variable stopped.
enum Stop {
    /// It cannot be saved.
    Refused(Refused),
    /// This reading had too much to read; the next one goes on here.
    Late,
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

/// A search for the tables that `vars` reaches in more than one way.
struct Search {
    seen: HashSet<*const c_void>,
    shared: HashSet<*const c_void>,
    until: Instant,
}

impl Search {
    /// What is found; None when there is too much to tell.
    fn run(vars: &Table) -> Option<HashSet<*const c_void>> {
        let mut search = Search {
            seen: HashSet::from([vars.to_pointer()]),
            shared: HashSet::new(),
            until: Instant::now() + TIME,
        };
        // Tables that are too deep to be saved can be there too.
        search.walk(vars, 3 * LEVELS).then_some(search.shared)
    }

    /// Goes through `table`. Each step holds only the values on its way, for mlua has little room for
    /// such. Returns whether it came to the end.
    fn walk(&mut self, table: &Table, levels: usize) -> bool {
        let gone_through = table.for_each::<Value, Value>(|_, value| {
            let is_ok = match &value {
                _ if Instant::now() > self.until => false,
                Value::Table(inner) if !self.seen.insert(inner.to_pointer()) => {
                    self.shared.insert(inner.to_pointer());
                    true
                }
                Value::Table(inner) => levels > 0 && self.walk(inner, levels - 1),
                _ => true,
            };
            is_ok.then_some(()).ok_or(mlua::Error::StackError)
        });
        gone_through.is_ok()
    }
}

/// `literal` as a value of the script. Where `now` has a table for one of its tables, that one is
/// filled, so that a script which holds it goes on with what is new; except when it is frozen, or
/// other variables have it too.
fn to_lua(
    lua: &Lua,
    literal: &Literal,
    now: Value,
    shared: Option<&HashSet<*const c_void>>,
) -> mlua::Result<Value> {
    let entries = match literal {
        Literal::Flag(is) => return Ok(Value::Boolean(*is)),
        Literal::Number(n) => return Ok(Value::Number(*n)),
        Literal::Text(text) => return Ok(Value::String(lua.create_string(text)?)),
        Literal::Table(entries) => entries,
    };
    let is_free =
        |t: &Table| !t.is_readonly() && !shared.is_none_or(|s| s.contains(&t.to_pointer()));
    let old = now.as_table().filter(|t| is_free(t));
    let new = lua.create_table()?;
    for (key, value) in entries {
        let key = key_to_lua(lua, key)?;
        let now = old.map_or(Ok(Value::Nil), |old| old.raw_get(&key))?;
        new.raw_set(key, to_lua(lua, value, now, shared)?)?;
    }
    let Some(old) = old else {
        return Ok(Value::Table(new));
    };
    old.clear()?;
    for key in entries.keys() {
        let key = key_to_lua(lua, key)?;
        old.raw_set(&key, new.raw_get::<Value>(&key)?)?;
    }
    Ok(Value::Table(old.clone()))
}

/// Bytes of texts, and entries.
#[derive(Clone, Copy)]
struct Room {
    bytes: usize,
    entries: usize,
}

impl Room {
    /// What may be read at once, and held of all that was read.
    const ALL: Room = Room {
        bytes: READ * MOST,
        entries: READ * ENTRIES,
    };

    /// What is left without `value`.
    fn without(self, value: &Literal) -> Option<Room> {
        match value {
            Literal::Text(text) => self.less(text.len(), 0),
            Literal::Table(entries) => entries.iter().try_fold(self, |room, (key, value)| {
                room.without_key(key)?.without(value)
            }),
            _ => Some(self),
        }
    }

    fn without_key(self, key: &Key) -> Option<Room> {
        match key {
            Key::Name(name) => self.less(name.len(), 1),
            Key::Index(_) => self.less(0, 1),
        }
    }

    fn less(self, bytes: usize, entries: usize) -> Option<Room> {
        Some(Room {
            bytes: self.bytes.checked_sub(bytes)?,
            entries: self.entries.checked_sub(entries)?,
        })
    }
}

/// Reads values of the script as data, without running any of its code. A table counts again
/// wherever it is, and nothing is copied that was not counted, so whatever the script made, memory
/// and time have a limit.
struct Reader {
    /// The tables around the one being read.
    path: Vec<*const c_void>,
    /// What this variable may still have, and all that are read.
    left: Room,
    left_for_all: Room,
    until: Instant,
    /// The changes that were found.
    found: BTreeSet<Key>,
}

impl Reader {
    fn new() -> Reader {
        let most = Room {
            bytes: MOST,
            entries: ENTRIES,
        };
        Reader {
            path: Vec::new(),
            left: most,
            left_for_all: Room::ALL,
            until: Instant::now() + TIME,
            found: BTreeSet::new(),
        }
    }

    fn is_over(&self) -> bool {
        self.left_for_all.entries == 0 || Instant::now() > self.until
    }

    fn spend(&mut self, bytes: usize, entries: usize) -> Result<(), Stop> {
        let left = self.left.less(bytes, entries);
        self.left = left.ok_or(Stop::Refused(Refused::Large))?;
        self.left_for_all = self.left_for_all.less(bytes, entries).ok_or(Stop::Late)?;
        Ok(())
    }

    /// The value of one variable.
    fn read(&mut self, value: &Value) -> Result<Literal, Stop> {
        self.path.clear();
        self.left = Room {
            bytes: MOST,
            entries: ENTRIES,
        };
        self.spend(0, 1)?;
        self.data(value)
    }

    fn text(&mut self, text: &mlua::LuaString) -> Result<Vec<u8>, Stop> {
        let text = text.as_bytes();
        self.spend(text.len(), 0)?;
        Ok(text.to_vec())
    }

    fn data(&mut self, value: &Value) -> Result<Literal, Stop> {
        Ok(match value {
            Value::Boolean(is) => Literal::Flag(*is),
            Value::Integer(n) => Literal::Number(*n as f64),
            Value::Number(n) if n.is_finite() => Literal::Number(*n),
            Value::Number(_) => return Err(Stop::Refused(Refused::Endless)),
            Value::String(text) => Literal::Text(self.text(text)?),
            Value::Table(table) => return self.table(table),
            other => return Err(Stop::Refused(Refused::Holds(other.type_name()))),
        })
    }

    fn table(&mut self, table: &Table) -> Result<Literal, Stop> {
        let id = table.to_pointer();
        if self.path.contains(&id) {
            return Err(Stop::Refused(Refused::Loop));
        }
        if self.path.len() == LEVELS {
            return Err(Stop::Refused(Refused::Deep));
        }
        if self.is_over() {
            return Err(Stop::Late);
        }
        self.path.push(id);
        let mut entries = BTreeMap::new();
        let mut stop = None;
        let _ = table.for_each::<Value, Value>(|key, value| {
            let (key, value) = self.entry(&key, &value).map_err(|why| {
                stop = Some(why);
                mlua::Error::StackError
            })?;
            entries.insert(key, value);
            Ok(())
        });
        self.path.pop();
        stop.map_or(Ok(Literal::Table(entries)), Err)
    }

    fn entry(&mut self, key: &Value, value: &Value) -> Result<(Key, Literal), Stop> {
        self.spend(0, 1)?;
        if self.is_over() {
            return Err(Stop::Late);
        }
        let key = match key {
            Value::String(name) => Key::Name(self.text(name)?),
            other => {
                let key = element::number(other).and_then(Key::number);
                key.ok_or(Stop::Refused(Refused::Key))?
            }
        };
        Ok((key, self.data(value)?))
    }
}

/// The variables of one Luau state.
pub(super) struct State {
    /// The table that the script has.
    table: Table,
    params: Vec<Param>,
    /// The file as it was last seen.
    base: Arc<Stored>,
    /// What the script changed against that, as of the last reading.
    changes: Changes,
    /// The variables that cannot be saved as they are.
    refused: BTreeSet<Key>,
    /// Those there is no room for.
    crowded: BTreeSet<Key>,
    /// Those whose change gave way to another one in the file, the last ones.
    lost: VecDeque<Key>,
    /// Where the last reading stopped.
    next: Option<Key>,
    notices: Vec<String>,
    /// The notices that need no saying again.
    told: BTreeSet<String>,
}

impl State {
    /// The variables a skin starts with, and the table that holds them.
    pub fn new(lua: &Lua, vars: Vars) -> mlua::Result<(State, Table)> {
        let table = lua.create_table()?;
        let mut state = State {
            table: table.clone(),
            params: vars.params,
            base: vars.stored,
            changes: vars.changes,
            refused: BTreeSet::new(),
            crowded: BTreeSet::new(),
            lost: VecDeque::new(),
            next: None,
            notices: Vec::new(),
            told: BTreeSet::new(),
        };
        let params = state.params.iter().map(|p| Key::from(p.name.as_str()));
        let keys: BTreeSet<Key> = state.base.keys().cloned().chain(params).collect();
        let set = |key: &Key, value: Option<&Literal>| {
            let value = value
                .map(|v| to_lua(lua, v, Value::Nil, None))
                .transpose()?;
            table.raw_set(key_to_lua(lua, key)?, value)
        };
        for key in &keys {
            state.check_stored(key);
            set(key, shown(&state.params, &state.base, key))?;
        }
        for (key, value) in &state.changes {
            set(key, value.as_ref())?;
        }
        Ok((state, table))
    }

    /// What another state starts with to go on with the same variables.
    pub fn vars(&self) -> Vars {
        Vars {
            params: self.params.clone(),
            stored: self.base.clone(),
            changes: self.changes.clone(),
        }
    }

    /// Takes on what `old` said and still has to say.
    pub fn go_on_from(&mut self, old: &State) {
        self.lost.clone_from(&old.lost);
        self.notices.clone_from(&old.notices);
        self.told.clone_from(&old.told);
    }

    fn tell(&mut self, notice: String) {
        let notice = shortened(&notice);
        if self.told.len() < MESSAGES && !self.told.contains(notice) {
            self.told.insert(notice.into());
            self.notices.push(notice.into());
        }
    }

    /// Says so when the file has a value of the wrong type for `key`.
    fn check_stored(&mut self, key: &Key) {
        let kind = param(&self.params, key).map(|p| p.kind);
        if let (Some(kind), Some(value)) = (kind, self.base.get(key))
            && !kind.has(value)
        {
            let why = Refused::Kind(kind);
            self.tell(format!("vars.{key} in the file is not used: {why}"));
        }
    }

    /// Takes in what the script made of the variable `key`; false when it could not be read now.
    fn note(&mut self, reader: &mut Reader, key: &Key, value: &Value) -> bool {
        let read = if value.is_nil() {
            Ok(None)
        } else {
            reader.read(value).map(Some)
        };
        let shown = shown(&self.params, &self.base, key);
        let why = match read {
            Ok(read) if read.as_ref() == shown => {
                self.changes.remove(key);
                self.refused.remove(key);
                return true;
            }
            Ok(read) => {
                let kind = param(&self.params, key).map(|p| p.kind);
                match kind.filter(|kind| read.as_ref().is_some_and(|v| !kind.has(v))) {
                    None => {
                        self.changes.insert(key.clone(), read);
                        reader.found.insert(key.clone());
                        self.refused.remove(key);
                        return true;
                    }
                    Some(kind) => Refused::Kind(kind),
                }
            }
            Err(Stop::Refused(why)) => why,
            // What was read of it before stays, as an earlier change.
            Err(Stop::Late) => return false,
        };
        self.refuse(key, why);
        true
    }

    fn refuse(&mut self, key: &Key, why: Refused) {
        self.changes.remove(key);
        // The list is for people, and nobody reads more.
        if self.refused.len() < NAMES {
            self.refused.insert(key.clone());
        }
        self.tell(format!("vars.{key} is not saved: {why}"));
    }

    /// Makes the table that the script has now the one that counts. One that is frozen is copied, for
    /// it may be anything, a library even.
    fn adopt(&mut self, lua: &Lua) -> mlua::Result<()> {
        let globals = lua.globals();
        match globals.raw_get("vars")? {
            Value::Table(table) => self.table = table,
            _ => self.tell("vars has to be a table".into()),
        }
        if self.table.is_readonly() {
            let copy = lua.create_table()?;
            self.table
                .for_each::<Value, Value>(|key, value| copy.raw_set(key, value))?;
            self.table = copy;
        }
        globals.raw_set("vars", &self.table)
    }

    /// The names of the variables: all that are in the file, declared or known to differ, and the
    /// others in the table up to [`NAMES`] and their texts up to what may be read.
    fn names(&mut self) -> BTreeSet<Key> {
        let params = self.params.iter().map(|p| Key::from(p.name.as_str()));
        let mut names: BTreeSet<Key> = (self.base.keys().cloned())
            .chain(params)
            .chain(self.changes.keys().cloned())
            .chain(self.refused.iter().cloned())
            .collect();
        let mut room = Room {
            entries: NAMES,
            ..Room::ALL
        };
        let table = self.table.clone();
        // An end before the last one is no error.
        let _ = table.for_each::<Value, Value>(|key, _| {
            let length = key.as_string().map_or(0, |s| s.as_bytes().len());
            let is_long = length > MOST;
            room =
                (room.less(if is_long { 0 } else { length }, 1)).ok_or(mlua::Error::StackError)?;
            match key_of(&key).filter(|_| !is_long) {
                Some(key) => {
                    names.insert(key);
                }
                None => {
                    let why = if is_long {
                        Refused::Large
                    } else {
                        Refused::Key
                    };
                    self.tell(format!("vars: a key is not saved: {why}"));
                }
            }
            Ok(())
        });
        names
    }

    /// Finds what the script changed. Returns whether everything was read.
    fn read(&mut self, lua: &Lua) -> mlua::Result<bool> {
        let mut large = Vec::new();
        for key in self.names() {
            let value: Value = self.table.raw_get(key_to_lua(lua, &key)?)?;
            let is_large = match &value {
                Value::Table(_) => true,
                Value::String(text) => text.as_bytes().len() > SHORT,
                _ => false,
            };
            if is_large {
                large.push(key);
                continue;
            }
            self.note(&mut Reader::new(), &key, &value);
            if value.is_nil() && !self.base.contains_key(&key) {
                // There is nothing to remove, so its default is back at once.
                self.changes.remove(&key);
                self.put_default(lua, &key)?;
            }
        }
        let start = self.next.take();
        let is_first_due = start.is_some();
        let start = start.map_or(0, |next| large.partition_point(|key| *key < next));
        let count = large.len();
        large.rotate_left(start.min(count));
        let mut reader = Reader::new();
        let mut is_all = true;
        for (i, key) in large.iter().enumerate() {
            let value: Value = self.table.raw_get(key_to_lua(lua, key)?)?;
            if self.note(&mut reader, key, &value) {
                continue;
            }
            is_all = false;
            self.next = Some(key.clone());
            // The first one had all the time there is, and would have it again.
            if i == 0 && is_first_due {
                self.refuse(key, Refused::Slow);
                self.next = large.get(1).cloned();
            }
            break;
        }
        if !is_all {
            // One text can be in many variables, and there would be a copy for each.
            let all = &mut self.changes.iter();
            let room = all.try_fold(Room::ALL, |room, (key, value)| {
                let room = room.without_key(key)?;
                value.as_ref().map_or(Some(room), |v| room.without(v))
            });
            if room.is_none() {
                let large: BTreeSet<&Key> = large.iter().collect();
                self.changes
                    .retain(|key, _| reader.found.contains(key) || !large.contains(key));
            }
        }
        Ok(is_all)
    }

    fn put(
        &self,
        lua: &Lua,
        key: &Key,
        shared: Option<&HashSet<*const c_void>>,
    ) -> mlua::Result<()> {
        let name = key_to_lua(lua, key)?;
        let now: Value = self.table.raw_get(&name)?;
        let value = shown(&self.params, &self.base, key);
        let value = value.map(|v| to_lua(lua, v, now, shared)).transpose()?;
        self.table.raw_set(name, value)
    }

    /// Puts the default of `key` into the table when the script left nothing there. Returns whether
    /// there is one.
    fn put_default(&self, lua: &Lua, key: &Key) -> mlua::Result<bool> {
        let has_none = self.table.raw_get::<Value>(key_to_lua(lua, key)?)?.is_nil();
        let is_due = has_none && shown(&self.params, &self.base, key).is_some();
        if is_due {
            self.put(lua, key, None)?;
        }
        Ok(is_due)
    }

    /// Takes in the file as it is now. Returns whether the script sees anything new.
    fn take(
        &mut self,
        lua: &Lua,
        file: Arc<Stored>,
        left_out: &BTreeMap<Key, Over>,
    ) -> mlua::Result<bool> {
        self.crowded = left_out.keys().cloned().collect();
        for (key, over) in left_out {
            let most = match over {
                Over::Bytes => format!("{MOST} bytes"),
                Over::Entries => format!("{ENTRIES} entries"),
            };
            self.tell(format!(
                "vars.{key} is not saved: all of them would be over {most}"
            ));
        }
        let old = std::mem::replace(&mut self.base, file);
        let new = self.base.clone();
        let keys: BTreeSet<&Key> = old.keys().chain(new.keys()).collect();
        let changed = keys.into_iter().filter(|key| old.get(key) != new.get(key));
        let (mut saved, mut to_put) = (Vec::new(), Vec::new());
        for key in changed {
            let own = self.changes.remove(key);
            if own.as_ref().is_some_and(|own| own.as_ref() == new.get(key)) {
                // Only a removal that is saved brings the default back.
                saved.extend((!new.contains_key(key)).then_some(key));
                continue;
            }
            self.check_stored(key);
            let is_lost = own.is_some() || self.refused.remove(key);
            if is_lost {
                self.lost.retain(|k| k != key);
                self.lost.push_back(key.clone());
                if self.lost.len() > MESSAGES {
                    self.lost.pop_front();
                }
            }
            if is_lost || shown(&self.params, &old, key) != shown(&self.params, &new, key) {
                to_put.push(key);
            }
        }
        // Only now, for the table can fail, and by then every change has to be settled.
        let mut is_new = false;
        for key in saved {
            is_new |= self.put_default(lua, key)?;
        }
        if to_put.is_empty() {
            return Ok(is_new);
        }
        let shared = Search::run(&self.table);
        for key in to_put {
            self.put(lua, key, shared.as_ref())?;
        }
        Ok(true)
    }
}

fn param<'a>(params: &'a [Param], key: &Key) -> Option<&'a Param> {
    let Key::Name(name) = key else {
        return None;
    };
    params.iter().find(|p| *name == p.name.as_bytes())
}

/// What the script finds for `key` when the file has `stored`.
fn shown<'a>(params: &'a [Param], stored: &'a Stored, key: &Key) -> Option<&'a Literal> {
    let param = param(params, key);
    let is_right = |value: &&Literal| param.is_none_or(|p| p.kind.has(value));
    let value = stored.get(key).filter(is_right);
    value.or_else(|| param?.default.as_ref())
}

impl Script {
    /// What another state of the skin starts with to go on with the same variables.
    pub fn vars(&self) -> Vars {
        self.vars.borrow().vars()
    }

    /// The file as this script last saw it, and what the script changed in `vars` since. The table is
    /// read when scripts ran since the last time. The file's answer has to be taken
    /// ([`Script::take_vars`]) before this is called again.
    pub fn read_vars(&self) -> (Arc<Stored>, Changes) {
        let mut state = self.vars.borrow_mut();
        // What the table holds after the memory was full cannot be trusted.
        if !self.is_full() && self.shared.are_vars_touched.replace(false) {
            match state.adopt(&self.lua).and_then(|()| state.read(&self.lua)) {
                Ok(is_all) => self.shared.are_vars_touched.set(!is_all),
                Err(_) => self.is_full.set(true),
            }
        }
        (state.base.clone(), state.changes.clone())
    }

    /// Takes in the file as it is after the changes of the last reading were put into it, all but
    /// `left_out`, for which there was no room. What others changed goes into the table, also over
    /// what the script made of it meanwhile, and every surface is built again.
    pub fn take_vars(&self, file: Arc<Stored>, left_out: &BTreeMap<Key, Over>) {
        let mut state = self.vars.borrow_mut();
        // The script can have put another table there since the last reading.
        let adopted = state.adopt(&self.lua);
        let taken = state.take(&self.lua, file, left_out);
        let taken = adopted.and(taken);
        // The table can lack something the file has: only another state knows what is right.
        self.is_full.set(self.is_full() || taken.is_err());
        if taken.unwrap_or(true) {
            self.shared.asked.borrow_mut().extend(Surface::ALL);
        }
    }

    /// The names of the variables that are not saved, and of those whose last change gave way to
    /// another session's.
    pub fn vars_in_trouble(&self) -> (Vec<String>, Vec<String>) {
        let state = self.vars.borrow();
        let not_saved = state.refused.union(&state.crowded).map(Key::to_string);
        (
            not_saved.collect(),
            state.lost.iter().map(Key::to_string).collect(),
        )
    }

    /// What the user should know of the skin's variables, each once.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut self.vars.borrow_mut().notices)
    }
}
