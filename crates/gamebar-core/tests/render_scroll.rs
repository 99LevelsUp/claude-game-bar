//! Scrolling lists and text that scrolls back and forth, in the DOOM bar: every row of the bar as
//! wide as the others whatever scrolls, and a linked value that scrolls without breaking its
//! hyperlink. Ported from test/kit/render-scroll.test.mjs (its scrollWindow cases are in
//! marquee.rs). The bar is drawn without assets, so its mugshot keeps its place blank.

mod common;

use std::collections::HashSet;

use common::{Opts, TestHost, draw_named, obj, raw_sample};
use gamebar_core::games::Registry;
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::skin::load::SkinCache;
use gamebar_core::text::vlen;

struct Bar {
    host: TestHost,
    reg: Registry,
    cache: SkinCache,
}

impl Bar {
    fn new() -> Bar {
        let mut host = TestHost::new();
        let reg = Registry::load(&mut host).expect("the registry loads");
        Bar {
            host,
            reg,
            cache: SkinCache::new(),
        }
    }

    /// The DOOM skin drawn with `values` at `width` columns and render tick `tick`.
    fn lines(&mut self, values: &Obj, width: f64, tick: f64) -> Vec<String> {
        let o = Opts {
            width,
            rows: f64::INFINITY,
            values: values.clone(),
            tick,
            now: 1793500000.0,
            ..Opts::default()
        };
        draw_named(&mut self.host, &self.reg, &mut self.cache, "doom", o).lines
    }
}

fn sample_with(pairs: &[(&str, Value)]) -> Obj {
    let mut v = raw_sample();
    for (k, x) in pairs {
        v.set(*k, x.clone());
    }
    v
}

fn widths(lines: &[String]) -> HashSet<usize> {
    lines.iter().map(|l| vlen(l)).collect()
}

#[test]
fn rows_stay_equal_with_an_overflow_marker() {
    let mut bar = Bar::new();
    let agents: Vec<Value> = (0..12)
        .map(|i| {
            Value::Arr(vec![
                Value::str(format!("a-really-long-agent-label-{i}")),
                Value::str("1m2s"),
            ])
        })
        .collect();
    let values = sample_with(&[
        ("act.subagents", Value::Arr(agents)),
        (
            "act.tasklist",
            json_parse(r#"[{"status":"completed","text":"x"},{"status":"pending","text":"y"}]"#)
                .unwrap(),
        ),
    ]);
    let lines = bar.lines(&values, 160.0, 0.0);
    assert_eq!(
        widths(&lines).len(),
        1,
        "all rows equal width with an overflow marker: {:?}",
        widths(&lines)
    );
    assert!(
        lines.iter().any(|l| l.contains('↓')),
        "a list longer than its rows shows how many are below"
    );
}

#[test]
fn a_long_scrolled_label_keeps_rows_equal() {
    let mut bar = Bar::new();
    let values = sample_with(&[
        (
            "act.subagents",
            json_parse(r#"[["a-really-long-agent-label-that-overflows-its-box","1m2s"]]"#).unwrap(),
        ),
        (
            "act.tasklist",
            json_parse(
                r#"[{"status":"in_progress","text":"port-PIL-alpha-compositing-into-JS-render"}]"#,
            )
            .unwrap(),
        ),
    ]);
    let mut frames = HashSet::new();
    for t in 0..24 {
        let lines = bar.lines(&values, 160.0, t as f64);
        assert_eq!(
            widths(&lines).len(),
            1,
            "all rows stay equal width at tick {t}"
        );
        frames.insert(lines.join("\n"));
    }
    assert!(frames.len() > 1, "the bar changes as the tick advances");
}

#[test]
fn narrow_a_linked_value_scrolls_inside_its_link() {
    let mut bar = Bar::new();
    let url = "https://example.com/a/very/long/path";
    let inner = "a-very-long-linked-cwd-name";
    let values = sample_with(&[
        (
            "loc.cwd",
            Value::Obj(obj(&format!(r#"{{"text":"{inner}","url":"{url}"}}"#))),
        ),
        (
            "act.tasklist",
            json_parse(
                r#"[{"status":"in_progress","text":"port-PIL-alpha-compositing-into-JS-render"}]"#,
            )
            .unwrap(),
        ),
    ]);
    let mut frames = HashSet::new();
    for t in 0..18 {
        let lines = bar.lines(&values, 120.0, t as f64);
        assert_eq!(
            widths(&lines).len(),
            1,
            "narrow: all rows equal width at tick {t}"
        );
        frames.insert(lines.join("\n"));
    }
    assert!(frames.len() > 1, "narrow: plain text still scrolls");
    let out0 = bar.lines(&values, 120.0, 0.0).join("\n");
    assert!(
        !out0.contains(&format!("\x1b\\{inner}\x1b]8;;")),
        "the linked text is windowed"
    );
    assert!(
        out0.contains(&format!("\x1b]8;;{url}\x1b\\")) && out0.contains("\x1b]8;;\x1b\\"),
        "the hyperlink and its address survive the windowing"
    );
}
