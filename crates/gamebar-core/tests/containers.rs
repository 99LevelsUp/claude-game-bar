//! The containers' drawing: grid lines from the arms that are there, selection as an index or a
//! list, equal cells, a box's decoration order, inherited backgrounds, align = between, glyphs laid
//! over glyphs in layers, and the cut at the terminal's edge. Ported from
//! test/nodes/containers.test.mjs.

mod common;

use common::{Drawn, Opts, TestHost, draw, load, obj, strip};
use gamebar_core::js::Obj;
use gamebar_core::layout::draw::clip_line;
use gamebar_core::layout::fit::Extra;
use gamebar_core::skin::load::SkinFile;
use gamebar_core::text::vlen;

fn render(
    host: &mut TestHost,
    f: &SkinFile,
    entry: &str,
    width: f64,
    rows: f64,
    scripts: &str,
    game: Option<&Obj>,
) -> Drawn {
    draw(
        host,
        f,
        entry,
        Opts {
            width,
            rows,
            game,
            scripts: obj(scripts),
            ..Opts::default()
        },
    )
}

const GRID: &str = r#"
[skin.s]
root = "g"
[element.g]
kind = "grid"
lines = "light"
selected_lines = "heavy"
children = [{ kind = "repeat", template = "cell", items = [
  { id = "c0", t = "a" }, { id = "c1", t = "b" }, { id = "c2", t = "c" }, { id = "c3", t = "d" },
] }]
[element.cell]
kind = "label"
text = "{t}"
"#;

#[test]
fn grid_lines_and_selection() {
    let mut host = TestHost::new();
    let grid = load(&host, GRID);
    let one = render(
        &mut host,
        &grid,
        "s",
        9.0,
        3.0,
        r#"{"g":{"selected":2}}"#,
        None,
    )
    .text;
    let t: Vec<&str> = one.iter().map(|l| l.trim()).collect();
    assert_eq!(
        t,
        ["┌─┬─┏━┓─┐", "│a│b┃c┃d│", "└─┴─┗━┛─┘"],
        "one selected cell gets a closed frame"
    );
    let two = render(
        &mut host,
        &grid,
        "s",
        9.0,
        3.0,
        r#"{"g":{"selected":[1,2]}}"#,
        None,
    )
    .text;
    assert_eq!(
        two[0].trim(),
        "┌─┏━┳━┓─┐",
        "two neighbouring selected cells share a full joint"
    );
    assert_eq!(two[2].trim(), "└─┗━┻━┛─┘");
    let by_id = render(
        &mut host,
        &grid,
        "s",
        9.0,
        3.0,
        r#"{"g":{"selected":["c2"]}}"#,
        None,
    )
    .text;
    assert_eq!(
        by_id, one,
        "selected: 2 and selected: [\"c2\"] select the same cell"
    );
    let none = render(
        &mut host,
        &grid,
        "s",
        9.0,
        3.0,
        r#"{"g":{"selected":null}}"#,
        None,
    )
    .text;
    assert_eq!(none[0].trim(), "┌─┬─┬─┬─┐", "selected: null selects none");
    let raw_two = render(
        &mut host,
        &grid,
        "s",
        9.0,
        3.0,
        r#"{"g":{"selected":[1,2]}}"#,
        None,
    )
    .lines;
    assert!(
        raw_two[0].contains("\x1b[38;2;255;255;255m┳"),
        "the shared joint is in the selected colour"
    );
}

fn cell_w(d: &Drawn) -> f64 {
    match &d.fit.placed.as_ref().unwrap().extra {
        Extra::Grid(g) => g.cell_w,
        _ => panic!("not a grid"),
    }
}

#[test]
fn equal_cells() {
    let mut host = TestHost::new();
    let eq = load(
        &host,
        r#"
[skin.s]
root = "g"
[element.g]
kind = "grid"
children = [
  { kind = "label", text = "x", width = 6, min_width = 2 },
  { kind = "label", text = "y", width = 4, min_width = 4 },
  { kind = "label", text = "z", width = 3, min_width = 1 },
]
"#,
    );
    let short = render(&mut host, &eq, "s", 17.0, 3.0, "{}", None);
    assert_eq!(
        cell_w(&short),
        4.0,
        "short of room, every cell shrinks together to the widest minimum"
    );
    let wide = render(&mut host, &eq, "s", 40.0, 3.0, "{}", None);
    assert_eq!(
        cell_w(&wide),
        6.0,
        "with room, every cell is as wide as the widest natural width"
    );
}

#[test]
fn a_box_gives_up_decoration_before_content() {
    let mut host = TestHost::new();
    let bx = load(
        &host,
        r#"
[skin.s]
root = "b"
[element.b]
kind = "box"
title = "T"
border = "light"
direction = "vertical"
children = [
  { kind = "label", text = "one" },
  { kind = "label", text = "two" },
  { kind = "label", text = "three", priority = 1 },
]
"#,
    );
    let b = render(&mut host, &bx, "s", 20.0, 5.0, "{}", None).text;
    assert!(
        b.len() == 5 && b[0].contains('┌') && b[0].contains(" T "),
        "with room the border holds the title"
    );
    let b = render(&mut host, &bx, "s", 20.0, 3.0, "{}", None).text;
    let all = b.join("");
    assert!(
        b.len() == 3 && !all.contains('┌') && all.contains("three"),
        "the border goes before any row: {b:?}"
    );
    let b = render(&mut host, &bx, "s", 20.0, 2.0, "{}", None).text;
    let all = b.join("");
    assert!(
        b.len() == 2 && !all.contains("three") && all.contains("two"),
        "then the optional row goes"
    );
}

