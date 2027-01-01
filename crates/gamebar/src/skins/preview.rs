//! The preview of a skin: how it looks in a small room, as lines of coloured text.
//!
//! It is drawn once, when a version of the skin is published, and lies beside the package as
//! `<name>-<version>.preview.json`:
//!
//! ```json
//! { "schema": 1, "lines": [[["5h ", "c0c0c0", null], ["▆", "ffffff", "b00000"]]] }
//! ```
//!
//! A line is a list of runs, and a run its text, the colour of the text and the one behind it, null
//! for the terminal's own. The index names the file's digest in the `preview` of the skin's entry, so
//! a preview cannot be another one than was published with it. A bar that finds anything wrong with a
//! preview shows the skin without one.

use gamebar_core::cells::{Rgb, Run, printable};
use gamebar_core::text::{JoinedEmoji, vlen};
use serde_json::{Value, json};

/// The most columns and lines of a preview.
pub const SIZE: (usize, usize) = (48, 3);
/// The largest file of one.
pub const MOST: u64 = 64 * 1024;
const SCHEMA: u64 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview(Vec<Vec<Run>>);

fn is_blank(line: &[Run]) -> bool {
    let is_blank = |run: &Run| run.background.is_none() && run.text.trim().is_empty();
    line.iter().all(is_blank)
}

fn color_json(color: Option<Rgb>) -> Value {
    json!(color.map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}")))
}

/// The colour that `value` is; the outer None when it is none.
fn color_of(value: &Value) -> Option<Option<Rgb>> {
    if value.is_null() {
        return Some(None);
    }
    let text = value.as_str()?;
    let is_hex = text.len() == 6 && text.bytes().all(|c| c.is_ascii_hexdigit());
    let [_, r, g, b] = u32::from_str_radix(text, 16).ok()?.to_be_bytes();
    is_hex.then_some(Some([r, g, b]))
}

fn run_of(value: &Value) -> Option<Run> {
    let [text, color, background] = value.as_array()?.as_slice() else {
        return None;
    };
    let text = text.as_str()?;
    let is_plain = !text.is_empty() && printable(text, JoinedEmoji::Together) == text;
    is_plain.then_some(Run {
        text: text.into(),
        color: color_of(color)?,
        background: color_of(background)?,
    })
}

impl Preview {
    /// The preview of `lines`. The empty ones after the last that shows something are left out, so a
    /// skin of one line has a preview of one.
    pub fn new(mut lines: Vec<Vec<Run>>) -> Preview {
        while lines.last().is_some_and(|line| is_blank(line)) {
            lines.pop();
        }
        Preview(lines)
    }

    pub fn lines(&self) -> &[Vec<Run>] {
        &self.0
    }

    /// The preview that `value` is; None when anything is wrong with it.
    pub fn of(value: &Value) -> Option<Preview> {
        if value.get("schema")?.as_u64()? != SCHEMA {
            return None;
        }
        let line = |line: &Value| {
            let runs = line.as_array()?.iter().map(run_of);
            let runs: Vec<Run> = runs.collect::<Option<_>>()?;
            let width: usize = runs.iter().map(|run| vlen(&run.text)).sum();
            (width <= SIZE.0).then_some(runs)
        };
        let lines = value.get("lines")?.as_array()?;
        if lines.len() > SIZE.1 {
            return None;
        }
        let lines: Vec<Vec<Run>> = lines.iter().map(line).collect::<Option<_>>()?;
        Some(Preview::new(lines)).filter(|preview| !preview.0.is_empty())
    }

    pub fn value(&self) -> Value {
        json!({ "schema": SCHEMA, "lines": self.lines_value() })
    }

    /// Its lines alone, as they are in [`Preview::value`].
    pub fn lines_value(&self) -> Value {
        let run = |run: &Run| json!([run.text, color_json(run.color), color_json(run.background)]);
        let line = |line: &Vec<Run>| line.iter().map(run).collect::<Vec<_>>();
        json!(self.0.iter().map(line).collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(lines: Value) -> Option<Preview> {
        Preview::of(&json!({ "schema": 1, "lines": lines }))
    }

    #[test]
    fn what_is_written_is_read_again_without_the_empty_lines_at_its_end() {
        let run = |text: &str, color, background| Run {
            text: text.into(),
            color,
            background,
        };
        let first = vec![
            run("5h ", None, None),
            run("▆", Some([1, 2, 255]), Some([0, 0, 0])),
        ];
        let blank = vec![run("   ", None, None)];
        let preview = Preview::new(vec![first.clone(), blank.clone(), blank.clone()]);
        assert_eq!(preview.lines(), std::slice::from_ref(&first));
        assert_eq!(Preview::of(&preview.value()), Some(preview));
        // One in the middle stays, and so does one with a colour behind it.
        let painted = vec![run("  ", None, Some([9, 9, 9]))];
        let preview = Preview::new(vec![first, blank, painted]);
        assert_eq!(preview.lines().len(), 3);
    }

    #[test]
    fn a_preview_with_anything_wrong_is_none() {
        let good = json!([["a", null, "00ff00"]]);
        assert!(with(json!([good])).is_some());
        assert!(Preview::of(&json!({ "schema": 2, "lines": [good] })).is_none());
        let wide = |n: usize| json!([["x".repeat(n), null, null]]);
        assert!(with(json!([wide(SIZE.0)])).is_some());
        for bad in [
            json!([]),
            json!([good, good, good, good]),
            json!([wide(SIZE.0 + 1)]),
            json!([[["\u{1f9e0}".repeat(SIZE.0 / 2 + 1), null, null]]]),
            json!([[["\u{1b}[2J", null, null]]]),
            json!([[["a\nb", null, null]]]),
            json!([[["a\u{202e}b", null, null]]]),
            json!([[["", null, null]]]),
            json!([[["  ", "ffffff", null]]]),
            json!([[["a", "red", null]]]),
            json!([[["a", "+12345", null]]]),
            json!([[["a", 7, null]]]),
            json!([[["a", null]]]),
            json!(["a"]),
        ] {
            assert_eq!(with(bad.clone()), None, "{bad}");
        }
    }
}
