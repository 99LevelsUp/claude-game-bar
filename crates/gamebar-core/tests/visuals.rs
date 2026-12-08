//! The metric visuals: each reports the shared size contract, takes its width from its value's
//! semantic type, and draws exactly the width it is given. Ported from
//! test/nodes/visuals.test.mjs; the sprite case is left out (it draws through the raster).

mod common;

use common::{TestHost, load, obj, raw_sample, strip};
use gamebar_core::js::Obj;
use gamebar_core::layout::draw::draw_fit;
use gamebar_core::layout::fit::{Fit, fit_tree};
use gamebar_core::nodes::{FitEnv, RenderCtx};
use gamebar_core::skin::resolve::resolve_tree;
use gamebar_core::skin::vars::Scope;
use gamebar_core::text::vlen;

struct Leaf {
    fit: Fit,
    text: Vec<String>,
}

/// One leaf as a skin, resolved and fitted at `width`, and drawn at the width it took.
fn leaf(table: &str, values: &Obj, width: f64, rows: f64) -> Leaf {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!("[skin.s]\nroot = \"x\"\n[element.x]\n{table}"),
    );
    let scope = Scope::new(None, None, None, values, 0.0, 0.0);
    let tree = resolve_tree(&f.entry("s").unwrap().root, &scope, values, &mut |_| {});
    let mut env = FitEnv {
        host: &mut host,
        assets: None,
        step: "octant".into(),
    };
    let fit = fit_tree(tree, width, rows, &mut env, &mut |_| {});
    let mut ctx = RenderCtx {
        host: &mut host,
        assets: None,
        tick: 0.0,
        step: "octant".into(),
        now: 0.0,
        blank: false,
    };
    let lines =
        draw_fit(&fit, fit.width, values, &mut ctx, &Obj::new(), &Obj::new()).expect("draws");
    Leaf {
        text: lines.iter().map(|l| strip(l)).collect(),
        fit,
    }
}

fn text(table: &str, values: &str, width: f64) -> String {
    leaf(table, &obj(values), width, 8.0).text[0].clone()
}

/// The measured size of a leaf: its natural and minimum widths.
fn widths(table: &str, values: &Obj) -> (f64, f64) {
    (
        leaf(table, values, 200.0, 8.0).fit.width,
        leaf(table, values, 1.0, 8.0).fit.width,
    )
}

fn sample(key: &str) -> Obj {
    let mut o = Obj::new();
    o.set(key, raw_sample().at(key).clone());
    o
}

#[test]
fn number() {
    let hp = r#"{"context.hp":100}"#;
    assert_eq!(
        widths("kind = \"number\"\nmetric = \"context.hp\"", &obj(hp)),
        (4.0, 3.0),
        "a percent: 4 and 3"
    );
    assert_eq!(
        text("kind = \"number\"\nmetric = \"context.hp\"", hp, 4.0),
        "100%"
    );
    assert_eq!(
        text("kind = \"number\"\nmetric = \"context.hp\"", hp, 3.0),
        "100"
    );
    let t = "kind = \"number\"\nmetric = \"loc.added\"\nprefix = \"+\"";
    let v = r#"{"loc.added":12345}"#;
    assert_eq!(
        widths(t, &obj(v)),
        (6.0, 5.0),
        "a count with a prefix: 1 + 5 / 1 + 4"
    );
    assert_eq!(text(t, v, 6.0), "+12.3k", "+12.3k at its natural width");
}

