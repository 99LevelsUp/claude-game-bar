//! The fit: the exact centre of a mirrored anchor, degradation inside each half, the drop order,
//! rows, switch cases, the empty rule and determinism. The trees are written in the skin format
//! with labels whose width and min_width make them shrinkable. Ported from
//! test/layout/fit.test.mjs.

mod common;

use std::collections::HashMap;
use std::time::Instant;

use common::{Opts, TestHost, ids, load, obj, try_draw};
use gamebar_core::js::Obj;
use gamebar_core::layout::fit::{Extra, Fit, OVERSIZED, Placed, fit_tree};
use gamebar_core::nodes::FitEnv;
use gamebar_core::skin::load::{MAX_DEPTH, SkinFile};
use gamebar_core::skin::resolve::resolve_tree;
use gamebar_core::skin::vars::Scope;

fn fit_with(
    host: &mut TestHost,
    f: &SkinFile,
    entry: &str,
    width: f64,
    rows: f64,
    game: Option<&Obj>,
) -> Fit {
    let values = Obj::new();
    let scope = Scope::new(game, None, None, &values, 0.0, 0.0);
    let tree = resolve_tree(
        &f.entry(entry).expect("the entry").root,
        &scope,
        &values,
        &mut |_| {},
    );
    let mut env = FitEnv {
        host,
        assets: None,
        step: "octant".into(),
    };
    fit_tree(tree, width, rows, &mut env, &mut |_| {})
}

fn fit(host: &mut TestHost, f: &SkinFile, entry: &str, width: f64, rows: f64) -> Fit {
    fit_with(host, f, entry, width, rows, None)
}

fn placed(
    host: &mut TestHost,
    f: &SkinFile,
    entry: &str,
    width: f64,
    rows: f64,
) -> HashMap<String, Placed> {
    ids(&fit(host, f, entry, width, rows))
}

fn bx(id: &str, w: u32, min: u32, extra: &str) -> String {
    format!(
        "[element.{id}]\nkind = \"label\"\ntext = \"{id}\"\nwidth = {w}\nmin_width = {min}\n{extra}\n"
    )
}

fn anchor_widths(p: &Placed) -> &[f64] {
    match &p.extra {
        Extra::Anchor { widths, .. } => widths,
        _ => panic!("not an anchor"),
    }
}

#[test]
fn centre() {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!(
            "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"anchor\"\nleft = \"l\"\ncenter = \"c\"\nright = \"r\"\n\
             [element.l]\nkind = \"list\"\nalign = \"end\"\ngap = 1\nchildren = [\"l1\", \"l2\"]\n\
             [element.r]\nkind = \"list\"\ngap = 1\nchildren = [\"r1\"]\n{}{}{}{}",
            bx("c", 12, 12, ""),
            bx("l1", 10, 4, "priority = 1"),
            bx("l2", 10, 4, ""),
            bx("r1", 30, 4, "")
        ),
    );
    let mut first_bad = None;
    for w in 40..=250 {
        let res = fit(&mut host, &f, "s", w as f64, 8.0);
        if res.clipped {
            continue;
        }
        let a = res.placed.as_ref().unwrap();
        let widths = anchor_widths(a);
        if widths[0] != ((w - 12) / 2) as f64 || widths[1] != 12.0 || a.w != w as f64 {
            first_bad = first_bad.or(Some(w));
        }
    }
    assert_eq!(
        first_bad, None,
        "the centre starts at floor((W - 12) / 2) at every width 40-250 that fits"
    );
}

fn halves(host: &TestHost) -> SkinFile {
    load(
        host,
        &format!(
            "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"anchor\"\nleft = \"l\"\ncenter = \"c\"\nright = \"r\"\n\
             [element.l]\nkind = \"list\"\nalign = \"end\"\ngap = 1\nchildren = [\"lopt\", \"lneed\"]\n\
             [element.r]\nkind = \"list\"\ngap = 1\nchildren = [\"rneed\", \"ropt\"]\n{}{}{}{}{}",
            bx("c", 10, 10, ""),
            bx("lopt", 20, 20, "priority = 1"),
            bx("lneed", 20, 20, ""),
            bx("rneed", 5, 5, ""),
            bx("ropt", 5, 5, "priority = 1")
        ),
    )
}

#[test]
fn drops_stay_in_their_half() {
    let mut host = TestHost::new();
    let f = halves(&host);
    let h = placed(&mut host, &f, "s", 70.0, 8.0);
    assert!(
        !h.contains_key("lopt")
            && h.contains_key("lneed")
            && h.contains_key("rneed")
            && h.contains_key("ropt")
    );
    assert!(h.contains_key("c"));
    assert_eq!(
        anchor_widths(&h["a"])[0],
        30.0,
        "the centre stays in the middle"
    );
}

