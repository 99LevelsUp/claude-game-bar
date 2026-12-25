//! How long a script may run. Luau asks at every call and at the end of every loop pass whether to
//! go on; a call that ends by itself too late (a long library function asks nothing) fails too.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use mlua::{Lua, VmState};

use super::clock::{Clock, Time, Watch};
use super::error::{ErrorKind, ScriptError, shortened};

/// The time all calls of one frame share. Loading a skin is not part of a frame.
const FRAME: Time = Time::within(Duration::from_millis(30));

/// What the bar calls into a script for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Entry {
    /// Running the skin's files.
    Load,
    /// A surface function.
    Surface,
    /// A function in a cell, or one for a list's item.
    Part,
    /// Going on with one animation.
    Resume,
    Click,
    /// Taking samples of a skin's own scale.
    Scale,
}

impl Entry {
    pub(super) fn limit(self) -> Duration {
        Duration::from_millis(match self {
            Entry::Load => 200,
            Entry::Surface | Entry::Part | Entry::Click => 20,
            Entry::Resume => 5,
            Entry::Scale => 50,
        })
    }

    /// On the clock a call may take as long as a whole frame: how long a busy computer lets it wait
    /// does not depend on how much it has to do.
    fn time(self) -> Time {
        let own = Time::within(self.limit());
        match self {
            Entry::Load => own,
            _ => Time {
                passed: FRAME.passed,
                ..own
            },
        }
    }
}

/// The time of the running call and what is left of the frame.
pub(super) struct Budget {
    clock: Rc<dyn Clock>,
    /// None while no call runs; a script that runs all the same is stopped.
    running: RefCell<Option<Watch>>,
    left: Cell<Time>,
    calls: Cell<usize>,
    /// Where the script was when it was first stopped, as `file:line: `.
    stopped_at: RefCell<Option<String>>,
}

impl Budget {
    pub fn new(clock: Rc<dyn Clock>) -> Self {
        Self {
            clock,
            running: RefCell::default(),
            left: Cell::new(FRAME),
            calls: Cell::default(),
            stopped_at: RefCell::default(),
        }
    }

    pub fn clock(&self) -> &Rc<dyn Clock> {
        &self.clock
    }

    pub fn begin_frame(&self) {
        self.left.set(FRAME);
    }

    /// Luau's question whether to go on.
    pub fn check(&self, lua: &Lua) -> mlua::Result<VmState> {
        match self.running.borrow().as_ref() {
            None => return Err(mlua::Error::runtime("a script runs outside a call")),
            Some(watch) if !watch.is_over() => return Ok(VmState::Continue),
            Some(_) => {}
        }
        self.stopped_at
            .borrow_mut()
            .get_or_insert_with(|| position(lua));
        Err(mlua::Error::runtime("ran past its time"))
    }

    /// Runs `call` until the time of `entry`, of the frame or of the call around it is over, whichever
    /// comes first. What runs inside another call is part of that call's time.
    pub fn run<T>(
        &self,
        entry: Entry,
        call: impl FnOnce() -> mlua::Result<T>,
    ) -> Result<T, ScriptError> {
        let own = entry.time();
        // One moment for both, so that a call inside another cannot last longer than that one.
        let now = Time::now(self.clock.as_ref());
        let outer = self.running.borrow().as_ref().map(|w| w.left_at(now));
        let rest = match outer {
            Some(left) => left,
            None if entry == Entry::Load => own,
            None => self.left.get(),
        };
        let allowed = own.min(rest);
        let over = |at: &str, is_on_the_clock: bool| {
            let (limit, own, frame, by) = if is_on_the_clock {
                (allowed.passed, own.passed, FRAME.passed, " on the clock")
            } else {
                (allowed.worked, own.worked, FRAME.worked, "")
            };
            let whose = match outer {
                _ if limit == own => format!("its {} ms{by}", own.as_millis()),
                Some(_) => "the time of the call around it".to_string(),
                None => format!("the frame's {} ms{by}", frame.as_millis()),
            };
            ScriptError {
                kind: ErrorKind::Budget,
                message: format!("{at}ran past {whose}"),
            }
        };
        // An animation that is stopped is over, so it does not start in what is left of a frame, and
        // not either when others waited so long that a busy computer may not let it finish.
        let needs = Time::within(entry.limit());
        let is_cut = allowed.worked < needs.worked || allowed.passed < needs.passed;
        if entry == Entry::Resume && outer.is_none() && is_cut {
            return Err(over("", allowed.worked >= needs.worked));
        }
        if allowed.is_over() {
            return Err(over("", !allowed.worked.is_zero()));
        }
        self.stopped_at.take();
        self.calls.set(self.calls.get() + 1);
        let watch = Watch::start_at(self.clock.clone(), now, allowed);
        let around = self.running.replace(Some(watch.clone()));
        let result = call().map_err(|e| ScriptError::from_lua(&e));
        self.running.replace(around);
        let took = watch.elapsed();
        if outer.is_none() && entry != Entry::Load {
            self.charge(took);
        }
        // A full memory needs more than a stop, however long the call took.
        let is_out_of_memory = matches!(&result, Err(e) if e.kind == ErrorKind::Memory);
        let left = allowed.less(took);
        if left.is_over() && !is_out_of_memory {
            let at = self.stopped_at.take().unwrap_or_default();
            return Err(over(&at, !left.worked.is_zero()));
        }
        result
    }

