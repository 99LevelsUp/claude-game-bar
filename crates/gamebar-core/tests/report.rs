//! What whoever makes a skin is told of it.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::Skin;
use gamebar_core::lua::{Key, Literal, Param, ParamKind, Surface, Vars};

fn has(lines: &[String], line: &str) -> bool {
    lines.iter().any(|l| l == line)
}

#[test]
fn every_element_is_told_with_its_place_and_what_the_net_did_to_it() {
    let skin = Skin::showing(
        "row { name = 'top',
            text { value = 'abcdef', min_ch_width = 2 },
            text { value = 'gone', min_ch_width = 4, priority = 1 } }",
    );
    skin.frame_on(&[(Surface::Under, 5, 1)], None);
    let lines = skin.script.report();
    let text = lines.join("\n");
    assert_eq!(lines[0], "under 5x1", "{text}");
    assert!(has(&lines, "  top[2] text, dropped"), "{text}");
    let line = "  top[1] text 0,0 5x1, shrunk from 6 columns, shrunk from 2 rows";
    assert!(has(&lines, line), "{text}");
}

#[test]
fn an_empty_text_is_not_dropped() {
    let skin = Skin::showing("grid { text { value = '' }, text { value = 'x' } }");
    skin.frame(None);
    let text = skin.script.report().join("\n");
    assert!(text.contains("  grid 0,0 80x5"), "{text}");
    assert!(!text.contains("dropped"), "{text}");
    assert!(!text.contains("shrunk"), "{text}");
}

#[test]
fn calls_are_told_with_their_part_of_the_time() {
    let skin = Skin::new(
        "surfaces.under = function()
            return grid { column_defs = { '*' }, row_defs = { '*' }, function() return text { value = 'x' } end }
        end
        animate(function() wait(0) end)",
    );
    skin.frame(None);
    let text = skin.script.report().join("\n");
    for (what, limit) in [
        ("the function", 20),
        ("a function in a cell or of a list", 20),
        ("a coroutine", 5),
        ("loading", 200),
    ] {
        let line = text
            .lines()
            .find(|l| l.starts_with(&format!("  {what} took")));
        let line = line.unwrap_or_else(|| panic!("{what}: {text}"));
        assert!(line.ends_with(&format!(" % of its {limit} ms")), "{line}");
        assert!(line.contains(", 1x)"), "{line}");
    }
    assert!(text.contains("  a layout took "), "{text}");
}

#[test]
fn an_error_is_told_with_its_line() {
    let skin = Skin::new("surfaces.under = function()\nerror('no') end");
    skin.frame(None);
    let lines = skin.script.report();
    assert!(has(&lines, "  it draws nothing"), "{lines:?}");
    assert!(has(&lines, "  error: skin.luau:2: no"), "{lines:?}");
}

#[test]
fn a_variable_of_its_own_is_told_without_its_value() {
    let faces = Param {
        name: "faces".into(),
        kind: ParamKind::Number,
        default: None,
    };
    let stored = BTreeMap::from([
        (Key::from("faces"), Literal::Number(5.0)),
        (Key::from("token"), Literal::from("secret")),
        (Key::from("old"), Literal::Flag(true)),
    ]);
    let vars = Vars {
        params: vec![faces],
        stored: Arc::new(stored),
        ..Vars::default()
    };
    let skin = Skin::with_vars("vars.old = nil vars.new = 'abc' vars.bad = print", vars);
    skin.script.read_vars();
    let text = skin.script.report().join("\n");
    let line = "  variables of its own: new (5 bytes), token (8 bytes)";
    assert!(text.contains(line), "{text}");
    assert!(
        !text.contains("secret") && !text.contains("faces"),
        "{text}"
    );
}
