//! How long a script may run. Luau asks at every call and at the end of every loop pass whether to
//! go on; a call that ends by itself too late (a long library function asks nothing) fails too.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use mlua::{Lua, VmState};

use super::error::{ErrorKind, ScriptError, shortened};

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
    /// None while no call runs; a script that runs all the same is stopped.
    deadline: Cell<Option<Instant>>,
    left: Cell<Duration>,
    calls: Cell<usize>,
    /// Where the script was when it was first stopped, as `file:line: `.
    stopped_at: RefCell<Option<String>>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            deadline: Cell::default(),
            left: Cell::new(FRAME),
            calls: Cell::default(),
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
        let Some(deadline) = self.deadline.get() else {
            return Err(mlua::Error::runtime("a script runs outside a call"));
        };
        if Instant::now() < deadline {
            return Ok(VmState::Continue);
        }
        self.stopped_at
            .borrow_mut()
            .get_or_insert_with(|| position(lua));
        Err(mlua::Error::runtime("ran past its time"))
    }

    /// Runs `call` until the deadline of `entry`, of the frame or of the call around it, whichever
    /// comes first. What runs inside another call is part of that call's time.
    pub fn run<T>(
        &self,
        entry: Entry,
        call: impl FnOnce() -> mlua::Result<T>,
    ) -> Result<T, ScriptError> {
        let start = Instant::now();
        let outer = self.deadline.get();
        let limit = entry.limit();
        let rest = match outer {
            Some(at) => at.saturating_duration_since(start),
            None if entry == Entry::Load => limit,
            None => self.left.get(),
        };
        let allowed = limit.min(rest);
        let over = |at: &str| {
            let whose = match outer {
                _ if allowed == limit => format!("its {} ms", limit.as_millis()),
                Some(_) => "the time of the call around it".to_string(),
                None => format!("the frame's {} ms", FRAME.as_millis()),
            };
            ScriptError {
                kind: ErrorKind::Budget,
                message: format!("{at}ran past {whose}"),
            }
        };
        // An animation that is stopped is over, so it does not start in what is left of a frame.
        let is_cut = entry == Entry::Resume && outer.is_none() && allowed < limit;
        if allowed.is_zero() || is_cut {
            return Err(over(""));
        }
        self.stopped_at.take();
        self.calls.set(self.calls.get() + 1);
        self.deadline.set(Some(start + allowed));
        let result = call().map_err(|e| ScriptError::from_lua(&e));
        self.deadline.set(outer);
        let took = start.elapsed();
        if outer.is_none() && entry != Entry::Load {
            self.charge(took);
        }
        // A full memory needs more than a stop, however long the call took.
        let is_out_of_memory = matches!(&result, Err(e) if e.kind == ErrorKind::Memory);
        if took >= allowed && !is_out_of_memory {
            return Err(over(&self.stopped_at.take().unwrap_or_default()));
        }
        result
    }

    /// Runs the bar's own Luau, which ends by itself. Its caller charges for it.
    pub fn run_own<T>(&self, call: impl FnOnce() -> mlua::Result<T>) -> mlua::Result<T> {
        let until = Instant::now() + Entry::Load.limit();
        let outer = self.deadline.replace(Some(until));
        let result = call();
        self.deadline.set(outer);
        result
    }

    /// How many calls ran so far.
    pub fn calls(&self) -> usize {
        self.calls.get()
    }

    /// Takes `time` from what is left of the frame.
    pub fn charge(&self, time: Duration) {
        self.left.set(self.left.get().saturating_sub(time));
    }
}

/// An error of the script's own doing, with the place it called from.
pub(super) fn fail(lua: &Lua, what: impl std::fmt::Display) -> mlua::Error {
    // A skin that catches it holds it, outside the memory that is counted.
    let text = format!("{}{what}", position(lua));
    mlua::Error::runtime(shortened(&text))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_animation_starts_only_with_all_of_its_time() {
        let budget = Budget::default();
        budget.charge(FRAME - Entry::Resume.limit());
        assert!(budget.run(Entry::Resume, || Ok(())).is_ok());
        budget.charge(Duration::from_nanos(1));
        let late = budget.run(Entry::Resume, || Ok(())).unwrap_err();
        assert_eq!(late.message, "ran past the frame's 30 ms");
        assert_eq!(budget.calls(), 1);
        assert!(budget.run(Entry::Surface, || Ok(())).is_ok());
    }
}
