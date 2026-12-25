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
    skin.script.read_vars();
    skin.script.take_notices()
}

/// The names of the variables that differ from the file.
fn changed(skin: &Skin) -> Vec<String> {
    let keys = skin.script.read_vars().1.into_keys();
    keys.map(|key| key.to_string()).collect()
}

#[test]
fn a_variable_that_is_too_large_is_not_saved() {
    let shared = "vars.x = table.create(2000, { [string.rep('k', 50000)] = true })";
    assert_eq!(notices(shared), ["vars.x is not saved: it is too large"]);
    let long = "vars[string.rep('k', 1100000)] = 1";
    let told = "vars: a key is not saved: it is too large";
    assert_eq!(notices(long), [told]);
    let wrong = "for i = 1, 500 do vars['v' .. i] = tostring end";
    assert_eq!(notices(wrong).len(), 50);
    let named = "vars[string.rep('k', 5000)] = tostring vars['a\\n\\27[1m'] = tostring";
    let long = format!(
        "vars.{} is not saved: a function is no data",
        "k".repeat(40)
    );
    let odd = "vars.a\u{fffd}\u{fffd}[1m is not saved: a function is no data";
    assert_eq!(notices(named), [odd, &long]);
}

#[test]
fn a_small_variable_is_saved_beside_large_ones() {
    let skin = Skin::new(
        "surfaces.under = function() return text { value = 'x' } end
        animate(function()
            local big = string.rep('k', 1100000)
            for i = 1, 20 do vars['a' .. i] = big end
            vars.z = 1
            wait(3)
            vars.a6 = 1
        end)",
    );
    for _ in 0..6 {
        skin.frame(None);
    }
    assert_eq!(changed(&skin), ["a6", "z"]);
}

#[test]
fn a_table_of_wrong_keys_is_not_read_for_nothing() {
    // Few entries in the outer table and many in all.
    let shared = "local t = {} for i = 1, 5000 do t[i + 0.5] = true end
        vars.x = table.create(10000, t)";
    let start = std::time::Instant::now();
    assert!(notices(shared)[0].starts_with("vars.x is not saved: a key in it is neither"));
    let took = start.elapsed();
    assert!(took.as_secs() < 5, "{took:?}");
}

#[test]
fn too_many_variables_hide_no_change_of_the_others() {
    for many in [
        "table.move(names, 1, 50000, 1, vars)",
        "for _, key in long do vars[key] = true end",
    ] {
        let stored = [("a", 1.0), ("b", 1.0), ("c", 1.0)];
        let stored = stored.map(|(key, n)| (Key::from(key), Literal::Number(n)));
        let vars = Vars {
            stored: std::sync::Arc::new(stored.into()),
            ..Vars::default()
        };
        let source = format!(
            "-- Made here, for a frame has little time on a slow computer.
            local names = table.create(50000, true)
            local long = {{}}
            for i = 1, 6 do long[i] = string.rep('k', 800000) .. i end
            surfaces.under = function()
                vars.a = 2 vars.b = nil {many}
                return text {{ value = 'x' }}
            end"
        );
        let skin = Skin::with_vars(&source, vars);
        skin.frame(None);
        assert_eq!(skin.error(), "");
        for _ in 0..3 {
            let changes = skin.script.read_vars().1;
            let removed = changes.iter().filter(|(_, value)| value.is_none());
            assert_eq!(removed.collect::<Vec<_>>(), [(&Key::from("b"), &None)]);
            let a = changes.get(&Key::from("a"));
            assert_eq!(a, Some(&Some(Literal::Number(2.0))), "{many}");
        }
        assert!(skin.script.take_notices().is_empty());
    }
}

/// Runs `code` in three frames of a skin and fails when they take long.
fn quick(code: &str) -> Skin {
    let skin = Skin::new(code);
    let start = std::time::Instant::now();
    for _ in 0..3 {
        skin.frame(None);
    }
    let took = start.elapsed();
    assert!(took.as_secs() < 5, "{took:?}");
    skin
}

#[test]
fn a_shared_table_counts_wherever_it_is() {
    let message = error(
        "(function()
            local few = {} for i = 1, 1500 do few[i] = 1 end
            return text { value = 'x', map = { few, few, few } }
        end)()",
    );
    assert!(message.contains("more than 4096 entries"), "{message}");
    // Three levels do in the first place and not in the second, seven levels down.
    let message = error(
        "(function()
            local shared = { { {} } }
            return text { value = 'x', map = { shared, { { { { { shared } } } } } } }
        end)()",
    );
    assert!(message.contains("deeper than 8"), "{message}");
}

#[test]
fn a_table_with_room_for_much_does_not_take_long() {
    // A table with room for a million entries and one of them, in many places.
    let shared = "local sparse = table.create(1000000) sparse[1] = 1";
    let vars = quick(&format!(
        "{shared} local all = {{}} for i = 1, 4900 do all[i] = sparse end
        local step = 0
        surfaces.under = function()
            refresh() step += 1
            vars.x = all vars.n = step
            return text {{ value = 'x' }}
        end"
    ));
    assert_eq!(vars.error(), "");
    let start = std::time::Instant::now();
    let changes = vars.script.read_vars().1;
    let took = start.elapsed();
    assert!(took.as_secs() < 2, "{took:?}");
    // Whether there is time for `x` depends on the computer.
    let n = changes.get(&Key::from("n"));
    assert_eq!(n, Some(&Some(Literal::Number(3.0))));

    // Many tables, and one long key in all of them.
    let keys = quick(
        "local long, all = string.rep('k', 1100000), {}
        for i = 1, 10000 do all[i] = { [long] = i } end
        surfaces.under = function()
            refresh()
            for i, t in all do vars[i] = t end
            vars.a = 1
            return text { value = 'x' }
        end",
    );
    assert_eq!(keys.error(), "");
    assert_eq!(changed(&keys), ["a"]);
    assert!(keys.script.take_notices()[0].ends_with("it is too large"));

    // A key that is not too long costs all the same, and there is an end to it.
    let much = quick(
        "local long, all = string.rep('k', 400000), {}
        for i = 1, 4000 do all[i] = { [long] = i } end
        surfaces.under = function()
            for i, t in all do vars[i] = t end
            return text { value = 'x' }
        end",
    );
    let first = changed(&much);
    assert!((1..=10).contains(&first.len()));
    // The others have their turn, and what was read does not pile up.
    for _ in 0..10 {
        let next = changed(&much);
        assert!(next.len() <= 20 && next != first, "{next:?}");
    }

    // Many entries under many tables that lie in each other.
    let deep = quick(
        "local t = table.create(9900, 1)
        for i = 1, 31 do t = { t } end
        surfaces.under = function() vars.t = t return text { value = 'x' } end",
    );
    assert_eq!(changed(&deep), ["t"]);

    let property = quick(&format!(
        "{shared} local all = {{}} for i = 1, 4000 do all[i] = sparse end
        local t = text {{ value = 'x', map = all }}
        surfaces.under = function() refresh() return t end"
    ));
    assert!(property.error().contains("map"), "{}", property.error());

    let elements = quick(&format!(
        "{shared} sparse[1] = nil sparse.a = 'y' local all = list {{}}
        for i = 1, 1900 do all[i] = text {{ value = 'x', map = sparse }} end
        surfaces.under = function() refresh() return all end"
    ));
    assert_eq!(elements.error(), "");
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
