//! A skin's scripts: one sandboxed Luau state per skin, whose every call has a deadline and whose
//! memory has a cap.
//!
//! The state holds a chosen part of Luau's library and nothing that reaches out of it; a script
//! reads files of its own package only, through [`Package`]. A script that breaks a rule fails
//! its call, never the bar.

mod budget;
mod error;
mod package;

use std::rc::Rc;

use mlua::{Function, Lua, LuaOptions, StdLib, Table, Value, chunk::Compiler};

pub use budget::Entry;
pub use error::{ErrorKind, ScriptError};
pub use package::Package;

use budget::Budget;

/// The file a skin starts with.
const ENTRY: &str = "skin.luau";
/// The memory one skin's state may take.
const MEMORY: usize = 32 * 1024 * 1024;
/// Every state starts its random numbers here, so that equal inputs give equal frames.
const SEED: i32 = 4;

/// The parts of Luau's library a skin has. No `os`: the time comes from the metrics.
fn libraries() -> StdLib {
    StdLib::COROUTINE
        | StdLib::STRING
        | StdLib::MATH
        | StdLib::TABLE
        | StdLib::BIT
        | StdLib::UTF8
        | StdLib::BUFFER
}

/// What Luau defines besides the libraries and a skin must not have: code from a string, other
/// functions' environments, the process's output (which carries the bar's protocol), and the one
/// way to write into a table past its metatable.
const REMOVED: &[&str] = &[
    "loadstring",
    "getfenv",
    "setfenv",
    "newproxy",
    "print",
    "rawset",
];

/// The running scripts of one skin.
pub struct Script {
    lua: Lua,
    budget: Rc<Budget>,
    surfaces: Table,
}

impl Script {
    /// Starts a state and runs the skin's entry file in it.
    pub fn load(package: Rc<dyn Package>) -> Result<Self, ScriptError> {
        let script = Self::new(&package).map_err(|e| ScriptError::from_lua(&e))?;
        script.enter(Entry::Load, |lua| {
            package::load(lua, package.as_ref(), ENTRY)?.call::<()>(())
        })?;
        Ok(script)
    }

    fn new(package: &Rc<dyn Package>) -> mlua::Result<Self> {
        let lua = Lua::new_with(libraries(), LuaOptions::default())?;
        lua.set_compiler(Compiler::new().set_optimization_level(2));
        let globals = lua.globals();
        for name in REMOVED {
            globals.raw_set(*name, Value::Nil)?;
        }
        globals.raw_set("require", package::require(&lua, package.clone())?)?;
        globals.raw_set("read", package::read(&lua, package.clone())?)?;
        let math: Table = globals.raw_get("math")?;
        math.raw_get::<Function>("randomseed")?.call::<()>(SEED)?;
        lua.sandbox(true)?;
        // From here on the globals are the skin's own table in front of the shared ones.
        let surfaces = lua.create_table()?;
        lua.globals().raw_set("surfaces", &surfaces)?;
        lua.set_memory_limit(MEMORY)?;
        let budget = Rc::new(Budget::default());
        let watch = budget.clone();
        lua.set_interrupt(move |lua| watch.check(lua));
        Ok(Self {
            lua,
            budget,
            surfaces,
        })
    }

    /// The skin's function for the surface `name`; None when it does not draw there.
    pub fn surface(&self, name: &str) -> Option<Function> {
        self.surfaces.raw_get(name).ok()
    }

    /// Starts a new frame, whose calls share one amount of time.
    pub fn begin_frame(&self) {
        self.budget.begin_frame();
    }

    /// Runs `call`, which calls into the script, within the time that `entry` has.
    pub fn enter<T>(
        &self,
        entry: Entry,
        call: impl FnOnce(&Lua) -> mlua::Result<T>,
    ) -> Result<T, ScriptError> {
        let result = self.budget.run(entry, || call(&self.lua));
        if matches!(&result, Err(e) if e.kind == ErrorKind::Memory) {
            // What is left is small enough to go on with.
            let _ = self.lua.gc_collect();
        }
        result
    }
}
