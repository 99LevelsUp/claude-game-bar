//! What a skin can ask for without an end: sizes, counts and texts that would take the memory or the
//! time of the bar.

mod common;

use std::rc::Rc;

use common::Skin;
use gamebar_core::host::FsError;
use gamebar_core::lua::{Key, Literal, Package, Script, Surface, Vars};

fn error(tree: &str) -> String {
    let skin = Skin::showing(tree);
    skin.frame(None);
    skin.error()
}

#[test]
fn an_element_that_became_its_own_parent_is_no_endless_way() {
    let skin = Skin::new(
        "local b = grid { text { value = 'b' } }
        local a = grid { b }
        local t = grid { a }
        surfaces.under = function() return t end
        animate(function()
            wait(1)
            t[1] = nil a[1] = nil b[2] = a b[3] = function() return nil end
            local _ = b.measured
        end)",
    );
    skin.frame(None);
    skin.frame(None);
    assert!(skin.error().contains("needs a cell"), "{}", skin.error());
}

#[test]
fn a_scale_may_fall() {
    for kind in ["meter", "bar"] {
        let tree = format!("{kind} {{ value = 20, scale = function(x) return 1 - x end }}");
        assert_eq!(error(&tree), "");
    }
    // What is between the least and the value lies at the end where the scale begins.
    let falls = "value = 20, ch_width = 10, scale = function(x) return 1 - x end";
    for (tree, want) in [
        (format!("bar {{ {falls} }}"), "        ██\n"),
        (format!("meter {{ {falls} }}"), "□□□□□□□□■■\n"),
    ] {
        let skin = Skin::showing(&tree);
        skin.frame(None);
        assert_eq!(skin.drawn(10, 1), want, "{tree}");
    }
}

#[test]
fn a_share_has_a_least_and_a_largest_weight() {
    for weight in ["1e308", "0.0001"] {
        let message = error(&format!(
            "grid {{ text {{ value = 'x', grow = {weight} }} }}"
        ));
        assert!(
            message.contains("0 or a number from 0.001 to 1000"),
            "{message}"
        );
    }
}

#[test]
fn a_format_does_not_multiply_a_long_value() {
    // With twice as much of both it would be gigabytes, and nothing would look different.
    let skin = Skin::showing(
        "text { value = string.rep('x', 1000), format = string.rep('{value}', 1000) }",
    );
    skin.frame_on(&[(Surface::Under, 4, 1)], None);
    assert_eq!(skin.drawn(4, 1), "xxx…\n");
    let width = skin.script.measured(Surface::Under).unwrap().ch_width;
    assert!(width < 20_000, "{width}");
}

#[test]
fn spans_make_only_so_many_tracks() {
    let skin = Skin::new(
        "surfaces.under = function()
            local g = {}
            for i = 1, 300 do g[i] = text { value = 'x', row_span = 1000 } end
            return grid(g)
        end",
    );
    skin.frame(None);
    let want = "under: grid: its children need more than 3000 columns or rows";
    assert_eq!(skin.error(), want);
}

#[test]
fn functions_count_as_elements() {
    let message = error("grid(table.create(3000, function() return nil end))");
    assert_eq!(message, "under: grid: there are more than 2000 elements");
}

#[test]
fn texts_that_are_keys_count_too() {
    let message = error("text { value = 'x', map = { [string.rep('k', 300000)] = 'y' } }");
    assert!(message.contains("bytes of text"), "{message}");
}

#[test]
fn rows_that_nobody_sees_are_not_drawn() {
    // The share of a thousandth makes the grid as high as a grid can be.
    let skin = Skin::showing(
        "list { scroll_step = 1, grid { border = 'single', fill = '#102030',
            row_defs = { '0.001*', '10*' }, text { value = 'x', ch_height = 1000 },
            bar { value = 50 } } }",
    );
    skin.frame(None);
    assert_eq!(skin.error(), "");
    assert!(skin.drawn(20, 3).starts_with("┌"));
}

/// What the skin is told after a frame in which its function runs `code`.
fn notices(code: &str) -> Vec<String> {
    let skin = Skin::new(&format!(
        "surfaces.under = function() {code} return text {{ value = 'x' }} end"
    ));
    skin.frame(None);
    assert_eq!(skin.error(), "");
    skin.script.take_notices()
}

