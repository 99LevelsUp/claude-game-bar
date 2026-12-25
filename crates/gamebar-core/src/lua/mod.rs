//! A skin's scripts: one sandboxed Luau state per skin, whose every call has a deadline and whose
//! memory has a cap.
//!
//! The state holds a chosen part of Luau's library and nothing that reaches out of it; a script
//! reads and writes files of its own package only, through [`Package`]. A script that breaks a rule
//! fails its call, never the bar.

mod animate;
mod budget;
mod clock;
mod decor;
mod element;
mod error;
mod graph;
mod images;
mod layout;
mod level;
mod list;
mod literal;
mod metrics;
mod package;
mod paint;
mod picture;
mod report;
mod scheduler;
mod stage;
mod text;
mod tree;
mod vars;
mod vars_merge;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use mlua::{Function, Lua, LuaOptions, StdLib, Table, Value, chunk::Compiler};

pub use budget::Entry;
pub use clock::{Clock, StepClock};
pub use element::{Change, Measured};
pub use error::{ErrorKind, ScriptError};
pub use literal::{Key, Literal, parse};
pub use package::{Done, Package, reason};
pub use scheduler::{Frame, Surface};
pub use stage::{Skin, Stage};
pub use tree::{DEPTH, ELEMENTS, TEXT};
pub use vars::{LEVELS as VARS_LEVELS, Param, ParamKind, Vars};
pub use vars_merge::{
    Changes, ENTRIES as VARS_ENTRIES, MOST as VARS_SIZE, Merged, Over, Stored, merge as merge_vars,
    over as vars_over, text_of as vars_text,
};

use crate::metrics::catalogue::Metric;
use crate::metrics::value::MetricValue;
use animate::Animation;
use budget::{Budget, fail};
use element::{Context, Kind};
use images::Images;
use level::Scales;
use metrics::{Field, Place};
use report::Timing;
use scheduler::{Built, Dependency, Reads};
use tree::Tree;

/// The file a skin starts with.
pub const ENTRY: &str = "skin.luau";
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
/// functions' environments, values that are no tables but have a metatable, the process's output
/// (which carries the bar's protocol), and the one way to write into a table past its metatable.
const REMOVED: &[&str] = &[
    "loadstring",
    "getfenv",
    "setfenv",
    "newproxy",
    "print",
    "rawset",
];

/// What a skin's functions and the bar both reach. Nothing here stays borrowed while a script runs.
#[derive(Default)]
struct Shared {
    tree: RefCell<Tree>,
    context: RefCell<Context>,
    animations: RefCell<Vec<Animation>>,
    /// The coroutines that have not ended.
    live: Cell<usize>,
    /// The surface for which a script runs now.
    running: Cell<Option<Surface>>,
    /// Whether a surface function runs, whose reads are noted in `reads`.
    is_building: Cell<bool>,
    reads: RefCell<Reads>,
    /// The item that a list's function runs for, and the fields of it that it read.
    item: RefCell<Option<(Rc<Place>, Vec<Dependency>)>>,
    /// The metrics read anywhere else, which stay demanded.
    used: RefCell<BTreeSet<&'static str>>,
    /// The seconds between two readings that the skin asked for.
    every: RefCell<BTreeMap<&'static str, f64>>,
    is_demand_new: Cell<bool>,
    /// The surfaces that `refresh` asked to build again.
    asked: RefCell<BTreeSet<Surface>>,
    /// Whether the trees may differ from what was last read of them.
    is_touched: Cell<bool>,
    /// Whether the items of the lists may be others than those that are built.
    are_lists_due: Cell<bool>,
    /// Whether `vars` may differ from what was last read of it.
    are_vars_touched: Cell<bool>,
    /// What reading `measured` found changed since the trees were last compared.
    missed: Cell<Change>,
}

impl Shared {
    fn note_read(&self, metric: &'static Metric, value: Option<&MetricValue>) {
        if self.is_building.get() {
            self.reads.borrow_mut().note(metric, value);
        } else if self.used.borrow_mut().insert(metric.key) {
            self.is_demand_new.set(true);
        }
    }

    /// Notes that a script read `field`, on which only the item it runs for can depend.
    fn note_field(&self, field: &Field, value: Option<&MetricValue>) {
        if let Some((item, reads)) = &mut *self.item.borrow_mut()
            && item.key == field.item.key
            && !reads.iter().any(|d| d.key == field.name)
        {
            reads.push(Dependency::read(field.name, value));
        }
    }
}