#[test]
fn essential_nodes_and_switches() {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!(
            "[skin.s]\nroot = \"sw\"\n[element.sw]\nkind = \"switch\"\nchildren = [\"wide\", \"narrow\"]\n\
             [element.wide]\nkind = \"list\"\ngap = 1\nchildren = [\"e1\", \"e2\", \"o1\"]\n\
             [element.narrow]\nkind = \"list\"\nchildren = [\"n1\"]\n{}{}{}{}",
            bx("e1", 20, 20, ""),
            bx("e2", 20, 20, ""),
            bx("o1", 10, 10, "priority = 1"),
            bx("n1", 10, 10, "")
        ),
    );
    let e = placed(&mut host, &f, "s", 41.0, 8.0);
    assert!(
        e.contains_key("e1")
            && e.contains_key("e2")
            && !e.contains_key("o1")
            && !e.contains_key("n1")
    );
    let e = placed(&mut host, &f, "s", 40.0, 8.0);
    assert!(
        !e.contains_key("e1") && e.contains_key("n1"),
        "the switch moves on instead"
    );
}

#[test]
fn the_cut_end() {
    let mut host = TestHost::new();
    let mut t = String::from(
        "[skin.s]\nroot = \"l\"\n[skin.e]\nroot = \"le\"\n[element.l]\nkind = \"list\"\nchildren = [\"a1\", \"a2\", \"a3\"]\n\
         [element.le]\nkind = \"list\"\nalign = \"end\"\nchildren = [\"b1\", \"b2\", \"b3\"]\n",
    );
    for id in ["a1", "a2", "a3", "b1", "b2", "b3"] {
        t += &bx(id, 10, 10, "priority = 1");
    }
    let f = load(&host, &t);
    let c1 = placed(&mut host, &f, "s", 25.0, 8.0);
    assert!(
        c1.contains_key("a1") && c1.contains_key("a2") && !c1.contains_key("a3"),
        "drop from the end"
    );
    let c2 = placed(&mut host, &f, "e", 25.0, 8.0);
    assert!(
        !c2.contains_key("b1") && c2.contains_key("b2") && c2.contains_key("b3"),
        "align = end: from the start"
    );
}

#[test]
fn inner_switch_timing() {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!(
            "[skin.s]\nroot = \"l\"\n[element.l]\nkind = \"list\"\nchildren = [\"sw\", \"opt\"]\n\
             [element.sw]\nkind = \"switch\"\nchildren = [\"big\", \"small\"]\n{}{}{}",
            bx("big", 20, 20, ""),
            bx("small", 5, 5, ""),
            bx("opt", 10, 10, "priority = 1")
        ),
    );
    let i = placed(&mut host, &f, "s", 28.0, 8.0);
    assert!(
        i.contains_key("big") && !i.contains_key("opt"),
        "the optional node beside a switch goes first"
    );
    let i = placed(&mut host, &f, "s", 18.0, 8.0);
    assert!(
        i.contains_key("small") && !i.contains_key("big"),
        "then the inner switch takes its narrow form"
    );
    let i = placed(&mut host, &f, "s", 30.0, 8.0);
    assert!(
        i.contains_key("big") && i.contains_key("opt"),
        "with room for both, both stay"
    );
}

#[test]
fn rows() {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!(
            "[skin.s]\nroot = \"b\"\n[element.b]\nkind = \"box\"\ntitle = \"T\"\ndirection = \"vertical\"\n\
             children = [\"r1\", \"r2\", \"r3\", \"r4\", \"r5\"]\n{}{}{}{}{}",
            bx("r1", 5, 5, ""),
            bx("r2", 5, 5, ""),
            bx("r3", 5, 5, ""),
            bx("r4", 5, 5, "priority = 1"),
            bx("r5", 5, 5, "priority = 2")
        ),
    );
    let rw = fit(&mut host, &f, "s", 40.0, 6.0);
    assert!(
        rw.rows == 6.0 && !rw.clipped,
        "six rows fit a six-row budget with the title"
    );
    let rw = fit(&mut host, &f, "s", 40.0, 5.0);
    let rr = ids(&rw);
    assert_eq!(rw.rows, 5.0);
    assert_eq!(
        rw.tree.nodes[rr["b"].r].deco, 3.0,
        "in five rows the title row goes first"
    );
    assert!(rr.contains_key("r5"));
    let rw = fit(&mut host, &f, "s", 40.0, 3.0);
    let rr = ids(&rw);
    assert_eq!(rw.rows, 3.0);
    assert!(
        !rr.contains_key("r4")
            && !rr.contains_key("r5")
            && rr.contains_key("r1")
            && rr.contains_key("r3")
    );
}