    /// How many calls ran so far.
    pub fn calls(&self) -> usize {
        self.calls.get()
    }

    /// Takes `time` from what is left of the frame.
    fn charge(&self, time: Time) {
        self.left.set(self.left.get().less(time));
    }

    /// Runs `work` of the bar that the scripts pay for.
    pub fn charged<T>(&self, work: impl FnOnce() -> T) -> T {
        let start = Time::now(self.clock.as_ref());
        let result = work();
        self.charge(start.until(Time::now(self.clock.as_ref())));
        result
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
    use super::super::clock::StepClock;
    use super::*;

    /// A clock that loses 10 ms whenever it is asked.
    struct Slow(StepClock);

    impl Clock for Slow {
        fn now(&self) -> Duration {
            self.0.wait(Duration::from_millis(10));
            self.0.now()
        }

        fn worked(&self) -> Duration {
            self.0.now()
        }
    }

    #[test]
    fn a_call_inside_another_ends_no_later() {
        let budget = Budget::new(Rc::new(Slow(StepClock::standing())));
        let end = |watch: &Option<Watch>| watch.as_ref().unwrap().end();
        let ends = budget.run(Entry::Load, || {
            let outer = end(&budget.running.borrow());
            let mut inner = None;
            let _ = budget.run(Entry::Load, || {
                inner = Some(end(&budget.running.borrow()));
                Ok(())
            });
            assert_eq!(inner, Some(outer));
            Ok(())
        });
        assert!(ends.is_ok());
    }

    #[test]
    fn an_animation_starts_only_with_all_of_its_time() {
        let clock = Rc::new(StepClock::standing());
        let budget = Budget::new(clock.clone());
        budget.charged(|| clock.work(FRAME.worked - Entry::Resume.limit()));
        assert!(budget.run(Entry::Resume, || Ok(())).is_ok());
        budget.charged(|| clock.work(Duration::from_nanos(1)));
        let late = budget.run(Entry::Resume, || Ok(())).unwrap_err();
        assert_eq!(late.message, "ran past the frame's 30 ms");
        assert_eq!(budget.calls(), 1);
        assert!(budget.run(Entry::Surface, || Ok(())).is_ok());

        // The others only waited: 50 ms on the clock are enough, less is not.
        budget.begin_frame();
        budget.charged(|| clock.wait(Duration::from_millis(250)));
        assert!(budget.run(Entry::Resume, || Ok(())).is_ok());
        budget.charged(|| clock.wait(Duration::from_nanos(1)));
        let late = budget.run(Entry::Resume, || Ok(())).unwrap_err();
        assert_eq!(late.message, "ran past the frame's 300 ms on the clock");
        assert_eq!(budget.calls(), 3);
        assert!(budget.run(Entry::Surface, || Ok(())).is_ok());
    }
}