#[test]
fn text_kind() {
    let t = "kind = \"text\"\nmetric = \"usage.reset5h\"";
    let v = format!("{{\"usage.reset5h\":{}}}", 4 * 3600 + 59 * 60);
    assert_eq!(
        widths(t, &obj(&v)),
        (5.0, 3.0),
        "a duration with no width measures 5 and 3"
    );
    assert_eq!(
        text(t, &v, 3.0),
        "5h ",
        "a duration in its compact form, rounded"
    );
    assert_eq!(
        text(t, r#"{"usage.reset5h":"2h13m"}"#, 5.0),
        "2h13m",
        "a preformatted value as it is"
    );
    let named =
        "kind = \"text\"\nmetric = \"model.name\"\nicon = \"🤖\"\nwidth = 12\nmin_width = 6";
    assert_eq!(
        widths(named, &obj(r#"{"model.name":"Opus 4.8"}"#)),
        (12.0, 6.0),
        "width and min_width"
    );
    let linked = text(
        "kind = \"text\"\nmetric = \"git.branch\"",
        r#"{"git.branch":{"text":"main","url":"https://x/y"}}"#,
        10.0,
    );
    assert!(linked.starts_with("main"), "linked text draws its text");
}

#[test]
fn bar() {
    let b = text(
        "kind = \"bar\"\nmetric = \"context.hp\"\nlabel = \"none\"\nwidth = 8",
        r#"{"context.hp":48}"#,
        8.0,
    );
    let cells: Vec<char> = b.chars().collect();
    assert!(
        b.starts_with("███") && cells[3] != '█' && cells[3] != ' ',
        "48% fills 3 cells and a partial: {b:?}"
    );
    let full = text(
        "kind = \"bar\"\nmetric = \"ratelimit.7d\"\nlabel = \"none\"\nwidth = 4\nempty = \"full\"",
        "{}",
        4.0,
    );
    assert_eq!(
        full, "████",
        "empty = full draws a full bar when the metric is absent"
    );
    let mid = text(
        "kind = \"bar\"\nmetric = \"ratelimit.7d\"\nlabel = \"middle\"\nfill_glyph = \"━\"\nwidth = 10",
        r#"{"ratelimit.7d":31}"#,
        10.0,
    );
    assert!(
        mid.contains(" 31 "),
        "label = middle writes the percentage in the bar"
    );
}

#[test]
fn meter() {
    let hearts = text(
        "kind = \"meter\"\nmetric = \"ratelimit.5h\"\ncount = 10\nglyph = \"♥\"\nempty_glyph = \"♡\"\ninvert = true",
        r#"{"ratelimit.5h":55}"#,
        10.0,
    );
    assert_eq!(
        hearts, "♥♥♥♥♡♡♡♡♡♡",
        "10 hearts at 55% used with invert draw what is left"
    );
    let from_end = text(
        "kind = \"meter\"\nmetric = \"context.hp\"\ncount = 4\nglyph = \"#\"\nempty_glyph = \".\"\nfrom = \"end\"",
        r#"{"context.hp":50}"#,
        4.0,
    );
    assert_eq!(from_end, "..##", "from = end fills from the end");
    let gaps = widths(
        "kind = \"meter\"\nmetric = \"context.hp\"\ncount = 10\nglyph = \"♥\"\nempty_glyph = \"♡\"\ngap = 1",
        &obj(r#"{"context.hp":50}"#),
    );
    assert_eq!(gaps, (19.0, 10.0), "the gaps are what shrinks");
    let absent = text(
        "kind = \"meter\"\nmetric = \"ratelimit.5h\"\ncount = 3\nglyph = \"♥\"\nempty_glyph = \"♡\"\ninvert = true\nempty = \"full\"",
        "{}",
        3.0,
    );
    assert_eq!(
        absent, "♥♥♥",
        "empty = full lights every glyph, whatever invert says"
    );
}

#[test]
fn state() {
    let t = "kind = \"state\"\nmetric = \"model.effort\"";
    let v = r#"{"model.effort":"high"}"#;
    assert_eq!(text(t, v, 2.0), "🌔");
    assert_eq!(
        widths(t, &obj(v)).0,
        2.0,
        "effort high is its moon at its fixed width"
    );
    let flags = text(
        "kind = \"state\"\nmetric = \"model.mode\"",
        r#"{"model.mode":[["thinking","on"],["fast","off"]]}"#,
        5.0,
    );
    assert_eq!(flags, "💡 🚶", "flags draw one icon per flag");
    let work = text(
        "kind = \"state\"\nmetric = \"git.work\"\nitems = 3",
        r#"{"git.work":[["changed",3],["behind",2]]}"#,
        20.0,
    );
    assert!(
        work.starts_with("✎ 3 ↓ 2"),
        "counts draw icon and count: {work:?}"
    );
}

#[test]
fn columns_sparkline_scroll() {
    let cores = obj(r#"{"sys.cores":[0.1,0.5,0.9,1]}"#);
    assert_eq!(
        widths(
            "kind = \"columns\"\nmetric = \"sys.cores\"\nfit = \"as_many_as_fit\"",
            &cores
        ),
        (4.0, 1.0),
        "columns: one column per core, as many as fit"
    );
    assert_eq!(
        widths("kind = \"columns\"\nmetric = \"sys.cores\"", &cores),
        (4.0, 4.0),
        "fit = all keeps every core"
    );
    let spark = leaf(
        "kind = \"sparkline\"\nmetric = \"act.geiger\"",
        &sample("act.geiger"),
        15.0,
        8.0,
    );
    assert_eq!(vlen(&spark.text[0]), 15, "a sparkline draws its width");
    let t = "kind = \"scroll\"\nmetric = \"act.tasklist\"\nrows = 3\nmin_rows = 2";
    let sc = leaf(t, &sample("act.tasklist"), 30.0, 3.0);
    assert!(
        sc.text.len() == 3 && sc.text[2].contains('↓'),
        "a scroll list shows what is below: {:?}",
        sc.text
    );
    assert_eq!(
        leaf(t, &sample("act.tasklist"), 30.0, 2.0).text.len(),
        2,
        "and shrinks to its min_rows"
    );
}

#[test]
fn every_visual_draws_exactly_the_width_it_is_given() {
    let raw = raw_sample();
    let kinds: Vec<(&str, Obj)> = vec![
        (
            "kind = \"text\"\nmetric = \"model.name\"",
            obj(r#"{"model.name":"Opus 4.8 with a long name"}"#),
        ),
        (
            "kind = \"number\"\nmetric = \"cost.total\"",
            obj(r#"{"cost.total":12.34}"#),
        ),
        (
            "kind = \"bar\"\nmetric = \"context.hp\"",
            obj(r#"{"context.hp":42}"#),
        ),
        (
            "kind = \"meter\"\nmetric = \"context.hp\"\ngap = 1",
            obj(r#"{"context.hp":42}"#),
        ),
        (
            "kind = \"state\"\nmetric = \"model.effort\"\nshow_text = true",
            obj(r#"{"model.effort":"high"}"#),
        ),
        (
            "kind = \"sparkline\"\nmetric = \"act.geiger\"",
            sample("act.geiger"),
        ),
        (
            "kind = \"columns\"\nmetric = \"sys.cores\"\nfit = \"as_many_as_fit\"",
            sample("sys.cores"),
        ),
        (
            "kind = \"scroll\"\nmetric = \"act.subagents\"",
            sample("act.subagents"),
        ),
        ("kind = \"chat\"", raw.clone()),
    ];
    for (t, values) in kinds {
        let (nat, min) = widths(t, &values);
        let mut w = min;
        while w <= nat.min(min + 30.0) {
            let l = leaf(t, &values, w, 8.0);
            assert_eq!(l.fit.width, w, "{t} at {w}");
            for line in &l.text {
                assert!(vlen(line) as f64 <= w, "{t} at {w}: {:?}", l.text);
            }
            w += 1.0;
        }
    }
}