#[test]
fn switch_cases() {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!(
            "[skin.s]\nroot = \"sw\"\n[element.sw]\nkind = \"switch\"\ncases = [\n\
             {{ when = \"= $flag = 1\", node = \"first\" }},\n{{ when = \"= $width > 50\", node = \"second\" }},\n\
             {{ node = \"third\" }},\n]\n{}{}{}",
            bx("first", 10, 10, ""),
            bx("second", 40, 40, ""),
            bx("third", 60, 60, "")
        ),
    );
    let mut cs = |w: f64, flag: u32| {
        let game = obj(&format!("{{\"flag\":{flag}}}"));
        ids(&fit_with(&mut host, &f, "s", w, 3.0, Some(&game)))
    };
    let a = cs(100.0, 0);
    assert!(
        a.contains_key("second") && !a.contains_key("first"),
        "a false case is skipped even when it fits"
    );
    assert!(
        cs(100.0, 1).contains_key("first"),
        "the first case whose condition holds is drawn"
    );
    let b = cs(55.0, 0);
    assert!(
        !b.contains_key("third") && b.contains_key("second"),
        "$width is the switch's room"
    );
    let res = fit(&mut host, &f, "s", 45.0, 8.0);
    assert!(res.clipped, "no case fits: the last is drawn cut");
    assert!(
        ids(&res).contains_key("third"),
        "the cut case is the last one"
    );
}

#[test]
fn a_nested_switch_reads_its_own_room() {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!(
            "[skin.side]\nroot = \"a\"\n[skin.row]\nroot = \"row\"\n[skin.boxed]\nroot = \"bx\"\n\
             [element.a]\nkind = \"anchor\"\nleft = \"sw\"\ncenter = \"mid\"\n\
             [element.row]\nkind = \"list\"\nchildren = [\"lead\", \"sw\"]\n\
             [element.bx]\nkind = \"box\"\nborder = \"light\"\npadding = 1\ndirection = \"vertical\"\nchildren = [\"sw\"]\n\
             [element.sw]\nkind = \"switch\"\ncases = [\n{{ when = \"= $width >= 50\", node = \"wide\" }},\n{{ node = \"narrow\" }},\n]\n{}{}{}{}",
            bx("mid", 40, 40, ""),
            bx("lead", 10, 10, ""),
            bx("wide", 12, 12, ""),
            bx("narrow", 6, 6, "")
        ),
    );
    let mut at = |entry: &str, w: f64| placed(&mut host, &f, entry, w, 3.0);
    let s100 = at("side", 100.0);
    assert!(
        s100.contains_key("narrow") && !s100.contains_key("wide"),
        "an anchor side of 30 of 100 is narrow"
    );
    assert!(
        at("side", 200.0).contains_key("wide"),
        "with 80 columns to the side it holds"
    );
    let r100 = at("row", 100.0);
    assert!(
        r100.contains_key("wide") && !r100.contains_key("narrow"),
        "a row of a list across: the row's room"
    );
    assert!(
        at("boxed", 54.0).contains_key("wide"),
        "in a box, $width is its inside: 50 of 54 holds"
    );
    assert!(
        at("boxed", 52.0).contains_key("narrow"),
        "48 of 52 does not"
    );

    // A switch without conditions starts where it did: only conditions move.
    let plain = load(
        &host,
        &format!(
            "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"anchor\"\nleft = \"sw\"\ncenter = \"mid\"\n\
             [element.sw]\nkind = \"switch\"\nchildren = [\"wide\", \"narrow\"]\n{}{}{}",
            bx("mid", 40, 40, ""),
            bx("wide", 12, 12, ""),
            bx("narrow", 6, 6, "")
        ),
    );
    assert!(
        placed(&mut host, &plain, "s", 100.0, 3.0).contains_key("wide"),
        "first case that fits, as before"
    );
}

#[test]
fn the_empty_rule() {
    let mut host = TestHost::new();
    let f = load(
        &host,
        &format!(
            "[skin.s]\nroot = \"l\"\n[element.l]\nkind = \"list\"\nchildren = [\"a\", \"b\", \"c\"]\n{}{}{}",
            bx("a", 5, 3, "empty_when = \"= 1 = 1\"\nempty = \"blank\""),
            bx("b", 5, 3, "empty_when = \"= 1 = 1\""),
            bx("c", 5, 5, "")
        ),
    );
    let em = placed(&mut host, &f, "s", 40.0, 8.0);
    assert_eq!(
        em["a"].w, 3.0,
        "empty = blank keeps the node at its minimum size"
    );
    assert!(!em.contains_key("b"), "empty = collapse takes no room");
}

#[test]
fn determinism() {
    let mut host = TestHost::new();
    let f = halves(&host);
    let a1 = format!("{:?}", fit(&mut host, &f, "s", 70.0, 8.0).placed);
    let a2 = format!("{:?}", fit(&mut host, &f, "s", 70.0, 8.0).placed);
    assert_eq!(
        a1, a2,
        "the same values and size give an identical placed tree"
    );
}

