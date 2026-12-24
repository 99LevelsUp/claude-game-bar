//! A metric's value: raw, and of the kind the catalogue gives the metric. A metric with nothing to
//! report is absent from the values, never empty or zero.

use indexmap::IndexMap;

/// What a metric's value means, and so how it is written (see `format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Percent,
    Count,
    Money,
    Duration,
    Time,
    Ratio,
    Text,
    Enum,
    Items,
    Counts,
    Series,
}

impl Kind {
    /// Whether its values are numbers to measure.
    pub fn is_amount(self) -> bool {
        use Kind::*;
        matches!(self, Percent | Count | Money | Duration | Time | Ratio)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MetricValue {
    /// From 0 to 100.
    Percent(f64),
    /// A whole number of 0 or more.
    Count(f64),
    /// US dollars.
    Money(f64),
    /// Seconds.
    Duration(f64),
    /// The local time of day, seconds since midnight.
    Time(f64),
    Ratio {
        done: f64,
        total: f64,
    },
    /// A name, and where it links to.
    Text {
        text: String,
        url: Option<String>,
    },
    /// One of a known set of names.
    Enum(String),
    Items(Vec<Item>),
    /// Named counts, in their order.
    Counts(Vec<(&'static str, f64)>),
    /// Numbers from 0 to 1: over time, oldest first, or side by side.
    Series(Vec<f64>),
}

/// One entry of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Names the entry for as long as it exists, whatever its fields say.
    pub key: String,
    pub fields: Vec<(&'static str, MetricValue)>,
}

impl Item {
    pub fn get(&self, field: &str) -> Option<&MetricValue> {
        self.fields
            .iter()
            .find(|(name, _)| *name == field)
            .map(|(_, v)| v)
    }
}

impl MetricValue {
    pub fn text(text: impl Into<String>) -> MetricValue {
        MetricValue::Text {
            text: text.into(),
            url: None,
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            MetricValue::Percent(_) => Kind::Percent,
            MetricValue::Count(_) => Kind::Count,
            MetricValue::Money(_) => Kind::Money,
            MetricValue::Duration(_) => Kind::Duration,
            MetricValue::Time(_) => Kind::Time,
            MetricValue::Ratio { .. } => Kind::Ratio,
            MetricValue::Text { .. } => Kind::Text,
            MetricValue::Enum(_) => Kind::Enum,
            MetricValue::Items(_) => Kind::Items,
            MetricValue::Counts(_) => Kind::Counts,
            MetricValue::Series(_) => Kind::Series,
        }
    }

    /// The number of a value that is one number.
    pub fn as_num(&self) -> Option<f64> {
        match self {
            MetricValue::Percent(n)
            | MetricValue::Count(n)
            | MetricValue::Money(n)
            | MetricValue::Duration(n)
            | MetricValue::Time(n) => Some(*n),
            _ => None,
        }
    }

    /// The number to measure it by; a ratio counts as its percentage.
    pub fn amount(&self) -> Option<f64> {
        match self {
            MetricValue::Ratio { done, total } if *total > 0.0 => Some(done / total * 100.0),
            value => value.as_num(),
        }
    }

    /// The number `n` as a value of the type `kind`; None for a type that is not one number.
    pub fn of(kind: Kind, n: f64) -> Option<MetricValue> {
        Some(match kind {
            Kind::Percent => MetricValue::Percent(n),
            Kind::Count => MetricValue::Count(n),
            Kind::Money => MetricValue::Money(n),
            Kind::Duration => MetricValue::Duration(n),
            Kind::Time => MetricValue::Time(n),
            _ => return None,
        })
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            MetricValue::Text { text, .. } | MetricValue::Enum(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_items(&self) -> Option<&[Item]> {
        match self {
            MetricValue::Items(items) => Some(items),
            _ => None,
        }
    }
}

/// The metric values by catalogue key.
pub type Values = IndexMap<&'static str, MetricValue>;

/// Sets `key` to the number `n` as `make` types it; a number that is missing or not finite leaves
/// the metric absent.
pub fn put(
    values: &mut Values,
    key: &'static str,
    make: fn(f64) -> MetricValue,
    n: impl Into<Option<f64>>,
) {
    if let Some(n) = n.into().filter(|n| n.is_finite()) {
        values.insert(key, make(n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_that_is_not_finite_is_absent() {
        let mut v = Values::new();
        put(&mut v, "a", MetricValue::Percent, f64::NAN);
        put(&mut v, "b", MetricValue::Percent, None);
        put(&mut v, "c", MetricValue::Percent, 0.0);
        assert_eq!(v.keys().collect::<Vec<_>>(), [&"c"]);
    }
}
