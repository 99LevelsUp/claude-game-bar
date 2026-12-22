//! The bar until it draws skins: one line of plain text with the model, the context's use and the
//! two rate limits, cut to the status line's width.

use gamebar_core::host::Host;
use gamebar_core::js::{Obj, Value};
use gamebar_core::metrics::format::format_value;
use gamebar_core::metrics::try_collect_values;
use gamebar_core::text::marquee;

use super::RenderInput;

/// The metrics drawn, in order: the text before the value, its key and its type.
const PARTS: [(&str, &str, &str); 4] = [
    ("", "model.name", "label"),
    ("context ", "context.hp", "percent"),
    ("5h limit ", "ratelimit.5h", "percent"),
    ("7d limit ", "ratelimit.7d", "percent"),
];

/// Collects the session's values and draws them.
pub fn render(host: &mut dyn Host, input: RenderInput) -> Result<Vec<String>, String> {
    let mut data = input.data;
    let values = try_collect_values(host, &mut data, input.now)?.values;
    Ok(line(&values, input.columns).into_iter().collect())
}

/// The line at `columns`, a value that is missing left out; None when all of them are.
fn line(values: &Obj, columns: u32) -> Option<String> {
    let parts: Vec<String> = PARTS
        .iter()
        .filter(|(_, key, _)| values.has(key))
        .map(|(label, key, kind)| {
            let value: &Value = values.at(key);
            format!("{label}{}", format_value(kind, value, false))
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    let fitted = marquee(&parts.join(" · "), i64::from(columns), 0.0, "clip");
    Some(fitted.trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gamebar_core::obj;
    use gamebar_core::text::vlen;

    fn values(v: Value) -> Obj {
        v.as_obj().cloned().unwrap()
    }

    #[test]
    fn the_line_holds_every_value_and_is_cut_to_the_width() {
        let all = values(obj! {
            "model.name" => "Opus 5.5",
            "context.hp" => 40.0,
            "ratelimit.5h" => 30.0,
            "ratelimit.7d" => 16.0,
        });
        assert_eq!(
            line(&all, 80).unwrap(),
            "Opus 5.5 · context 40% · 5h limit 30% · 7d limit 16%"
        );
        let cut = line(&all, 40).unwrap();
        assert_eq!(cut, "Opus 5.5 · context 40% · 5h limit 30% ·…");
        assert_eq!(vlen(&cut), 40);
        assert_eq!(line(&all, 0).unwrap(), "");
    }

    #[test]
    fn a_missing_value_leaves_its_part_out() {
        let some = values(obj! { "context.hp" => 7.0 });
        assert_eq!(line(&some, 80).unwrap(), "context 7%");
        assert_eq!(line(&Obj::new(), 80), None);
    }
}