/// `el.measured`: a table with the room the element needs.
fn measured(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Function> {
    let shared = shared.clone();
    lua.create_function(move |lua, el: Value| {
        let context = shared.context.borrow().clone();
        let read = shared.tree.borrow_mut().measure_now(&el, &context);
        let (m, change) = read.map_err(|e| fail(lua, e))?;
        if change != Change::None {
            // The walk at the end of the frame will find it as it is now, and not as changed.
            shared.missed.set(shared.missed.get().max(change));
        }
        let max = match m.max_ch_width {
            usize::MAX => f64::INFINITY,
            max => max as f64,
        };
        let table = lua.create_table_from([
            ("ch_width", m.ch_width as f64),
            ("min_ch_width", m.min_ch_width as f64),
            ("max_ch_width", max),
            ("ch_height", m.ch_height as f64),
            ("min_ch_height", m.min_ch_height as f64),
        ])?;
        table.set_readonly(true);
        Ok(table)
    })
}

/// `refresh(name)`: builds one surface again in the next frame, or all of them.
fn refresh(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Function> {
    let shared = shared.clone();
    lua.create_function(move |lua, name: Option<String>| {
        let all = Surface::ALL.into_iter();
        let named: Vec<_> = all
            .filter(|s| name.as_deref().is_none_or(|n| n == s.name()))
            .collect();
        if named.is_empty() {
            let name = name.unwrap_or_default();
            return Err(fail(lua, format_args!("there is no surface {name:?}")));
        }
        shared.asked.borrow_mut().extend(named);
        Ok(())
    })
}

/// The running scripts of one skin.
pub struct Script {
    lua: Lua,
    budget: Rc<Budget>,
    /// Calls a scale for all its samples.
    sample: Function,
    surfaces: Table,
    shared: Rc<Shared>,
    vars: RefCell<vars::State>,
    built: RefCell<Vec<Built>>,
    /// The metrics that were demanded last.
    demanded: RefCell<BTreeSet<&'static str>>,
    walks: Cell<usize>,
    /// The time of the first frame and of the last one.
    times: Cell<Option<(f64, f64)>>,
    /// Whether the memory was full once: nothing runs in the state any more.
    is_full: Cell<bool>,
    timing: RefCell<Timing>,
}

/// How often something was done since the skin was loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    /// Calls into the scripts.
    pub calls: usize,
    /// Comparisons of the trees.
    pub walks: usize,
    /// Elements measured.
    pub measures: usize,
    /// Needs of elements that layouts worked out.
    pub work: usize,
}

impl Script {
    /// Starts a state and runs the skin's entry file in it. The limits of time go by `clock`.
    pub fn load(
        package: Rc<dyn Package>,
        vars: Vars,
        clock: Rc<dyn Clock>,
    ) -> Result<Self, ScriptError> {
        let script = Self::new(&package, vars, clock).map_err(|e| ScriptError::from_lua(&e))?;
        script.run(package.as_ref())?;
        Ok(script)
    }

    /// Starts another state in place of this one, with its variables and the last values.
    fn start_again(&self, package: Rc<dyn Package>) -> Result<Self, ScriptError> {
        let old = self.vars.borrow();
        let clock = self.budget.clock().clone();
        let script = Self::new(&package, old.vars(), clock);
        let script = script.map_err(|e| ScriptError::from_lua(&e))?;
        script.vars.borrow_mut().go_on_from(&old);
        script.shared.context.replace_with(|new| Context {
            images: new.images.clone(),
            ..self.shared.context.borrow().clone()
        });
        script.shared.is_demand_new.set(true);
        script.run(package.as_ref())?;
        Ok(script)
    }

    fn run(&self, package: &dyn Package) -> Result<(), ScriptError> {
        self.enter(Entry::Load, |lua| {
            package::load(lua, package, ENTRY)?.call::<()>(())
        })
    }

    fn new(package: &Rc<dyn Package>, vars: Vars, clock: Rc<dyn Clock>) -> mlua::Result<Self> {
        let lua = Lua::new_with(libraries(), LuaOptions::default())?;
        // The compiler turns a call of a function it knows into an instruction that never looks at
        // the global. One that is only removed could still be called.
        let compiler = Compiler::new().set_optimization_level(2);
        // It also looks up a field of a global only once, which these change under it.
        let compiler = compiler.set_mutable_globals(["vars", "metrics", "surfaces"]);
        lua.set_compiler(compiler.set_disabled_builtins(REMOVED.iter().copied()));
        let shared = Rc::new(Shared::default());
        shared.context.borrow_mut().images = Rc::new(Images::new(package.clone()));
        let globals = lua.globals();
        let sample = Self::add_interface(&lua, &shared)?;
        for name in REMOVED {
            globals.raw_set(*name, Value::Nil)?;
        }
        globals.raw_set("require", package::require(&lua, package.clone())?)?;
        globals.raw_set("read", package::read(&lua, package.clone())?)?;
        globals.raw_set("write", package::write(&lua, &shared, package.clone())?)?;
        let math: Table = globals.raw_get("math")?;
        math.raw_get::<Function>("randomseed")?.call::<()>(SEED)?;
        lua.sandbox(true)?;
        // From here on the globals are the skin's own table in front of the shared ones.
        let surfaces = lua.create_table()?;
        lua.globals().raw_set("surfaces", &surfaces)?;
        let (vars, vars_table) = vars::State::new(&lua, vars, clock.clone())?;
        lua.globals().raw_set("vars", &vars_table)?;
        lua.set_memory_limit(MEMORY)?;
        let budget = Rc::new(Budget::new(clock));
        let watch = budget.clone();
        lua.set_interrupt(move |lua| watch.check(lua));
        Ok(Self {
            lua,
            budget,
            sample,
            surfaces,
            shared,
            vars: RefCell::new(vars),
            built: RefCell::default(),
            demanded: RefCell::default(),
            walks: Cell::default(),
            times: Cell::default(),
            is_full: Cell::default(),
            timing: RefCell::default(),
        })
    }

    /// Puts what a skin builds with among the globals. Returns the function that samples a
    /// scale.
    fn add_interface(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Function> {
        let globals = lua.globals();
        let prelude = lua.load(include_str!("prelude.luau")).set_name("=bar");
        let names = lua.create_sequence_from(Kind::ALL.map(Kind::name))?;
        let rawset: Function = globals.raw_get("rawset")?;
        let (made, wait, sample): (Table, Function, Function) =
            prelude.call((names, measured(lua, shared)?, rawset))?;
        let mut kinds = HashMap::new();
        for kind in Kind::ALL {
            let made: Table = made.raw_get(kind.name())?;
            globals.raw_set(kind.name(), made.raw_get::<Function>("make")?)?;
            let meta: Table = made.raw_get("mt")?;
            kinds.insert(meta.to_pointer() as usize, kind);
        }
        globals.raw_set("wait", wait)?;
        let library = include_str!("../../../../skin-lib/stdlib.luau");
        let library: Table = lua.load(library).set_name("=stdlib").call(())?;
        for pair in library.pairs::<String, Function>() {
            let (name, function) = pair?;
            globals.raw_set(name, function)?;
        }
        let scales = Scales::new(&library.raw_get("linear")?, &library.raw_get("log")?);
        *shared.tree.borrow_mut() = Tree::new(Rc::new(kinds), scales);
        globals.raw_set("animate", animate::animate(lua, shared)?)?;
        globals.raw_set("refresh", refresh(lua, shared)?)?;
        globals.raw_set("metrics", metrics::table(lua, shared)?)?;
        globals.raw_set("history", metrics::history(lua, shared)?)?;
        Ok(sample)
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
        self.shared.is_touched.set(true);
        self.shared.are_vars_touched.set(true);
        let (start, calls) = (self.budget.clock().now(), self.budget.calls());
        let result = self.budget.run(entry, || call(&self.lua));
        // One that there was no time for did not run.
        if self.budget.calls() != calls {
            let surface = self.shared.running.get();
            self.timing.borrow_mut().note_call(
                surface,
                entry,
                self.budget.clock().now().saturating_sub(start),
            );
        }
        if matches!(&result, Err(e) if e.kind == ErrorKind::Memory) {
            self.is_full.set(true);
            // It stays until its successor starts, and need not hold what nothing reaches.
            let _ = self.lua.gc_collect();
        }
        result
    }

    /// Runs `call` for `surface`: what it starts belongs there, and what a surface function reads
    /// is what the surface depends on.
    fn enter_as<T>(
        &self,
        surface: Option<Surface>,
        entry: Entry,
        call: impl FnOnce(&Lua) -> mlua::Result<T>,
    ) -> Result<T, ScriptError> {
        let running = self.shared.running.replace(surface);
        let is_building = matches!(entry, Entry::Surface | Entry::Part);
        let is_building = self.shared.is_building.replace(is_building);
        let result = self.enter(entry, call);
        self.shared.is_building.set(is_building);
        self.shared.running.set(running);
        result
    }

    /// Whether the memory was full. The state then only draws what it last had.
    fn is_full(&self) -> bool {
        self.is_full.get()
    }

    pub fn counts(&self) -> Counts {
        Counts {
            calls: self.budget.calls(),
            walks: self.walks.get(),
            measures: self.shared.tree.borrow().measures(),
            work: self.shared.tree.borrow().work(),
        }
    }

    /// The memory the state holds after everything unreachable was freed.
    pub fn memory(&self) -> usize {
        let _ = self.lua.gc_collect();
        let _ = self.lua.gc_collect();
        self.lua.used_memory()
    }
}
