//! How long a script may run. Luau asks at every call and at the end of every loop pass whether to
//! go on; a call that ends by itself too late (a long library function asks nothing) fails too.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use mlua::{Lua, VmState};

use super::error::{ErrorKind, ScriptError};

/// The time all calls of one frame share. Loading a skin is not part of a frame.
const FRAME: Duration = Duration::from_millis(30);

/// What the bar calls into a script for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// Running the skin's files.
    Load,
    /// A surface function, a function in a cell, or a list's item.
    Surface,
    /// Going on with one animation.
    Resume,
    Click,
    /// Taking samples of a skin's own scale.
    Scale,
}

impl Entry {
    fn limit(self) -> Duration {
        Duration::from_millis(match self {
            Entry::Load => 200,
            Entry::Surface | Entry::Click => 20,
            Entry::Resume => 5,
            Entry::Scale => 50,
        })
    }
}

/// The deadline of the running call and what is left of the frame.
pub(super) struct Budget {
    deadline: Cell<Option<Instant>>,
    left: Cell<Duration>,
    /// Where the script was when it was first stopped, as `file:line: `.
    stopped_at: RefCell<Option<String>>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            deadline: Cell::default(),
            left: Cell::new(FRAME),
            stopped_at: RefCell::default(),
        }
    }
}

impl Budget {
    pub fn begin_frame(&self) {
        self.left.set(FRAME);
    }

    /// Luau's question whether to go on.
    pub fn check(&self, lua: &Lua) -> mlua::Result<VmState> {
        if self.deadline.get().is_none_or(|at| Instant::now() < at) {
            return Ok(VmState::Continue);
        }
        self.stopped_at
            .borrow_mut()
            .get_or_insert_with(|| position(lua));
        Err(mlua::Error::runtime("ran past its time"))
    }

    pub fn run<T>(
        &self,
        entry: Entry,
        call: impl FnOnce() -> mlua::Result<T>,
    ) -> Result<T, ScriptError> {
        let limit = entry.limit();
        let allowed = if entry == Entry::Load {
            limit
        } else {
            limit.min(self.left.get())
        };
        let over = |at: &str| ScriptError {
            kind: ErrorKind::Budget,
            message: if allowed < limit {
                format!("{at}ran past the frame's {} ms", FRAME.as_millis())
            } else {
                format!("{at}ran past its {} ms", limit.as_millis())
            },
        };
        if allowed.is_zero() {
            return Err(over(""));
        }
        self.stopped_at.take();
        let start = Instant::now();
        self.deadline.set(Some(start + allowed));
        let result = call();
        self.deadline.set(None);
        let took = start.elapsed();
        if entry != Entry::Load {
            self.left.set(self.left.get().saturating_sub(took));
        }
        if took >= allowed {
            return Err(over(&self.stopped_at.take().unwrap_or_default()));
        }
        result.map_err(|e| ScriptError::from_lua(&e))
    }
}

/// The file and line that run now, as `file:line: `; empty when no script does.
pub(super) fn position(lua: &Lua) -> String {
    (0..)
        .map_while(|level| {
            lua.inspect_stack(level, |frame| {
                let file = frame.source().short_src.map(|s| s.into_owned());
                frame.current_line().zip(file)
            })
        })
        .flatten()
        .next()
        .map(|(line, file)| format!("{file}:{line}: "))
        .unwrap_or_default()
}
