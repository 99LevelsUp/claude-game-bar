//! Skin scripts in 4.0: the programs a skin names (`script = "doom:scripts/mugshot.js"`, a chat's
//! `libraries`) run behind one narrow interface, [`SkinScript`].
//!
//! 3.x runs those programs as JavaScript in a worker. 4.0 runs no script VM: each program has a
//! data form next to its JavaScript file, by name (`mugshot.js` has `mugshot.toml`), which the data
//! engine ([`data`]) runs. Skins keep naming the `.js` file; 3.x keeps running it, and the two must
//! give the same output for the inputs the platform passes (its facts, reactions and children as
//! 3.x builds them; an input outside that contract, such as a number given as text where 3.x
//! passes a number, may differ).
//!
//! The interface is the one 3.x's script pass uses (`src/kit/skin/scripts.js`): a call names its
//! entry (`render(input)` for a node's script, `conversations(facts)` for a chat's library), gets
//! the same JSON-shaped input and returns the output as the JavaScript returns it after its JSON
//! round trip, `state` included. [`batch::ScriptRunner`] answers the script pass's `scripts.run`
//! read with these engines: it times each call, turns a script that fails or runs late off as 3.x's
//! script host does, and gives the results 3.x gives; the script pass reports them.

pub mod batch;
pub mod data;

use crate::host::{FsError, Host};
use crate::js::{Obj, Value};

/// The function a call runs: `render(input)` of a node's script, or `conversations(facts)` of a
/// chat's conversation library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Render,
    Conversations,
}

impl Entry {
    /// The function's name, as 3.x calls it.
    pub fn name(self) -> &'static str {
        match self {
            Entry::Render => "render",
            Entry::Conversations => "conversations",
        }
    }

    /// The entry a function name names, or None for a function no entry runs.
    pub fn from_name(name: &str) -> Option<Entry> {
        match name {
            "render" => Some(Entry::Render),
            "conversations" => Some(Entry::Conversations),
            _ => None,
        }
    }
}

/// What a call returns.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// The whole output, as 3.x's script returns it after the JSON round trip (`state` included,
    /// as 3.x keeps it in the node's output).
    pub output: Value,
    /// The state to keep for the node's next call: `Some` when the output carries a `state` (one
    /// that is not a plain object is kept as `{}`), `None` when it carries none and the state kept
    /// before stays.
    pub state: Option<Value>,
}

impl Outcome {
    /// The outcome of an output, its state taken as 3.x's script pass takes it.
    pub fn of(output: Value) -> Outcome {
        let state = match output.as_obj().and_then(|o| o.get("state")) {
            Some(s) if s.is_plain_object() => Some(s.clone()),
            Some(_) => Some(Value::Obj(Obj::new())),
            None => None,
        };
        Outcome { output, state }
    }
}

/// A skin program: a node's script or a chat's conversation library.
pub trait SkinScript {
    /// Does the program define `entry`? 3.x checks this before a call and fails one to a function
    /// the script does not define.
    fn defines(&self, entry: Entry) -> bool;

    /// Runs `entry` on `input` (a node's script input, or the session's facts for
    /// [`Entry::Conversations`]). `expired` tells whether the call has run past its budget, on the
    /// clock of the script host that times it (the engine reads no clock of its own): an engine
    /// whose work can grow asks it as it goes and, once it says so, stops and returns an error
    /// naming the overrun. The script host, reading the same clock, reports such a call as a
    /// timeout. Any other error is what 3.x reports for a script that throws.
    fn call(
        &self,
        entry: Entry,
        input: &Value,
        expired: &mut dyn FnMut() -> bool,
    ) -> Result<Outcome, String>;
}

/// The path of a script file's data form: `<dir>/<name>.toml` for `<dir>/<name>.js`, or None for a
/// file that is not a `.js` script.
pub fn data_form_path(script_file: &str) -> Option<String> {
    let stem = script_file.strip_suffix(".js")?;
    let name_start = stem.rfind(['/', '\\']).map_or(0, |i| i + 1);
    if stem.len() == name_start {
        return None;
    }
    Some(format!("{stem}.toml"))
}

/// The largest data form the engine reads, in bytes. The bundled forms are under 8 KiB; the limit
/// leaves room for far larger libraries while keeping a malformed or hostile form from a game
/// package from stalling the render thread that parses it (parsing is not timed).
pub const MAX_DATA_FORM_BYTES: u64 = 256 * 1024;

/// The engine for the script at `script_file` (a reference already resolved to its file): None
/// when the script has no data form next to it, else the program its data form holds, or why that
/// data form cannot be run (it is larger than [`MAX_DATA_FORM_BYTES`], does not parse, or is not a
/// program the data engine knows).
pub fn load<H: Host + ?Sized>(
    host: &mut H,
    script_file: &str,
) -> Option<Result<Box<dyn SkinScript>, String>> {
    let file = data_form_path(script_file)?;
    let too_large = |size: u64| {
        format!("{file}: the data form is {size} bytes, over the limit of {MAX_DATA_FORM_BYTES}")
    };
    // Refused before it is read when its size already says so.
    if let Ok(st) = host.stat(&file)
        && st.size > MAX_DATA_FORM_BYTES
    {
        return Some(Err(too_large(st.size)));
    }
    match host.read_text(&file) {
        Err(FsError::NotFound) => None,
        Err(e) => Some(Err(format!("{file}: cannot be read: {e}"))),
        Ok(text) if text.len() as u64 > MAX_DATA_FORM_BYTES => {
            Some(Err(too_large(text.len() as u64)))
        }
        Ok(text) => Some(
            data::DataScript::parse(&text)
                .map(|s| Box::new(s) as Box<dyn SkinScript>)
                .map_err(|e| format!("{file}: {e}")),
        ),
    }
}
