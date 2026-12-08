//! The columns visual (once the equalizer): a one-row VU-meter, one column per channel, each column
//! as high and as coloured as its own value on an absolute 0..1 scale. It draws exactly the columns
//! it is given: more channels than columns are averaged into them, fewer are spread across them.
//! Ported from test/kit/render-equalizer.test.mjs.

mod common;

use common::{TestHost, load, strip};
use gamebar_core::ansi::{CRIT, OK};
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::nodes::visuals::{Leaf, columns};
use gamebar_core::nodes::{RenderCtx, Size, kind_of};
use gamebar_core::skin::resolve::{Tree, resolve_tree};
use gamebar_core::skin::vars::Scope;
use gamebar_core::text::vlen;

/// A box background, like the DOOM boxes.
const BOX: [f64; 3] = [28.0, 32.0, 54.0];

fn defaults() -> Obj {
    let mut p = Obj::new();
    for (k, s) in &kind_of("columns").unwrap().schema {
        p.set(*k, s.default.clone());
    }
    p
}

fn arr(vals: &[f64]) -> Value {
    Value::Arr(vals.iter().map(|v| Value::Num(*v)).collect())
}

/// A columns node bound to sys.cores, resolved with `vals`.
fn node(host: &TestHost, extra: &str, vals: &[f64]) -> Tree {
    let f = load(
        host,
        &format!(
            "[skin.s]\nroot = \"x\"\n[element.x]\nkind = \"columns\"\nmetric = \"sys.cores\"\n{extra}"
        ),
    );
    let mut values = Obj::new();
    values.set("sys.cores", arr(vals));
    let scope = Scope::new(None, None, None, &values, 0.0, 0.0);
    resolve_tree(&f.entry("s").unwrap().root, &scope, &values, &mut |_| {})
}

/// The equalizer of `vals` in `width` columns, drawn in colour `color` (null for the default).
fn eq(vals: &[f64], color: &str, width: usize) -> String {
    let mut host = TestHost::new();
    let tree = node(&host, "", vals);
    let color = json_parse(color).unwrap();
    let value = arr(vals);
    let params = defaults();
    let values = Obj::new();
    let script = Value::Obj(Obj::new());
    let mut ctx = RenderCtx {
        host: &mut host,
        assets: None,
        tick: 0.0,
        step: "octant".into(),
        now: 0.0,
        blank: false,
    };
    let leaf = Leaf {
        r: &tree.nodes[0],
        color: &color,
        value: &value,
        params: &params,
        width: width as f64,
        height: 1.0,
        surface: BOX,
        ctx: &mut ctx,
        script: &script,
        values: &values,
        ty: Some("channels"),
    };
    columns::draw(leaf).remove(0)
}

fn eq1(vals: &[f64]) -> String {
    eq(vals, "null", vals.len().max(1))
}

/// The foreground colour of each column, in order.
fn fgs(s: &str) -> Vec<[f64; 3]> {
    s.match_indices("38;2;")
        .filter_map(|(i, m)| {
            let rest = &s[i + m.len()..];
            let end = rest.find('m')?;
            let n: Vec<f64> = rest[..end]
                .split(';')
                .filter_map(|x| x.parse().ok())
                .collect();
            (n.len() == 3).then(|| [n[0], n[1], n[2]])
        })
        .collect()
}

#[test]
fn heights() {
    let out = eq1(&[0.0, 0.5, 1.0]);
    assert_eq!(vlen(&out), 3, "[0,.5,1] renders 3 columns");
    assert_eq!(
        strip(&out),
        " ▄█",
        "heights map 0 to blank, .5 to ▄, 1 to █"
    );
    assert_eq!(
        strip(&eq1(&[0.5])),
        "▄",
        ".5 is half height on the nine-level ramp"
    );
}