#[test]
fn inherited_background() {
    let mut host = TestHost::new();
    let bg = load(
        &host,
        r#"
[skin.s]
root = "b"
[element.b]
kind = "box"
fill = "$panel"
separator = "|"
children = [{ kind = "label", text = "a" }, { kind = "label", text = "b" }]
"#,
    );
    let game = obj(r##"{"panel":"#1c2036"}"##);
    let line = render(&mut host, &bg, "s", 10.0, 1.0, "{}", Some(&game)).lines[0].clone();
    assert!(
        line.contains("\x1b[48;2;28;32;54m"),
        "the box's fill is drawn"
    );
    // No reset to the terminal's background before a separator.
    let bare_sep = line.match_indices("\x1b[49m").any(|(i, m)| {
        let rest = &line[i + m.len()..];
        let upto = rest.find('\x1b').unwrap_or(rest.len());
        rest[..upto].contains('|')
    });
    assert!(
        !bare_sep && strip(&line).contains("a|b"),
        "children and separators are drawn on the fill"
    );
}

#[test]
fn list_between() {
    let mut host = TestHost::new();
    let between = load(
        &host,
        r#"
[skin.s]
root = "l"
[element.l]
kind = "list"
align = "between"
children = [{ kind = "label", text = "<<" }, { kind = "label", text = ">>" }]
[element.wide]
kind = "list"
direction = "vertical"
cross = "stretch"
children = [{ kind = "label", text = "12345678901234567890" }, "l"]
[skin.w]
root = "wide"
"#,
    );
    let bt = render(&mut host, &between, "w", 20.0, 2.0, "{}", None).text[1].clone();
    assert_eq!(
        bt,
        format!("<<{}>>", " ".repeat(16)),
        "two children of align = between sit at the edges"
    );
}

/// The JavaScript's check, by hand: after dropping bold, normal and foreground escapes, the red
/// background is followed either by spaces and "42", or by text without escapes, one escape and
/// "42".
fn red_under_42(line: &str) -> bool {
    let mut s = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("\x1b[") {
        s += &rest[..i];
        let tail = &rest[i + 2..];
        let end = tail.find('m').map(|e| e + 1).unwrap_or(tail.len());
        let body = &tail[..end.saturating_sub(1)];
        let drop = body == "1" || body == "22" || body == "39" || body.starts_with("38;2;");
        if !drop {
            s += &rest[i..i + 2 + end];
        }
        rest = &tail[end..];
    }
    s += rest;
    let key = "48;2;255;0;0m";
    s.match_indices(key).any(|(i, _)| {
        let after = &s[i + key.len()..];
        if after.trim_start().starts_with("42") {
            return true;
        }
        let upto = after.find('\x1b').unwrap_or(after.len());
        let esc = &after[upto..];
        if let Some(e) = esc.strip_prefix("\x1b[") {
            let e = e.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';');
            let e = e.trim_start_matches('m');
            return e.starts_with("42");
        }
        false
    })
}

#[test]
fn glyph_over_glyph() {
    let mut host = TestHost::new();
    let layers = load(
        &host,
        r##"
[skin.s]
root = "ly"
[element.ly]
kind = "layers"
children = [
  { kind = "label", text = "      ", background = "#ff0000" },
  { kind = "label", text = "42", place = "center" },
]
"##,
    );
    let line = render(&mut host, &layers, "s", 6.0, 1.0, "{}", None).lines[0].clone();
    assert!(strip(&line).contains("42"));
    assert!(
        red_under_42(&line),
        "a glyph laid over a layer keeps that layer's background: {line:?}"
    );
}

#[test]
fn a_bar_too_wide_is_cut_at_the_edge() {
    let link = "\x1b]8;;https://x.test\x1b\\abcdef\x1b]8;;\x1b\\";
    let cut = clip_line(&format!("\x1b[31m{link}ghij"), 4.0);
    assert_eq!(vlen(&cut), 4);
    assert_eq!(strip(&cut), "abcd");
    assert!(
        cut.contains("\x1b]8;;\x1b\\") && cut.ends_with("\x1b[0m"),
        "keeps colours, closes a link, resets"
    );
    assert_eq!(
        strip(&clip_line("ab🙂cd", 3.0)),
        "ab ",
        "a wide glyph that would cross the edge is left out"
    );
    assert_eq!(
        clip_line("abc", 5.0),
        "abc",
        "a line that fits is left as it is"
    );
}

#[test]
fn size_contract() {
    let mut host = TestHost::new();
    let grid = load(&host, GRID);
    for w in [9.0, 12.0, 20.0, 40.0] {
        for l in render(&mut host, &grid, "s", w, 3.0, "{}", None).lines {
            assert!(
                vlen(&l) as f64 <= w,
                "no line is wider than the terminal ({w}): {l:?}"
            );
        }
    }
}
