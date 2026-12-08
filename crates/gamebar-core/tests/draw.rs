//! What a script returns is drawn: its `params.color` and `params.background` replace the colours
//! the node resolved before the scripts ran, for a leaf and a container, and an invalid colour
//! leaves the skin's in place. Also the overflow cut and a container's fill. Ported from
//! test/layout/draw.test.mjs (the script outputs are given by placement path, as the JavaScript's
//! test did; no script is run).

mod common;

use common::{Drawn, Opts, TestHost, build, draw, ids, obj, raw_sample};
use gamebar_core::js::{Obj, Value};
use gamebar_core::nodes::paint::{bg_esc, fg_esc};
use gamebar_core::skin::load::SkinFile;

fn draw_with(
    host: &mut TestHost,
    f: &SkinFile,
    entry: &str,
    width: f64,
    scripts: Obj,
    values: Obj,
) -> Drawn {
    draw(
        host,
        f,
        entry,
        Opts {
            width,
            rows: f64::INFINITY,
            values,
            scripts,
            now: 1793500000.0,
            ..Opts::default()
        },
    )
}

fn script(path: &str, param: &str, value: &str) -> Obj {
    let mut params = Obj::new();
    params.set(param, Value::str(value));
    let mut out = Obj::new();
    out.set("params", Value::Obj(params));
    let mut all = Obj::new();
    all.set(path, Value::Obj(out));
    all
}

fn path_of(d: &Drawn, id: &str) -> String {
    let p = ids(&d.fit);
    let placed = p.get(id).unwrap_or_else(|| panic!("{id} is placed"));
    d.fit.tree.nodes[placed.r].path.clone()
}

const PAINTED: &str = r##"
[skin.painted]
root = "row"

[element.row]
kind = "list"
gap = 1
children = ["hi", "box"]

[element.hi]
kind = "label"
text = "hello"
color = "#00ff00"

[element.box]
kind = "box"
title = "BOX"
children = [{ kind = "label", text = "in" }]
"##;

#[test]
fn a_scripts_colours_are_drawn() {
    let mut host = TestHost::new();
    let f = build(&host, PAINTED);
    let plain = draw_with(&mut host, &f, "painted", 60.0, Obj::new(), raw_sample());
    let label = path_of(&plain, "hi");
    let bx = path_of(&plain, "box");
    let red = fg_esc([255.0, 0.0, 0.0]);
    let green = fg_esc([0.0, 255.0, 0.0]);
    let blue = bg_esc([0.0, 0.0, 255.0]);
    let joined = |d: &Drawn| d.lines.join("\n");
    assert!(
        joined(&plain).contains(&green) && !joined(&plain).contains(&red),
        "without a script: the skin's green"
    );

    let r = draw_with(
        &mut host,
        &f,
        "painted",
        60.0,
        script(&label, "color", "#ff0000"),
        raw_sample(),
    );
    assert!(
        joined(&r).contains(&red) && !joined(&r).contains(&green),
        "a script's params.color is drawn"
    );

    let bad = draw_with(
        &mut host,
        &f,
        "painted",
        60.0,
        script(&label, "color", "not a colour"),
        raw_sample(),
    );
    assert_eq!(
        joined(&bad),
        joined(&plain),
        "an invalid colour from a script leaves the skin's colour"
    );

    let b = draw_with(
        &mut host,
        &f,
        "painted",
        60.0,
        script(&bx, "background", "#0000ff"),
        raw_sample(),
    );
    assert!(
        joined(&b).contains(&blue) && !joined(&plain).contains(&blue),
        "params.background on a container"
    );
}

const TREE: &str = r##"
[skin.tree]
root = "outer"
[element.outer]
kind = "list"
gap = 1
color = "#ffffff"
children = ["plainkid", "greenkid", "inner", "greenbox"]
[element.plainkid]
kind = "label"
text = "aa"
[element.greenkid]
kind = "label"
text = "bb"
color = "#00ff00"
[element.inner]
kind = "list"
children = [{ kind = "label", text = "cc" }]
[element.greenbox]
kind = "list"
color = "#00ff00"
children = [{ kind = "label", text = "dd" }]
"##;