#[test]
fn each_column_is_coloured_by_its_own_value() {
    let warn = [224.0, 184.0, 64.0];
    assert_eq!(fgs(&eq1(&[0.0]))[0], OK, "0.0 is exactly green");
    assert_eq!(fgs(&eq1(&[0.5]))[0], warn, "0.5 is exactly yellow");
    assert_eq!(fgs(&eq1(&[1.0]))[0], CRIT, "1.0 is exactly red");
    let cols = fgs(&eq1(&[0.1, 0.5, 0.9]));
    assert!(
        cols[0][0] <= cols[1][0] && cols[1][0] <= cols[2][0],
        "red rises left to right"
    );
    assert!(
        cols[0][1] >= cols[1][1] && cols[1][1] >= cols[2][1],
        "green falls left to right"
    );
}

#[test]
fn it_draws_exactly_the_columns_it_is_given() {
    assert_eq!(
        vlen(&eq(&[0.5; 32], "null", 16)),
        16,
        "32 channels in 16 columns"
    );
    assert_eq!(
        vlen(&eq(&[0.5; 17], "null", 16)),
        16,
        "17 channels in 16 columns"
    );
    assert_eq!(
        vlen(&eq(&[0.5; 8], "null", 16)),
        16,
        "8 channels in 16 columns"
    );
    assert_eq!(
        strip(&eq(&[0.0, 1.0], "null", 4)),
        "  ██",
        "fewer channels are spread across, in order"
    );
    assert_eq!(
        vlen(&strip(&eq1(&[0.0, 1.0]))),
        2,
        "2 channels stay 2 columns"
    );
    let alternating: Vec<f64> = (0..32).map(|i| (i % 2) as f64).collect();
    let dens = strip(&eq(&alternating, "null", 16));
    assert!(
        dens.chars().all(|c| c == '▄'),
        "alternating 0/1 averages to all ▄: {dens:?}"
    );
    let out = eq(&[], "null", 5);
    assert!(
        vlen(&out) == 5 && strip(&out) == "     ",
        "an empty list draws its columns blank"
    );
}

#[test]
fn width_a_column_per_channel() {
    let host = TestHost::new();
    for n in [3usize, 8, 16] {
        let vals = vec![0.5; n];
        let all: Size = columns::size(&node(&host, "", &vals).nodes[0]);
        let fit: Size = columns::size(&node(&host, "fit = \"as_many_as_fit\"", &vals).nodes[0]);
        assert_eq!(
            (all.nat, all.min),
            (n as f64, n as f64),
            "N={n}: {n} columns"
        );
        assert_eq!(
            (fit.nat, fit.min),
            (n as f64, 1.0),
            "N={n}: down to one with as_many_as_fit"
        );
        assert_eq!(
            vlen(&eq(&vals, "null", n)),
            n,
            "N={n}: the line is exactly its columns"
        );
    }
}

#[test]
fn configurable_colour() {
    let solid = fgs(&eq1_with(&[0.1, 0.9], r##"[[0,"#ff0000"]]"##));
    assert!(
        solid.iter().all(|c| *c == [255.0, 0.0, 0.0]),
        "a single colour stop is solid"
    );
    let hex = fgs(&eq1_with(&[0.1, 0.9], r##""#00ff00""##));
    assert!(
        hex.iter().all(|c| *c == [0.0, 255.0, 0.0]),
        "a solid #hex string colours every column"
    );
    let mid = fgs(&eq1_with(&[0.5], r##"[[0,"#000000"],[100,"#ffffff"]]"##))[0];
    assert_eq!(
        mid,
        [128.0, 128.0, 128.0],
        "black to white at .5 is mid grey"
    );
    let hard = r##"[[50,"#00ff00"],[51,"#ffff00"]]"##;
    assert_eq!(
        fgs(&eq1_with(&[0.49], hard))[0],
        [0.0, 255.0, 0.0],
        "a hard stop: .49 is green"
    );
    assert_eq!(
        fgs(&eq1_with(&[0.52], hard))[0],
        [255.0, 255.0, 0.0],
        "a hard stop: .52 is yellow"
    );
}

fn eq1_with(vals: &[f64], color: &str) -> String {
    eq(vals, color, vals.len().max(1))
}
