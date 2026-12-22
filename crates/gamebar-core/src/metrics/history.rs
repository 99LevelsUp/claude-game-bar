//! What the metrics were: one number for each second, kept while a skin asks for it.

use std::collections::{BTreeMap, VecDeque};

use super::catalogue::Metric;
use super::value::{Kind, MetricValue, Values};

/// The longest span of a history, in seconds: the 5-hour limit fits into it.
pub const LONGEST: usize = 6 * 60 * 60;

/// So many seconds without a reading are taken for the unsteadiness of the refreshes; after more
/// the values between are not known.
const BRIDGED: i64 = 3;

/// The readings that a sum counts are at least this far apart: each stands for the second up to it.
const APART: f64 = 0.9;

/// How several seconds become one number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Aggregate {
    Sum,
    Avg,
    Max,
    Last,
}

impl Aggregate {
    pub fn named(name: &str) -> Option<Aggregate> {
        Some(match name {
            "sum" => Aggregate::Sum,
            "avg" => Aggregate::Avg,
            "max" => Aggregate::Max,
            "last" => Aggregate::Last,
            _ => return None,
        })
    }

    /// The one for values of the type `kind`: the mean of what is a share, the peak of what is
    /// counted, and the end of what only grows or runs down.
    pub fn of(kind: Kind) -> Aggregate {
        match kind {
            Kind::Percent | Kind::Ratio => Aggregate::Avg,
            Kind::Count => Aggregate::Max,
            _ => Aggregate::Last,
        }
    }

    fn fold(self, values: impl Iterator<Item = f64>) -> Option<f64> {
        let known = values.filter(|n| !n.is_nan());
        match self {
            Aggregate::Sum => known.reduce(|a, b| a + b),
            Aggregate::Max => known.reduce(f64::max),
            Aggregate::Last => known.last(),
            Aggregate::Avg => {
                let (sum, count) = known.fold((0.0, 0.0), |(s, c), n| (s + n, c + 1.0));
                (count > 0.0).then(|| sum / count)
            }
        }
    }
}

/// What a skin asks for: the last `span` seconds of a metric.
#[derive(Clone, Copy, Debug)]
pub struct History {
    pub metric: &'static Metric,
    pub span: usize,
    pub aggregate: Aggregate,
}

