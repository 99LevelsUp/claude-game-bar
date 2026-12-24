//! How long the parts of a frame take, for those who make skins.

use std::fmt;
use std::time::Duration;

/// How long something took each time it was done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Took {
    pub last: Duration,
    pub most: Duration,
    pub total: Duration,
    pub count: usize,
}

impl Took {
    pub fn note(&mut self, time: Duration) {
        self.last = time;
        self.most = self.most.max(time);
        self.total += time;
        self.count += 1;
    }
}

impl fmt::Display for Took {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        let (last, most) = (ms(self.last), ms(self.most));
        let mean = ms(self.total) / self.count.max(1) as f64;
        let count = self.count;
        write!(
            f,
            "{last:.2} ms (mean {mean:.2} ms, at most {most:.2} ms, {count}x)"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_time_the_mean_and_the_longest_one_are_told() {
        let mut took = Took::default();
        for micros in [500, 2500, 1200] {
            took.note(Duration::from_micros(micros));
        }
        assert_eq!(
            took.to_string(),
            "1.20 ms (mean 1.40 ms, at most 2.50 ms, 3x)"
        );
    }
}