// ---- placed-size caps ----------------------------------------------------------------------------

fn anchor_chain(place: &str, depth: usize) -> String {
    let mut t = String::from("[skin.s]\nroot = \"a0\"\n");
    for i in 0..depth {
        t += &format!(
            "[element.a{i}]\nkind = \"anchor\"\n{place} = \"a{}\"\n",
            i + 1
        );
    }
    t + &format!("[element.a{depth}]\nkind = \"label\"\ntext = \"xy\"\n")
}

fn grid_chain(columns: u32, depth: usize) -> String {
    let mut t =
        String::from("[skin.s]\nroot = \"g0\"\n[element.x]\nkind = \"label\"\ntext = \"x\"\n");
    for i in 0..depth {
        t += &format!(
            "[element.g{i}]\nkind = \"grid\"\ncolumns = {columns}\nchildren = [\"g{}\", \"x\"]\n",
            i + 1
        );
    }
    t + &format!("[element.g{depth}]\nkind = \"label\"\ntext = \"xy\"\n")
}

fn draws(host: &mut TestHost, toml: &str, width: f64) -> Result<f64, String> {
    let f = load(host, toml);
    let o = Opts {
        width,
        rows: f64::INFINITY,
        ..Opts::default()
    };
    try_draw(host, &f, "s", o).map(|d| d.fit.width)
}

#[test]
fn a_size_that_doubles_at_every_level_fails_the_render_as_3x_did() {
    let mut host = TestHost::new();
    let t = Instant::now();
    for place in [
        "top_left",
        "left",
        "bottom_left",
        "top_right",
        "right",
        "bottom_right",
    ] {
        assert_eq!(
            draws(&mut host, &anchor_chain(place, MAX_DEPTH - 1), 80.0),
            Err(OVERSIZED.to_string()),
            "an anchor chain through {place}"
        );
    }
    for columns in [2, 1] {
        assert_eq!(
            draws(&mut host, &grid_chain(columns, MAX_DEPTH - 1), 80.0),
            Err(OVERSIZED.to_string()),
            "a grid chain in {columns} columns"
        );
    }
    let took = t.elapsed().as_millis();
    assert!(took < 5000, "and none of them is drawn ({took} ms)");
}

#[test]
fn a_chain_through_the_centre_still_draws() {
    let mut host = TestHost::new();
    assert!(draws(&mut host, &anchor_chain("center", MAX_DEPTH - 1), 80.0).is_ok());
}

#[test]
fn nodes_that_each_pass_may_not_cover_too_much_together() {
    let mut host = TestHost::new();
    // A column of 1,024 labels 1,000 wide (about a million cells for the column, as much again
    // for its labels) inside `layers` layers, each as large as the column.
    let wrapped = |layers: usize| {
        let ids: Vec<String> = (0..1024).map(|i| format!("\"b{i}\"")).collect();
        let mut t = format!(
            "[skin.s]\nroot = \"l0\"\n[element.col]\nkind = \"list\"\ndirection = \"vertical\"\n\
             children = [{}]\n",
            ids.join(", ")
        );
        for i in 0..1024 {
            t += &bx(&format!("b{i}"), 1000, 1000, "");
        }
        for i in 0..layers {
            let next = if i + 1 == layers {
                "col".to_string()
            } else {
                format!("l{}", i + 1)
            };
            t += &format!("[element.l{i}]\nkind = \"layers\"\nchildren = [\"{next}\"]\n");
        }
        t
    };
    assert_eq!(draws(&mut host, &wrapped(1), 80.0), Ok(1000.0));
    assert_eq!(
        draws(&mut host, &wrapped(3), 80.0),
        Err(OVERSIZED.to_string())
    );
}

#[test]
fn a_node_may_be_placed_exactly_as_wide_as_the_cap() {
    let mut host = TestHost::new();
    // A row of labels 1,000 columns wide (the most a label takes) and one for the rest.
    let wide = |w: f64| {
        let w = w as u32;
        let mut t = String::from("[skin.s]\nroot = \"row\"\n[element.row]\nkind = \"list\"\n");
        let n = w / 1000;
        let ids: Vec<String> = (0..=n).map(|i| format!("\"b{i}\"")).collect();
        t += &format!("children = [{}]\n", ids.join(", "));
        for i in 0..n {
            t += &bx(&format!("b{i}"), 1000, 1000, "");
        }
        t + &bx(&format!("b{n}"), w % 1000, w % 1000, "")
    };
    assert_eq!(draws(&mut host, &wide(65536.0), 80.0), Ok(65536.0));
    assert_eq!(
        draws(&mut host, &wide(65537.0), 80.0),
        Err(OVERSIZED.to_string())
    );
}