type Key = (&'static str, Aggregate);

impl History {
    fn key(&self) -> Key {
        (self.metric.key, self.aggregate)
    }

    /// The type of its numbers.
    pub fn kind(&self) -> Kind {
        match self.metric.kind {
            Kind::Ratio => Kind::Percent,
            kind => kind,
        }
    }
}

/// The numbers of one metric, the newest last; NaN for a second in which it was absent.
#[derive(Clone, Debug, Default)]
struct Kept {
    span: usize,
    seconds: VecDeque<f64>,
    /// The second of the newest one.
    newest: i64,
    /// When a sum last counted a reading.
    counted: Option<f64>,
}

impl Kept {
    fn take(&mut self, now: f64, value: Option<f64>, aggregate: Aggregate) {
        let second = now.floor() as i64;
        let passed = second - self.newest;
        if self.seconds.is_empty() {
            self.seconds.push_back(f64::NAN);
            self.newest = second;
        } else if passed > 0 {
            let last = self.seconds.back().copied().unwrap_or(f64::NAN);
            let between = match aggregate {
                _ if passed > BRIDGED || last.is_nan() => f64::NAN,
                Aggregate::Sum => 0.0,
                _ => last,
            };
            let count = (passed as usize - 1).min(self.span);
            self.seconds.extend(std::iter::repeat_n(between, count));
            self.seconds.push_back(f64::NAN);
            self.newest = second;
        }
        if let (Some(n), Some(at)) = (value, self.seconds.back_mut()) {
            *at = match aggregate {
                Aggregate::Sum => {
                    let is_new = self.counted.is_none_or(|t| now - t >= APART);
                    if is_new {
                        self.counted = Some(now);
                    }
                    at.max(0.0) + if is_new { n } else { 0.0 }
                }
                Aggregate::Max => at.max(n),
                Aggregate::Avg | Aggregate::Last => n,
            };
        }
        self.trim();
    }

    fn trim(&mut self) {
        let over = self.seconds.len().saturating_sub(self.span);
        self.seconds.drain(..over);
    }

    /// The numbers of the seconds `from..to` that are within the last `span`.
    fn between(&self, from: i64, to: i64, span: i64) -> impl Iterator<Item = f64> {
        let oldest = self.newest + 1 - self.seconds.len() as i64;
        let at = |second: i64| (second - oldest).clamp(0, self.seconds.len() as i64) as usize;
        let from = at(from.max(self.newest + 1 - span));
        self.seconds.range(from..at(to).max(from)).copied()
    }
}

/// The histories that are kept, each once for all who ask for it.
#[derive(Clone, Debug, Default)]
pub struct Histories {
    kept: BTreeMap<Key, Kept>,
    /// The time of the last refresh.
    now: Option<f64>,
}

fn number(values: &Values, key: &str) -> Option<f64> {
    values.get(key).and_then(MetricValue::amount)
}

impl Histories {
    /// Takes in the values of a refresh at `now`, seconds of a clock that does not go back.
    pub fn take(&mut self, now: f64, values: &Values) {
        self.now = Some(now);
        for ((key, aggregate), kept) in &mut self.kept {
            kept.take(now, number(values, key), *aggregate);
        }
    }

    /// Keeps `history` from now on, starting with the last refresh, whose `values` these are.
    pub fn ask(&mut self, history: &History, values: &Values) {
        let kept = self.kept.entry(history.key()).or_default();
        kept.span = kept.span.max(history.span);
        if let (true, Some(now)) = (kept.seconds.is_empty(), self.now) {
            let value = number(values, history.metric.key);
            kept.take(now, value, history.aggregate);
        }
    }

    /// Drops what none of `asked` is of, and what is older than the longest of them.
    pub fn keep(&mut self, asked: &[History], values: &Values) {
        self.kept.retain(|key, kept| {
            let spans = asked.iter().filter(|h| h.key() == *key).map(|h| h.span);
            kept.span = spans.max().unwrap_or(0);
            kept.trim();
            kept.span > 0
        });
        for history in asked {
            self.ask(history, values);
        }
    }

    /// The whole span as one number; None when nothing is known of it.
    pub fn whole(&self, history: &History) -> Option<f64> {
        let kept = self.kept.get(&history.key())?;
        let all = kept.between(i64::MIN, kept.newest + 1, history.span as i64);
        history.aggregate.fold(all)
    }

    /// The span in `count` columns, the newest last; None for one of which nothing is known.
    ///
    /// A column is of the same seconds for as long as it is there, so that a graph moves by whole
    /// columns and the newest one fills up.
    pub fn columns(&self, history: &History, count: usize) -> Vec<Option<f64>> {
        let Some(kept) = self.kept.get(&history.key()).filter(|_| count > 0) else {
            return vec![None; count];
        };
        let (n, span) = (count as i64, history.span as i64);
        let ceil = |a: i64| a.div_euclid(span) + i64::from(a.rem_euclid(span) > 0);
        let newest = if n <= span {
            (kept.newest * n).div_euclid(span)
        } else {
            ceil((kept.newest + 1) * n) - 1
        };
        let start = |column: i64| {
            let a = column * span;
            a.div_euclid(n) + i64::from(a.rem_euclid(n) > 0)
        };
        let of = |column: i64| {
            let (from, to) = (start(column), start(column + 1));
            // More columns than seconds: several show the same one.
            let from = if from == to { from - 1 } else { from };
            history.aggregate.fold(kept.between(from, to, span))
        };
        (newest + 1 - n..=newest).map(of).collect()
    }

    /// The seconds kept of the metric `key`, once for each aggregate.
    pub fn spans(&self, key: &str) -> impl Iterator<Item = usize> {
        let of = self.kept.iter().filter(move |((k, _), _)| *k == key);
        of.map(|(_, kept)| kept.span)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::catalogue::metric;

    fn history(key: &str, span: usize, aggregate: Aggregate) -> History {
        History {
            metric: metric(key).unwrap(),
            span,
            aggregate,
        }
    }

    fn cpu(n: impl Into<Option<f64>>) -> Values {
        let value = n.into().map(|n| ("system.cpu", MetricValue::Percent(n)));
        value.into_iter().collect()
    }

    /// A history fed with a reading at each of the times.
    fn fed(h: &History, readings: &[(f64, Option<f64>)]) -> Histories {
        let mut all = Histories::default();
        all.ask(h, &Values::new());
        for (now, n) in readings {
            all.take(*now, &cpu(*n));
        }
        all
    }

    #[test]
    fn a_column_is_of_the_same_seconds_while_it_moves() {
        let h = history("system.cpu", 8, Aggregate::Last);
        let mut all = Histories::default();
        all.ask(&h, &cpu(None));
        let mut at = |second: i32| {
            all.take(f64::from(second), &cpu(f64::from(second)));
            all.columns(&h, 4)
        };
        for second in 0..8 {
            at(second);
        }
        assert_eq!(at(8), [Some(3.0), Some(5.0), Some(7.0), Some(8.0)]);
        assert_eq!(at(9), [Some(3.0), Some(5.0), Some(7.0), Some(9.0)]);
        assert_eq!(at(10), [Some(5.0), Some(7.0), Some(9.0), Some(10.0)]);
    }

    #[test]
    fn columns_cover_the_span_once() {
        // Every second counts one, so the sums say how many seconds a column has.
        for span in 1..40 {
            let h = history("activity.tools", span, Aggregate::Sum);
            for now in 100..110 {
                let mut all = Histories::default();
                all.ask(&h, &Values::new());
                for second in 0..=now {
                    let one = [("activity.tools", MetricValue::Count(1.0))];
                    all.take(f64::from(second), &one.into_iter().collect());
                }
                for count in 1..=span {
                    let columns = all.columns(&h, count);
                    let sum: f64 = columns.iter().map(|c| c.expect("a second")).sum();
                    let least = span - span.div_ceil(count);
                    assert!(
                        (least as f64..=span as f64).contains(&sum),
                        "{span} {count}"
                    );
                }
                assert_eq!(all.columns(&h, 3 * span), vec![Some(1.0); 3 * span]);
                assert_eq!(all.whole(&h), Some(span as f64));
            }
        }
    }

    #[test]
    fn unsteady_refreshes_leave_no_gap_and_a_pause_does() {
        let h = history("system.cpu", 6, Aggregate::Avg);
        let all = fed(&h, &[(0.9, Some(1.0)), (2.1, Some(2.0)), (2.2, Some(3.0))]);
        let nothing = [None; 3];
        assert_eq!(all.columns(&h, 6)[..3], nothing);
        assert_eq!(all.columns(&h, 6)[3..], [Some(1.0), Some(1.0), Some(3.0)]);
        let all = fed(&h, &[(0.0, Some(1.0)), (4.0, Some(2.0))]);
        assert_eq!(
            all.columns(&h, 6),
            [None, Some(1.0), None, None, None, Some(2.0)]
        );
        let all = fed(&h, &[(0.0, Some(1.0)), (1.0, None), (3.0, Some(2.0))]);
        assert_eq!(all.columns(&h, 6)[2..], [Some(1.0), None, None, Some(2.0)]);
        let all = fed(&h, &[(0.0, Some(1.0)), (1e9, Some(2.0))]);
        assert_eq!(all.whole(&h), Some(2.0));
    }

    #[test]
    fn a_sum_counts_each_second_once() {
        let h = history("system.cpu", 10, Aggregate::Sum);
        let steady = [0.5, 0.7, 1.2, 1.5, 2.49, 2.6, 3.5];
        let all = fed(&h, &steady.map(|at| (at, Some(1.0))));
        assert_eq!(all.whole(&h), Some(4.0));
        // Two that fall into one second, and none into the next.
        let all = fed(&h, &[0.0, 1.0, 1.95, 3.0].map(|at| (at, Some(1.0))));
        assert_eq!(all.columns(&h, 10)[6..], [1.0, 2.0, 0.0, 1.0].map(Some));
        // What comes after an absence says nothing about it.
        let all = fed(&h, &[(0.0, None), (2.0, Some(1.0))]);
        assert_eq!(all.columns(&h, 10)[7..], [None, None, Some(1.0)]);
    }

    #[test]
    fn the_ways_to_one_number_differ() {
        let readings = [2.0, 6.0, 1.0].map(Some);
        let readings: Vec<_> = (0..).map(f64::from).zip(readings).collect();
        for (aggregate, want) in [
            (Aggregate::Sum, 9.0),
            (Aggregate::Avg, 3.0),
            (Aggregate::Max, 6.0),
            (Aggregate::Last, 1.0),
        ] {
            let h = history("system.cpu", 5, aggregate);
            assert_eq!(fed(&h, &readings).whole(&h), Some(want));
        }
        let h = history("system.cpu", 5, Aggregate::Sum);
        assert_eq!(fed(&h, &[(0.0, None)]).whole(&h), None);
    }

    #[test]
    fn the_longest_span_is_kept_while_it_is_asked_for() {
        let [short, long] = [2, 4].map(|span| history("system.cpu", span, Aggregate::Last));
        let mut all = fed(&short, &[(0.0, Some(0.0))]);
        let kept = |all: &Histories| all.spans("system.cpu").next();
        all.keep(&[long, short], &cpu(None));
        for second in 1..9 {
            all.take(f64::from(second), &cpu(f64::from(second)));
        }
        assert_eq!(kept(&all), Some(4));
        assert_eq!(all.columns(&long, 4), [5.0, 6.0, 7.0, 8.0].map(Some));
        assert_eq!(all.columns(&short, 2), [7.0, 8.0].map(Some));
        all.keep(&[short], &cpu(None));
        assert_eq!(all.columns(&long, 4), [None, None, Some(7.0), Some(8.0)]);
        all.keep(&[], &cpu(None));
        assert_eq!((kept(&all), all.whole(&short)), (None, None));
    }
}
