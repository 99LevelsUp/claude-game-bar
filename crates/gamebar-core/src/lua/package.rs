//! The files of a skin's package: `require` for its modules and `read` for everything else.

use std::rc::Rc;

use mlua::{Function, Lua, Value, chunk::ChunkMode};

use super::budget::position;
use crate::host::FsError;

/// The most bytes of one file a script gets. Its memory would not hold more.
const MOST: usize = super::MEMORY;

/// The files of one skin, read-only.
pub trait Package {
    /// The bytes of the file at `path`, plain names joined with `/`. Fails when the file has more
    /// than `most` bytes, and when anything on the way to it is a link: what is read lies inside
    /// the package at that moment.
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError>;
}

/// An error of the script's own doing, with the place it called from.
fn fail(lua: &Lua, what: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::runtime(format!("{}{what}", position(lua)))
}

/// Whether `path` is made of plain names. What it names on one system it names on all.
fn is_plain(path: &str) -> bool {
    !path.contains(|c: char| c.is_control() || c == '\\' || c == ':')
        && path.split('/').all(|name| !matches!(name, "" | "." | ".."))
}

fn check(lua: &Lua, path: &str) -> mlua::Result<()> {
    if is_plain(path) {
        return Ok(());
    }
    Err(fail(
        lua,
        format_args!("{path:?} is not a path inside the skin"),
    ))
}

fn read_file(lua: &Lua, package: &dyn Package, path: &str) -> mlua::Result<Vec<u8>> {
    package.read(path, MOST).map_err(|e| match e {
        FsError::NotFound => fail(lua, format_args!("{path}: no such file in the skin")),
        FsError::Other(why) => fail(lua, format_args!("{path}: {why}")),
    })
}

/// The file at `path` as a function. Only source text runs, never compiled code.
pub(super) fn load(lua: &Lua, package: &dyn Package, path: &str) -> mlua::Result<Function> {
    lua.load(read_file(lua, package, path)?)
        .set_name(format!("={path}"))
        .set_mode(ChunkMode::Text)
        .into_function()
}

/// `read(path)`: a file's bytes as a string.
pub(super) fn read(lua: &Lua, package: Rc<dyn Package>) -> mlua::Result<Function> {
    lua.create_function(move |lua, path: String| {
        check(lua, &path)?;
        lua.create_string(read_file(lua, package.as_ref(), &path)?)
    })
}

/// `require(name)`: what the module `name.luau` returned when it ran, once per state.
pub(super) fn require(lua: &Lua, package: Rc<dyn Package>) -> mlua::Result<Function> {
    let loaded = lua.create_table()?;
    lua.create_function(move |lua, name: String| {
        check(lua, &name)?;
        let path = format!("{name}.luau");
        match loaded.raw_get::<Value>(name.as_str())? {
            Value::Nil => {}
            Value::Boolean(false) => {
                return Err(fail(lua, format_args!("{path} requires itself")));
            }
            value => return Ok(value),
        }
        let module = load(lua, package.as_ref(), &path)?;
        // `false` stands for a module that is still running.
        loaded.raw_set(name.as_str(), false)?;
        let value = module.call::<Value>(());
        let value = match value {
            Ok(Value::Nil | Value::Boolean(false)) => {
                Err(fail(lua, format_args!("{path} returns nothing")))
            }
            other => other,
        };
        loaded.raw_set(name.as_str(), value.as_ref().ok())?;
        value
    })
}
