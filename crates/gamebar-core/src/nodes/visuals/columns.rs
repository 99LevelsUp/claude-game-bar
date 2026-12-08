//! The `columns` visual: channels from 0 to 1 side by side as vertical bars, such as each CPU core.
//! It is stepped: one column (or `column_width`) per channel. With fit = "all" it keeps every
//! channel; with "as_many_as_fit" it shows as many as its room allows, averaging the channels into
//! the columns it has.

use super::Leaf;
use crate::ansi::{TEXT, pyround};
use crate::js::Value;
use crate::nodes::paint::{bg_esc, blank, block, count, fg_esc, paint_rgb, repeat, track_rgb};
use crate::nodes::schema::{MAX_COLUMNS, Schema, param};
use crate::nodes::{Size, jmax, jmin, num, text};
use crate::skin::resolve::RNode;

pub fn params() -> Schema {
    vec![
        (
            "ramp",
            param(
                "text",
                Value::str(" ▁▂▃▄▅▆▇█"),
                "Characters of a column from empty to full",
            ),
        ),
        (
            "column_width",
            param("integer", Value::Num(1.0), "Columns each channel takes")
                .min(1.0)
                .max(MAX_COLUMNS)
                .measured(),
        ),
        (
            "fit",
            param(
                "text",
                Value::str("all"),
                "all keeps every channel; as_many_as_fit shows as many as fit",
            )
            .allowed(&["all", "as_many_as_fit"]),
        ),
    ]
}

/// Exactly `k` columns from `values`: contiguous slices averaged when there are more values, each
/// value repeated over its share of the columns when there are fewer.
fn columns_of(values: &[f64], k: f64) -> Vec<f64> {
    let n = values.len() as f64;
    if n == 0.0 {
        return Vec::new();
    }
    let mut cols = Vec::new();
    for ii in 0..count(k.ceil()) {
        let i = ii as f64;
        if n < k {
            cols.push(values[((i * n) / k).floor() as usize]);
            continue;
        }
        let lo = ((i * n) / k).floor() as usize;
        let hi = (((i + 1.0) * n) / k).floor() as usize;
        let mut sum = 0.0;
        for v in &values[lo..hi.min(values.len())] {
            sum += v;
        }
        cols.push(sum / (hi as f64 - lo as f64));
    }
    cols
}

/// The channels a value has; the number of CPU cores holds while the bar runs, so a size may
/// follow it.
fn channels(value: &Value) -> f64 {
    value.as_arr().map_or(0.0, |a| a.len() as f64)
}

pub fn size(r: &RNode) -> Size {
    let cw = num(&r.p, "column_width");
    let n = jmax(1.0, channels(&r.value));
    let nat = n * cw;
    let min = if text(&r.p, "fit") == "all" { nat } else { cw };
    Size {
        min,
        nat,
        max: nat,
        rows: 1.0,
        min_rows: 1.0,
        step: cw,
    }
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let cw = num(p, "column_width");
    let k = (l.width / cw).floor();
    let values: Vec<f64> = l
        .value
        .as_arr()
        .map(|a| {
            a.iter()
                .map(|v| {
                    let n = v.to_number();
                    if n.is_finite() { n } else { 0.0 }
                })
                .collect()
        })
        .unwrap_or_default();
    let ramp: Vec<String> = text(p, "ramp").chars().map(String::from).collect();
    let spec = if l.color.is_nullish() {
        Value::str("threshold")
    } else {
        l.color.clone()
    };
    let mut body = String::new();
    for raw in columns_of(&values, k) {
        let v = jmax(0.0, jmin(1.0, raw));
        let idx = pyround(v * (ramp.len() as f64 - 1.0));
        let ch = if idx >= 0.0 && idx.fract() == 0.0 {
            ramp.get(idx as usize)
                .cloned()
                .unwrap_or_else(|| " ".into())
        } else {
            " ".into()
        };
        body += &fg_esc(paint_rgb(&spec, v * 100.0).unwrap_or(TEXT));
        body += &repeat(&ch, cw).unwrap_or_default();
    }
    body += &blank(l.width - if values.is_empty() { 0.0 } else { k * cw });
    if values.is_empty() {
        body = blank(l.width);
    }
    block(
        vec![format!(
            "{}{body}{}\x1b[39m",
            bg_esc(track_rgb(l.surface)),
            bg_esc(l.surface)
        )],
        l.width,
        l.height,
    )
}
