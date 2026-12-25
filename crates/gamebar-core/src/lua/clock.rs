//! What the time of a script is measured with. The limits are for the work a script makes, so they
//! count the time of the processor: on a crowded computer the clock on the wall also counts what
//! others do. That one only has the last word when a call takes many times longer than it may.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// How many times its limit something may take on the clock while the processor does other work.
const PATIENCE: u32 = 10;

/// The clocks of the thread that runs the scripts. Nothing else stops a script: with a clock that
/// stands still it may run for ever.
pub trait Clock {
    /// The time since a moment that stays the same.
    fn now(&self) -> Duration;

    /// The time the processor has worked for this thread. Asking for it may take longer.
    fn worked(&self) -> Duration;
}

/// A clock that goes on by the same step whenever it is asked, and not between. With it a script
/// has the same time on every computer.
pub struct StepClock {
    now: Cell<Duration>,
    worked: Cell<Duration>,
    step: Duration,
}

impl StepClock {
    pub fn new(step: Duration) -> Self {
        Self {
            now: Cell::default(),
            worked: Cell::default(),
            step,
        }
    }

    /// A clock that stands still but for what it is told, for a script that ends by itself.
    pub fn standing() -> Self {
        Self::new(Duration::ZERO)
    }

    /// Lets `time` pass in which the processor works for the script.
    pub fn work(&self, time: Duration) {
        self.worked.set(self.worked.get() + time);
        self.wait(time);
    }

    /// Lets `time` pass in which the processor works for others.
    pub fn wait(&self, time: Duration) {
        self.now.set(self.now.get() + time);
    }
}

impl Clock for StepClock {
    fn now(&self) -> Duration {
        self.work(self.step);
        self.now.get()
    }

    fn worked(&self) -> Duration {
        self.worked.get()
    }
}

/// An amount of time: of the processor, and on the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Time {
    pub worked: Duration,
    pub passed: Duration,
}

impl Time {
    /// What something may take whose limit is `limit`.
    pub const fn within(limit: Duration) -> Self {
        Self {
            worked: limit,
            passed: limit.saturating_mul(PATIENCE),
        }
    }

    pub fn now(clock: &dyn Clock) -> Self {
        Self {
            worked: clock.worked(),
            passed: clock.now(),
        }
    }

    /// The time from the moment `self` to `now`. The processor cannot have worked for longer than it is, so
    /// a clock that errs there makes no limit shorter than it is on the wall.
    pub fn until(self, now: Self) -> Self {
        let took = now.less(self);
        Self {
            worked: took.worked.min(took.passed),
            ..took
        }
    }

    pub fn less(self, other: Self) -> Self {
        Self {
            worked: self.worked.saturating_sub(other.worked),
            passed: self.passed.saturating_sub(other.passed),
        }
    }

    pub fn min(self, other: Self) -> Self {
        Self {
            worked: self.worked.min(other.worked),
            passed: self.passed.min(other.passed),
        }
    }

    pub fn is_over(self) -> bool {
        self.worked.is_zero() || self.passed.is_zero()
    }
}

/// Watches that something ends within its time.
#[derive(Clone)]
pub(super) struct Watch {
    clock: Rc<dyn Clock>,
    start: Time,
    allowed: Time,
    /// Before this moment on the clock its time cannot be over.
    look_at: Cell<Duration>,
}

impl Watch {
    pub fn start(clock: Rc<dyn Clock>, allowed: Time) -> Self {
        let now = Time::now(clock.as_ref());
        Self::start_at(clock, now, allowed)
    }

    pub fn start_at(clock: Rc<dyn Clock>, start: Time, allowed: Time) -> Self {
        Self {
            look_at: Cell::new(start.passed + allowed.worked.min(allowed.passed)),
            clock,
            start,
            allowed,
        }
    }

    pub fn elapsed(&self) -> Time {
        self.start.until(Time::now(self.clock.as_ref()))
    }

    pub fn left_at(&self, now: Time) -> Time {
        self.allowed.less(self.start.until(now))
    }

    #[cfg(test)]
    pub fn end(&self) -> Duration {
        self.start.passed + self.allowed.passed
    }

    /// Whether its time is over. This is asked very often: the processor's time is only looked at
    /// when it can be.
    pub fn is_over(&self) -> bool {
        let now = self.clock.now();
        if now < self.look_at.get() {
            return false;
        }
        let left = self.allowed.less(self.elapsed());
        self.look_at.set(now + left.worked.min(left.passed));
        left.is_over()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn only_work_counts_until_it_takes_many_times_as_long() {
        let clock = Rc::new(StepClock::standing());
        let watch = Watch::start(clock.clone(), Time::within(20 * MS));
        clock.work(19 * MS);
        clock.wait(100 * MS);
        assert!(!watch.is_over());
        clock.work(MS);
        assert!(watch.is_over());
        let watch = Watch::start(clock.clone(), Time::within(20 * MS));
        clock.wait(199 * MS);
        assert!(!watch.is_over());
        clock.wait(MS);
        assert!(watch.is_over());
    }

    /// A clock whose time of the processor is wrong.
    struct Wrong(StepClock, u32);

    impl Clock for Wrong {
        fn now(&self) -> Duration {
            self.0.now()
        }

        fn worked(&self) -> Duration {
            self.0.now() * self.1
        }
    }

    #[test]
    fn a_wrong_time_of_the_processor_shortens_and_ends_nothing() {
        for (times, last) in [(0, 199), (1000, 19)] {
            let clock = Rc::new(Wrong(StepClock::standing(), times));
            let watch = Watch::start(clock.clone(), Time::within(20 * MS));
            clock.0.wait(last * MS);
            assert!(!watch.is_over(), "{times}");
            assert!(
                !watch.left_at(Time::now(clock.as_ref())).is_over(),
                "{times}"
            );
            clock.0.wait(MS);
            assert!(watch.is_over(), "{times}");
        }
    }
}