#[test]
fn variables_are_read_only_so_far() {
    let shared = "vars.x = table.create(2000, { [string.rep('k', 50000)] = true })";
    assert_eq!(notices(shared), ["vars.x is not kept: it is too large"]);
    // One frame reads two of them, not two hundred.
    let many = "local big = string.rep('k', 1100000) for i = 1, 200 do vars['v' .. i] = big end";
    assert_eq!(notices(many).len(), 2);
    let long = "vars[string.rep('k', 1100000)] = 1";
    assert_eq!(notices(long), ["vars: a key is too long"]);
    let wrong = "for i = 1, 500 do vars['v' .. i] = tostring end";
    assert_eq!(notices(wrong).len(), 50);
    let named = "vars[string.rep('k', 5000)] = tostring";
    assert_eq!(notices(named)[0].len(), 300);
}

#[test]
fn a_change_that_had_to_wait_keeps_its_time() {
    let skin = Skin::new(
        "local big = string.rep('k', 1100000)
        surfaces.under = function()
            if big then
                for i = 1, 20 do vars['a' .. i] = big end
                vars.z = 1
                big = nil
            end
            return text { value = 'x' }
        end",
    );
    skin.frame(None);
    // What another session changed meanwhile is put beside it by the times of both.
    let other = Some(Literal::Number(7.0));
    skin.script.take_over([(Key::from("z"), other)].into());
    for _ in 0..12 {
        skin.frame(None);
    }
    let edits = skin.script.take_edits();
    let found: Vec<_> = edits.iter().map(|e| (e.key.to_string(), e.at)).collect();
    assert_eq!(found, [("z".into(), 1.0)]);
    assert_eq!(edits[0].value, Some(Literal::Number(1.0)));
}

#[test]
fn a_variable_that_became_small_is_kept_beside_others_that_did_not() {
    let skin = Skin::new(
        "surfaces.under = function() return text { value = 'x' } end
        animate(function()
            local big = string.rep('k', 1100000)
            for i = 1, 6 do vars['a' .. i] = big end
            wait(9)
            vars.a6 = 1
        end)",
    );
    for _ in 0..20 {
        skin.frame(None);
    }
    let edits = skin.script.take_edits();
    let keys: Vec<_> = edits.iter().map(|e| e.key.to_string()).collect();
    assert_eq!(keys, ["a6"]);
}

#[test]
fn what_others_changed_replaces_a_waiting_value_that_cannot_be_kept() {
    let skin = Skin::new(
        "local big = string.rep('k', 1100000)
        surfaces.under = function()
            if big then
                for i = 1, 20 do vars['a' .. i] = big end
                vars.z = big
                big = nil
            end
            return text { value = vars.z == 7 and 'theirs' or 'ours' }
        end",
    );
    skin.frame(None);
    let other = Some(Literal::Number(7.0));
    skin.script.take_over([(Key::from("z"), other)].into());
    skin.frame(None);
    assert_eq!(skin.drawn(6, 1), "theirs\n");
}

#[test]
fn a_table_of_wrong_keys_is_not_read_for_nothing() {
    // Two hundred million entries, had each reference its own.
    let shared = "local t = {} for i = 1, 20000 do t[i + 0.5] = true end
        vars.x = table.create(10000, t)";
    let start = std::time::Instant::now();
    assert_eq!(notices(shared).len(), 2);
    let took = start.elapsed();
    assert!(took.as_secs() < 5, "{took:?}");
}

/// A package whose module is larger than a module may be.
struct Large(&'static str);

impl Package for Large {
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        let file = match path {
            "skin.luau" => self.0.into(),
            _ => vec![b' '; 2 << 20],
        };
        if file.len() > most {
            return Err(FsError::Other("too large".into()));
        }
        Ok(file)
    }
}

#[test]
fn a_file_that_runs_has_a_size_and_a_path_a_length() {
    let load = |source| {
        let loaded = Script::load(Rc::new(Large(source)), Vars::default());
        loaded.err().map(|e| e.message).unwrap_or_default()
    };
    assert_eq!(load("assert(#read('image') == 2 * 1024 * 1024)"), "");
    assert_eq!(load("require('m')"), "skin.luau:1: m.luau: too large");
    for call in ["read", "require"] {
        let source = format!("{call}(string.rep('a', 201))");
        let message = load(Box::leak(source.into_boxed_str()));
        assert_eq!(message, "skin.luau:1: a path is longer than 200 bytes");
    }
}
