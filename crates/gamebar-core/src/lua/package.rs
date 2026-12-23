//! The files of a skin's package: `require` for its modules and `read` for everything else.

use std::rc::Rc;

use mlua::{Function, Lua, Value, chunk::ChunkMode};

use super::budget::fail;
use crate::host::FsError;

/// The most bytes of one file a script gets. Its memory would not hold more.
const MOST: usize = super::MEMORY;
/// The most bytes of one file that runs. Compiling takes many times that, uncounted.
const SOURCE: usize = 1 << 20;
/// The longest path in bytes, so that a message about it has room for the reason.
const PATH: usize = 200;

/// The files of one skin.
pub trait Package {
    /// The bytes of the file at `path`, plain names joined with `/`. Fails when the file has more
    /// than `most` bytes, and when anything on the way to it is a link: what is read lies inside
    /// the package at that moment.
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError>;

    /// Makes `bytes` the file at `path`, under the same conditions, in a folder that is there. Only
    /// a skin in development may.
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        let _ = (path, bytes);
        Err(FsError::Other(
            "only a skin in development writes files".into(),
        ))
    }
}

/// Whether `path` is made of plain names. What it names on one system it names on all.
fn is_plain(path: &str) -> bool {
    !path.contains(|c: char| c.is_control() || c == '\\' || c == ':')
        && path.split('/').all(|name| !matches!(name, "" | "." | ".."))
}

fn check(lua: &Lua, path: &str) -> mlua::Result<()> {
    if path.len() > PATH {
        return Err(fail(
            lua,
            format_args!("a path is longer than {PATH} bytes"),
        ));
    }
    if is_plain(path) {
        return Ok(());
    }
    Err(fail(
        lua,
        format_args!("{path:?} is not a path inside the skin"),
    ))
}

fn failed(lua: &Lua, path: &str, e: FsError) -> mlua::Error {
    match e {
        FsError::NotFound => fail(lua, format_args!("{path}: no such file in the skin")),
        FsError::Other(why) => fail(lua, format_args!("{path}: {why}")),
    }
}

fn read_file(lua: &Lua, package: &dyn Package, path: &str, most: usize) -> mlua::Result<Vec<u8>> {
    let bytes = package.read(path, most);
    bytes.map_err(|e| failed(lua, path, e))
}

/// The file at `path` as a function. Only source text runs, never compiled code.
pub(super) fn load(lua: &Lua, package: &dyn Package, path: &str) -> mlua::Result<Function> {
    lua.load(read_file(lua, package, path, SOURCE)?)
        .set_name(format!("={path}"))
        .set_mode(ChunkMode::Text)
        .into_function()
}

/// `read(path)`: a file's bytes as a string.
pub(super) fn read(lua: &Lua, package: Rc<dyn Package>) -> mlua::Result<Function> {
    lua.create_function(move |lua, path: String| {
        check(lua, &path)?;
        lua.create_string(read_file(lua, package.as_ref(), &path, MOST)?)
    })
}

/// `write(path, bytes)`: makes a string the content of a file.
pub(super) fn write(lua: &Lua, package: Rc<dyn Package>) -> mlua::Result<Function> {
    lua.create_function(move |lua, (path, bytes): (String, mlua::LuaString)| {
        check(lua, &path)?;
        let written = package.write(&path, &bytes.as_bytes());
        written.map_err(|e| failed(lua, &path, e))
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
                let what = format_args!("{path} must return something other than nil and false");
                Err(fail(lua, what))
            }
            other => other,
        };
        loaded.raw_set(name.as_str(), value.as_ref().ok())?;
        value
    })
}
