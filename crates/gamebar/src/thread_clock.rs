//! The clocks of the running thread, for the limits of the scripts.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gamebar_core::lua::Clock;

/// The time on the clock and the time the processor worked for the thread that asks.
pub struct ThreadClock {
    start: Instant,
    /// What the system told last. It stays when there is no answer, so that the time does not jump
    /// and the limits go by the clock meanwhile.
    worked: Cell<Duration>,
    #[cfg(windows)]
    cycles_per_ms: f64,
}

impl Clock for ThreadClock {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    fn worked(&self) -> Duration {
        self.keep(self.processor_time())
    }
}

impl ThreadClock {
    fn keep(&self, told: Option<Duration>) -> Duration {
        self.worked.set(told.unwrap_or(self.worked.get()));
        self.worked.get()
    }
}

#[cfg(unix)]
impl ThreadClock {
    #[expect(clippy::new_without_default, reason = "it reads a clock")]
    pub fn new() -> Self {
        let clock = Self {
            start: Instant::now(),
            worked: Cell::default(),
        };
        clock.worked();
        clock
    }

    fn processor_time(&self) -> Option<Duration> {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `time` is a valid place for the answer.
        let failed = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
        (failed == 0).then(|| Duration::new(time.tv_sec as u64, time.tv_nsec as u32))
    }
}

/// Windows tells the time of a thread in steps of 15.6 ms, too coarse for limits of 5 and 20 ms, and
/// its cycles exactly. How many there are in a second it does not say, and a processor may change it.
/// So they are counted for a moment, which is only an estimate: where it is wrong, a limit lies
/// between the one on the clock and the longest one there.
#[cfg(windows)]
impl ThreadClock {
    #[expect(clippy::new_without_default, reason = "it measures the processor")]
    pub fn new() -> Self {
        let clock = Self {
            start: Instant::now(),
            worked: Cell::default(),
            cycles_per_ms: cycles_per_ms(),
        };
        clock.worked();
        clock
    }

    fn processor_time(&self) -> Option<Duration> {
        let ms = cycles()? as f64 / self.cycles_per_ms;
        Some(Duration::from_secs_f64(ms / 1000.0))
    }
}

#[cfg(windows)]
fn cycles() -> Option<u64> {
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

    let mut cycles = 0;
    // SAFETY: `cycles` is a valid place for the answer.
    let is_told = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) } != 0;
    is_told.then_some(cycles)
}

/// The most cycles there are in a millisecond in any of a few short tries. In one that is
/// interrupted there are fewer.
#[cfg(windows)]
fn cycles_per_ms() -> f64 {
    const TRY: Duration = Duration::from_micros(100);

    let tries = (0..5).filter_map(|_| {
        let (start, before) = (Instant::now(), cycles()?);
        while start.elapsed() < TRY {
            std::hint::spin_loop();
        }
        let counted = cycles()?.saturating_sub(before) as f64;
        Some(counted / (start.elapsed().as_secs_f64() * 1000.0))
    });
    tries.fold(1.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_counts_the_work_of_the_thread_and_not_its_sleep() {
        let clock = ThreadClock::new();
        let (start, worked) = (clock.now(), clock.worked());
        std::thread::sleep(Duration::from_millis(100));
        assert!(clock.now() - start >= Duration::from_millis(100));
        assert!(clock.worked() - worked < Duration::from_millis(20));
        // Of work at least half is counted. It is tried for so short a time that a crowded computer
        // often lets the thread work all of it, and until it did.
        let is_counted = || {
            let (start, worked) = (clock.now(), clock.worked());
            while clock.now() - start < Duration::from_millis(1) {
                std::hint::spin_loop();
            }
            clock.worked() - worked >= Duration::from_micros(500)
        };
        while !is_counted() {
            assert!(clock.now() < Duration::from_secs(30));
        }
    }

    #[test]
    fn it_stands_still_while_the_system_tells_nothing() {
        let clock = ThreadClock::new();
        let told = clock.keep(Some(Duration::from_secs(7)));
        assert_eq!(clock.keep(None), told);
        assert_eq!(clock.keep(Some(told * 2)), told * 2);
    }
}
