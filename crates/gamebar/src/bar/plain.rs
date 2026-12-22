//! The bar until it draws skins: one line of plain text with the model, the context's use and the
//! two rate limits, cut to the status line's width.

use gamebar_core::cells::printable;
use gamebar_core::host::Host;
use gamebar_core::metrics::format::format_value;
use gamebar_core::metrics::registry::Owner;
use gamebar_core::metrics::value::Values;
use gamebar_core::text::{marquee, vlen};

use super::RenderInput;

/// The metrics drawn, in order: the text before the value and its key.
const PARTS: [(&str, &str); 4] = [
    ("", "model.name"),
    ("context ", "context.used"),
    ("5h limit ", "limits.per5h"),
    ("7d limit ", "limits.per7d"),
];

/// The owner of this line's demands.
const OWNER: Owner = 0;

/// Collects the session's values and draws them.
pub fn render(host: &mut dyn Host, input: RenderInput) -> Result<Vec<String>, String> {
    let mut data = input.data;
    for (_, key) in PARTS {
        input.metrics.demand(OWNER, key, None);
    }
    let values = input.metrics.collect(host, &mut data, input.now)?;
    Ok(line(&values, input.columns).into_iter().collect())
}

/// The line at `columns`, a value that is missing left out; None when all of them are.
fn line(values: &Values, columns: u32) -> Option<String> {
    let parts: Vec<String> = PARTS
        .iter()
        .filter_map(|(label, key)| {
            let value = values.get(key)?;
            Some(format!("{label}{}", format_value(value, false)))
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    let text = parts.join(" · ");
    let text = printable(&text);
    // Never padded, however wide the line may be.
    let width = i64::from(columns).min(vlen(&text) as i64);
    Some(marquee(&text, width, 0.0, "clip"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gamebar_core::metrics::value::MetricValue;

    #[test]
    fn the_line_holds_every_value_and_is_cut_to_the_width() {
        let all = Values::from_iter([
            ("model.name", MetricValue::text("Opus 5.5")),
            ("context.used", MetricValue::Percent(40.0)),
            ("limits.per5h", MetricValue::Percent(30.0)),
            ("limits.per7d", MetricValue::Percent(16.0)),
        ]);
        assert_eq!(
            line(&all, 80).unwrap(),
            "Opus 5.5 · context 40% · 5h limit 30% · 7d limit 16%"
        );
        let cut = line(&all, 40).unwrap();
        assert_eq!(cut, "Opus 5.5 · context 40% · 5h limit 30% ·…");
        assert_eq!(vlen(&cut), 40);
        assert_eq!(line(&all, 0).unwrap(), "");
        assert_eq!(line(&all, u32::MAX), line(&all, 80));
    }

    #[test]
    fn a_name_cannot_steer_the_terminal() {
        let name = MetricValue::text("a\x1b]0;x\x07\nb");
        let odd = Values::from_iter([("model.name", name)]);
        assert_eq!(line(&odd, 80).unwrap(), "a\u{fffd}]0;x\u{fffd}\u{fffd}b");
    }

    #[test]
    fn a_joined_emoji_takes_the_columns_it_is_counted_for() {
        let name = MetricValue::text("👨\u{200d}👩");
        let odd = Values::from_iter([("model.name", name)]);
        assert_eq!(line(&odd, 80).unwrap(), "👨👩");
        assert_eq!(line(&odd, 3).unwrap(), "👨…");
    }

    #[test]
    fn a_missing_value_leaves_its_part_out() {
        let some = Values::from_iter([("context.used", MetricValue::Percent(7.0))]);
        assert_eq!(line(&some, 80).unwrap(), "context 7%");
        assert_eq!(line(&Values::new(), 80), None);
    }
}