/// The colour a text is drawn in: the last foreground set before it.
fn colour_of(d: &Drawn, text: &str) -> Option<String> {
    let line = d.lines.iter().find(|l| l.contains(text))?;
    let before = &line[..line.find(text)?];
    let mut last = None;
    let mut rest = before;
    while let Some(i) = rest.find("\x1b[38;2;") {
        let tail = &rest[i..];
        let end = tail.find('m')?;
        last = Some(tail[..=end].to_string());
        rest = &tail[end + 1..];
    }
    last
}

#[test]
fn a_scripts_colour_on_a_container_reaches_its_children() {
    let mut host = TestHost::new();
    let f = build(&host, TREE);
    let base = draw_with(&mut host, &f, "tree", 60.0, Obj::new(), raw_sample());
    let outer = base.fit.tree.nodes[base.fit.placed.as_ref().unwrap().r]
        .path
        .clone();
    let painted = draw_with(
        &mut host,
        &f,
        "tree",
        60.0,
        script(&outer, "color", "#ff0000"),
        raw_sample(),
    );
    let red = fg_esc([255.0, 0.0, 0.0]);
    let green = fg_esc([0.0, 255.0, 0.0]);
    assert_eq!(
        colour_of(&base, "aa"),
        Some(fg_esc([255.0, 255.0, 255.0])),
        "a child inherits the skin's colour"
    );
    assert_eq!(
        colour_of(&painted, "aa"),
        Some(red.clone()),
        "a child takes the script's colour"
    );
    assert_eq!(
        colour_of(&painted, "cc"),
        Some(red),
        "and so does a grandchild"
    );
    assert_eq!(
        colour_of(&painted, "bb"),
        Some(green.clone()),
        "a child with its own colour keeps it"
    );
    assert_eq!(
        colour_of(&painted, "dd"),
        Some(green),
        "and so do the children that inherit it"
    );
}

#[test]
fn overflow_clip_and_ellipsis_end_with_an_ellipsis() {
    let mut host = TestHost::new();
    let mut cut = |overflow: &str| {
        let f = build(
            &host,
            &format!(
                "[skin.cut]\nroot = \"t\"\n[element.t]\nkind = \"text\"\nmetric = \"git.branch\"\nwidth = 6\noverflow = \"{overflow}\"\n"
            ),
        );
        let d = draw_with(
            &mut host,
            &f,
            "cut",
            6.0,
            Obj::new(),
            obj(r#"{"git.branch":"claude-game-bar"}"#),
        );
        d.text[0].clone()
    };
    let ell = cut("ellipsis");
    let clip = cut("clip");
    assert_eq!(clip, "claud…", "overflow = \"clip\" ends the cut with …");
    assert_eq!(ell, clip, "and \"ellipsis\" draws the same");
}

#[test]
fn a_containers_fill_reaches_its_right_edge() {
    let mut host = TestHost::new();
    for c in ["box", "grid"] {
        let extra = if c == "box" {
            "padding = 1\ntitle = \"T\"\ndirection = \"vertical\"\n"
        } else {
            "lines = \"none\"\n"
        };
        let f = build(
            &host,
            &format!(
                "[skin.panel]\nroot = \"b\"\n[element.b]\nkind = \"{c}\"\nfill = \"#102030\"\n{extra}\
                 children = [{{ kind = \"label\", text = \"ab\", background = \"#102030\" }}, \
                 {{ kind = \"label\", text = \"c\", background = \"#102030\" }}]\n"
            ),
        );
        let d = draw_with(&mut host, &f, "panel", 20.0, Obj::new(), raw_sample());
        for l in &d.lines {
            let l = l.strip_prefix("\x1b[0m").unwrap_or(l);
            let l = l.strip_suffix("\x1b[0m").unwrap_or(l);
            // A column drawn on the terminal's background inside the box or cell: a reset to it
            // followed by something visible.
            let bare = l.match_indices("\x1b[49m").any(|(i, m)| {
                l[i + m.len()..]
                    .chars()
                    .next()
                    .is_some_and(|ch| ch != '\x1b')
            });
            assert!(
                !bare,
                "a {c}'s fill reaches its right edge on every row: {:?}",
                d.lines
            );
        }
    }
}
