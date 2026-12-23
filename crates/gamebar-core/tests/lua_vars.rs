//! `vars`: what a script reads there, and which of its changes are kept.

mod common;

use common::Skin;
use gamebar_core::lua::{
    Edit, Key, Literal, Param, ParamKind, Surface, VARS_ENTRIES, VARS_SIZE, Vars, parse,
};

fn data(text: &str) -> Literal {
    parse(text.as_bytes(), 40, usize::MAX).unwrap()
}

fn param(name: &str, kind: ParamKind, default: Option<&str>) -> Param {
    Param {
        name: name.into(),
        kind,
        default: default.map(data),
    }
}

/// A skin with the parameters `size` and `title`, whose file holds `stored`, and whose function
/// runs `code` in each frame that asks for it.
fn skin(stored: &str, code: &str) -> Skin {
    let Literal::Table(stored) = data(stored) else {
        panic!("{stored}");
    };
    let vars = Vars {
        params: vec![
            param("size", ParamKind::Number, Some("5")),
            param("title", ParamKind::Text, None),
            param("marks", ParamKind::Table, Some("{ 1, 2 }")),
        ],
        stored,
    };
    let source = format!(
        "step = 0
        surfaces.under = function()
            step += 1
            refresh()
            {code}
            local keys = {{}}
            for key, value in pairs(vars) do
                table.insert(keys, `{{key}}={{if type(value) == 'table' or #tostring(value) > 100 then '#' .. #value else value}}`)
            end
            table.sort(keys)
            return text {{ value = table.concat(keys, ' ') }}
        end"
    );
    Skin::with_vars(&source, vars)
}

/// What the skin sees in `vars` in the next frame.
fn step(skin: &Skin) -> String {
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    assert_eq!(skin.error(), "");
    skin.drawn(200, 1).trim_end().to_owned()
}

/// The changes since the last call, as they would be written.
fn edits(skin: &Skin) -> String {
    let write = |e: Edit| {
        let value = e.value.map_or("nil".into(), |v| v.write());
        format!("{}={value}@{}", e.key, e.at)
    };
    let all = skin.script.take_edits().into_iter().map(write);
    all.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_stored_value_comes_before_the_default() {
    let new = skin("{}", "");
    assert_eq!(step(&new), "marks=#2 size=5");
    let old = skin("{ size = 7, title = 'x', [3] = true }", "");
    assert_eq!(step(&old), "3=true marks=#2 size=7 title=x");
    // Reading and defaults change nothing.
    step(&old);
    assert_eq!((edits(&new).as_str(), edits(&old).as_str()), ("", ""));
    assert!(new.script.take_notices().is_empty());

    let wrong = skin("{ size = 'big' }", "");
    assert_eq!(step(&wrong), "marks=#2 size=5");
    assert_eq!(wrong.script.take_notices(), ["vars.size must be a number"]);
}

#[test]
fn a_change_is_found_with_its_time_and_told_once() {
    let skin = skin(
        "{ a = 1 }",
        "if step == 2 then vars.a = 2 vars.size = 6 vars.b = { x = { 1 } } end
        if step == 3 then vars.b.x[2] = 'y' table.insert(vars.marks, 3) end
        if step == 4 then vars.a = nil vars.size = nil vars.marks = { 1, 2 } end
        if step == 5 then vars.a = nil vars.b.x[2] = 'y' end",
    );
    assert_eq!(step(&skin), "a=1 marks=#2 size=5");
    assert_eq!(edits(&skin), "");
    step(&skin);
    assert_eq!(edits(&skin), "a=2@2 b={x = {1}}@2 size=6@2");
    assert_eq!(edits(&skin), "");
    step(&skin);
    assert_eq!(edits(&skin), "b={x = {1, \"y\"}}@3 marks={1, 2, 3}@3");
    // The default is back for the next one who reads it.
    step(&skin);
    assert_eq!(edits(&skin), "a=nil@4 marks={1, 2}@4 size=nil@4");
    assert_eq!(step(&skin), "b=#0 marks=#2 size=5");
    assert_eq!(edits(&skin), "");
}

#[test]
fn a_default_that_is_removed_is_no_change() {
    let skin = skin("{}", "if step == 1 then vars.size = nil end");
    step(&skin);
    assert_eq!(edits(&skin), "");
    assert_eq!(step(&skin), "marks=#2 size=5");
}

#[test]
fn a_variable_is_read_as_it_is_now() {
    let skin = skin("{ a = 1 }", "vars.a = vars.a + 1");
    for n in 2..5 {
        assert_eq!(step(&skin), format!("a={n} marks=#2 size=5"));
    }
}

#[test]
fn a_parameter_keeps_its_type() {
    let skin = skin(
        "{ size = 7 }",
        "if step == 1 then vars.size = 'big' end
        if step == 2 then vars.size = {} vars.title = {} end
        if step == 3 then vars.size = 'big' end",
    );
    step(&skin);
    assert_eq!(skin.script.take_notices(), ["vars.size must be a number"]);
    assert_eq!(step(&skin), "marks=#2 size=#0 title=#0");
    assert_eq!(skin.script.take_notices(), ["vars.title must be a string"]);
    assert_eq!(step(&skin), "marks=#2 size=big");
    assert_eq!(step(&skin), "marks=#2 size=7");
    assert_eq!(edits(&skin), "");
    assert!(skin.script.take_notices().is_empty());
}

#[test]
fn what_is_no_data_is_left_out() {
    let skin = skin(
        "{ old = 1 }",
        "if step == 1 then
            vars.f = function() end
            vars.old = function() end
            vars.t = { 1, function() end, x = { y = 0/0 }, [1.5] = 2 }
            vars.loop = { a = {} }
            vars.loop.a.up = vars.loop
            local shared = { 1 }
            vars.twice = { shared, shared }
            local deep = {}
            vars.deep = deep
            for i = 2, 33 do deep.d = {} deep = deep.d end
        end
        if step == 2 then
            assert(vars.f == nil and vars.loop == nil and vars.deep == nil)
            assert(vars.old == 1 and #vars.t == 1 and vars.t.x.y == nil)
        end",
    );
    step(&skin);
    assert_eq!(edits(&skin), "t={1, x = {}}@1 twice={{1}, {1}}@1");
    let mut told = skin.script.take_notices();
    told.sort();
    assert_eq!(told.len(), 5, "{told:?}");
    assert_eq!(
        told[0],
        "vars.deep: a table more than 32 levels deep is not kept"
    );
    assert_eq!(told[1], "vars.f: a function is not kept");
    assert_eq!(told[2], "vars.loop: a table that holds itself is not kept");
    assert_eq!(told[3], "vars.old: a function is not kept");
    assert!(told[4].starts_with("vars.t: "), "{}", told[4]);
    // The table holds what is kept, so nothing is said again.
    step(&skin);
    assert_eq!(edits(&skin), "");
    assert!(skin.script.take_notices().is_empty());
}

#[test]
fn a_table_is_as_deep_as_the_place_where_it_is() {
    // 20 levels do in one place and not in the other, whichever is read first.
    for (near, far) in [("a", "b"), ("b", "a")] {
        let skin = skin(
            "{}",
            &format!(
                "if step == 1 then
                    local shared = {{}}
                    for i = 2, 20 do shared = {{ d = shared }} end
                    local deep = shared
                    for i = 1, 13 do deep = {{ d = deep }} end
                    vars.{near} = {{ shared, shared }}
                    vars.{far} = deep
                end"
            ),
        );
        step(&skin);
        let keys: Vec<_> = skin
            .script
            .take_edits()
            .into_iter()
            .map(|e| e.key)
            .collect();
        assert_eq!(keys, [Key::from(near)]);
        let told = format!("vars.{far}: a table more than 32 levels deep is not kept");
        assert_eq!(skin.script.take_notices(), [told]);
    }
}

#[test]
fn what_became_smaller_makes_room_for_the_others() {
    let skin = skin(
        "{}",
        "local large = string.rep('x', 200000)
        if step == 1 then for i = 1, 5 do vars['k' .. i] = large end end
        if step == 2 then
            for i = 1, 5 do vars['k' .. i] = nil vars['j' .. i] = large end
        end",
    );
    step(&skin);
    assert_eq!(skin.script.take_edits().len(), 5);
    step(&skin);
    assert!(skin.script.take_notices().is_empty());
    assert_eq!(skin.script.take_edits().len(), 10);
}

#[test]
fn variables_that_are_too_large_together_may_become_smaller() {
    let skin = skin(
        "{}",
        "if step == 1 then vars.a = string.rep('x', 600000) end
        if step == 2 then
            vars.a = string.rep('x', 510000) vars.b = string.rep('x', 510000)
        end",
    );
    step(&skin);
    // Another session had as much to keep.
    let theirs = Some(Literal::Text(vec![b'y'; 600_000]));
    skin.script.take_over([(Key::from("b"), theirs)].into());
    skin.script.take_edits();
    step(&skin);
    assert_eq!(skin.script.take_edits().len(), 2);
    assert!(skin.script.take_notices().is_empty());
}

/// How many entries each kept change has, itself one.
fn counts(skin: &Skin) -> Vec<(String, usize)> {
    let count = |e: Edit| (e.key.to_string(), e.value.map_or(0, |v| 1 + v.entries()));
    skin.script.take_edits().into_iter().map(count).collect()
}

#[test]
fn all_variables_together_have_so_many_entries() {
    // `size` and `marks` are four.
    let skin = skin(
        "{}",
        "if step == 1 then vars.a = table.create(9991, 1) vars.b = { {}, { x = 1 } } vars.c = 1 end
        if step == 2 then vars.b = {} vars.c = 1 end
        if step == 3 then vars.d = 1 end
        if step == 4 then vars.a = { 1 } vars.d = table.create(5000, { 1 }) end
        if step == 5 then vars.d = table.create(4000, { 1 }) end",
    );
    let told = |key: &str| {
        format!("vars.{key} is not kept: all of them would be over {VARS_ENTRIES} entries")
    };
    // Those that take the fewest bytes come first.
    step(&skin);
    assert_eq!(counts(&skin), [("b".into(), 4), ("c".into(), 1)]);
    assert_eq!(skin.script.take_notices(), [told("a")]);
    step(&skin);
    assert_eq!(counts(&skin), [("b".into(), 1)]);
    step(&skin);
    assert_eq!(counts(&skin), [("d".into(), 1)]);
    // A table counts wherever it is.
    step(&skin);
    assert_eq!(counts(&skin), [("a".into(), 2)]);
    assert_eq!(
        skin.script.take_notices(),
        ["vars.d is not kept: it is too large"]
    );
    step(&skin);
    assert_eq!(counts(&skin), [("d".into(), 8001)]);
    assert!(skin.script.take_notices().is_empty());
}

#[test]
fn what_fits_together_is_kept_together() {
    // All of the entries are taken before and after, or all but one.
    let skin = skin(
        "{}",
        "if step == 1 then vars.a = table.create(9994, 1) vars.b = string.rep('x', 50000) end
        if step == 2 then
            vars.a, vars.b = vars.b, vars.a
            -- What is refused takes no room.
            vars.size = string.rep('x', 1000000)
        end
        if step == 3 then vars.a = nil vars.c = { 1, 2 } vars.b = { 1 } end
        if step == 4 then vars.b = table.create(9991, 1) end
        if step == 5 then vars.a = 1 vars.c = string.rep('x', 200) vars.f = tostring end",
    );
    let next = || {
        step(&skin);
        counts(&skin)
    };
    assert_eq!(next(), [("a".into(), 9995), ("b".into(), 1)]);
    assert_eq!(next(), [("a".into(), 1), ("b".into(), 9995)]);
    next();
    assert_eq!(next(), [("b".into(), 9992)]);
    assert_eq!(next(), [("a".into(), 1), ("c".into(), 1)]);
    let told = [
        "vars.size must be a number",
        "vars.f: a function is not kept",
    ];
    assert_eq!(skin.script.take_notices(), told);
}

#[test]
fn a_variable_that_came_and_went_leaves_no_edit() {
    let skin = skin(
        "{ old = 1 }",
        "if step == 1 then vars.new = 1 vars.size = 6 vars.old = nil end
        if step == 2 then vars.new = nil vars.size = nil vars.old = 2 end
        if step == 3 then vars.old = nil vars.kept = 1 end
        if step == 4 then vars.kept = nil end
        if step == 5 then vars.again = 1 end
        if step == 6 or step == 8 then vars.again = nil end
        if step == 7 then vars.again = 2 end",
    );
    for _ in 0..2 {
        step(&skin);
    }
    assert_eq!(edits(&skin), "old=2@2");
    step(&skin);
    assert_eq!(edits(&skin), "kept=1@3 old=nil@3");
    step(&skin);
    assert_eq!(edits(&skin), "kept=nil@4");
    step(&skin);
    assert_eq!(edits(&skin), "again=1@5");
    // Others know this one, however often it came and went since.
    for _ in 0..3 {
        step(&skin);
    }
    assert_eq!(edits(&skin), "again=nil@8");
}

#[test]
fn the_last_entry_that_fits_is_kept() {
    for (entries, is_kept) in [(9995, true), (9996, false)] {
        let skin = skin(
            "{}",
            &format!("if step == 1 then vars.a = table.create({entries}, 1) end"),
        );
        step(&skin);
        assert_eq!(!counts(&skin).is_empty(), is_kept, "{entries}");
    }
}

#[test]
fn too_many_entries_may_become_fewer() {
    let skin = skin(
        "{}",
        "if step == 1 then vars.a = table.create(6000, 1) end
        if step == 2 then table.remove(vars.a) end
        if step == 3 then table.insert(vars.a, 1) end",
    );
    step(&skin);
    let theirs = data(&format!("{{{}}}", "1,".repeat(6000)));
    let theirs = [(Key::from("b"), Some(theirs))];
    skin.script.take_edits();
    skin.script.take_over(theirs.into());
    step(&skin);
    assert_eq!(counts(&skin), [("a".into(), 6000)]);
    assert!(skin.script.take_notices().is_empty());
    step(&skin);
    assert!(counts(&skin).is_empty());
    assert_eq!(skin.script.take_notices().len(), 1);
}

#[test]
fn what_is_read_of_too_much_does_not_depend_on_chance() {
    let skin = skin(
        "{}",
        "if step == 1 then
            local much = table.create(9000, 1)
            for i = 1, 40 do vars['k' .. i] = { much, much } end
            vars.few = { 1 }
            vars.zero = 0
        end",
    );
    step(&skin);
    let kept = [("few".into(), 2), ("zero".into(), 1)];
    assert_eq!(counts(&skin), kept);
    let told = skin.script.take_notices();
    let late = |n: &&String| n.ends_with("too much changed at once");
    // More of them on a computer that is too slow for the first three.
    assert_eq!(told.len(), 40);
    assert!(told.iter().filter(late).count() >= 37, "{told:?}");
}

#[test]
fn a_variable_from_the_file_that_is_over_the_limit_may_become_smaller() {
    // The bar writes such a character with four.
    let list = format!("{{ list = {{ '{}', 1, 2 }} }}", "\u{1}".repeat(300_000));
    let skin = skin(
        &list,
        "if step == 1 then table.remove(vars.list) end
        if step == 2 then table.insert(vars.list, 23) end",
    );
    step(&skin);
    assert_eq!(skin.script.take_edits().len(), 1);
    assert!(skin.script.take_notices().is_empty());
    step(&skin);
    assert!(skin.script.take_edits().is_empty());
    assert_eq!(
        skin.script.take_notices(),
        ["vars.list is not kept: it is too large"]
    );
}

#[test]
fn a_value_that_is_not_kept_gives_way_to_the_last_one() {
    let skin = skin(
        "{ a = 1 }",
        "if step == 2 then vars.a = string.rep('x', 1100000) end",
    );
    step(&skin);
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    // Another session had the same value all the time.
    let same = Some(Literal::Number(1.0));
    skin.script.take_over([(Key::from("a"), same)].into());
    assert_eq!(step(&skin), "a=1 marks=#2 size=5");
    assert_eq!(edits(&skin), "");
}

#[test]
fn all_variables_together_have_a_size() {
    let skin = skin(
        "{}",
        "if step == 1 then vars.a = string.rep('x', 700000) end
        if step == 2 then vars.b = string.rep('x', 700000) vars.c = 1 end
        if step == 3 then vars.a = nil end
        if step == 5 then vars.a = 1 vars.d = string.rep('x', 2000000) end
        if step == 6 then
            local t = { 'x' }
            for i = 1, 30 do t = { t, t } end
            vars.e = t
        end",
    );
    let keys = |skin: &Skin| -> Vec<String> {
        let all = skin.script.take_edits().into_iter();
        all.map(|e| e.key.to_string()).collect()
    };
    let run = |skin: &Skin| {
        skin.frame_on(&[(Surface::Under, 9, 1)], None);
        assert_eq!(skin.error(), "");
        keys(skin)
    };
    assert_eq!(run(&skin), ["a"]);
    assert_eq!(run(&skin), ["c"]);
    let told = format!("vars.b is not kept: all of them would be over {VARS_SIZE} bytes");
    assert_eq!(skin.script.take_notices(), [told]);
    // It is not kept by itself when there is room again.
    assert_eq!(run(&skin), ["a"]);
    assert!(run(&skin).is_empty());
    assert_eq!(run(&skin), ["a"]);
    // One table shared over and over would never end.
    assert!(run(&skin).is_empty());
    let told = ["d", "e"].map(|k| format!("vars.{k} is not kept: it is too large"));
    assert_eq!(skin.script.take_notices(), told);
}

#[test]
fn others_changes_come_in_beside_the_own() {
    let skin = skin(
        "{ a = 1, b = 1, c = 1 }",
        "if step == 2 then vars.a = 'own' end",
    );
    step(&skin);
    step(&skin);
    let changes = |all: &[(&str, Option<&str>)]| {
        let all = all.iter().map(|(k, v)| (Key::from(*k), v.map(data)));
        skin.script.take_over(all.collect());
    };
    changes(&[
        ("a", Some("2")),
        ("b", Some("{ 2 }")),
        ("c", None),
        ("size", Some("9")),
        ("title", Some("1")),
    ]);
    assert_eq!(step(&skin), "a=own b=#1 marks=#2 size=9");
    assert_eq!(edits(&skin), "a=\"own\"@2");
    assert_eq!(skin.script.take_notices(), ["vars.title must be a string"]);
    // Taken once, the own change is no longer newer.
    changes(&[("a", Some("3")), ("size", None)]);
    assert_eq!(step(&skin), "a=3 b=#1 marks=#2 size=5");
    assert_eq!(edits(&skin), "");
}

#[test]
fn a_change_from_outside_builds_the_surfaces_again() {
    let vars = Vars::default();
    let skin = Skin::with_vars(
        "surfaces.under = function() return text { value = vars.a or '-' } end",
        vars,
    );
    step(&skin);
    let take = |n| {
        let change = [(Key::from("a"), Some(Literal::Number(n)))];
        skin.script.take_over(change.into());
        let before = skin.script.counts().calls;
        (step(&skin), skin.script.counts().calls - before)
    };
    assert_eq!(take(3.0), ("3".to_owned(), 1));
    assert_eq!(take(3.0), ("3".to_owned(), 0));
}

#[test]
fn the_table_itself_stays() {
    let skin = skin(
        "{ a = 1 }",
        "if step == 1 then vars = { a = 2 } end
        if step == 2 then assert(vars.a == 1) table.freeze(vars) end",
    );
    step(&skin);
    let told = "vars cannot be replaced, only its keys";
    assert_eq!(skin.script.take_notices(), [told]);
    step(&skin);
    skin.script
        .take_over([(Key::from("a"), Some(Literal::Number(4.0)))].into());
    assert_eq!(step(&skin), "a=4 marks=#2 size=5");
}

#[test]
fn a_file_of_the_skin_and_a_click_change_them_too() {
    let skin = Skin::with_vars(
        "vars.loaded = true
        click = function() vars.clicks = (vars.clicks or 0) + 1 end
        surfaces.under = click",
        Vars::default(),
    );
    let click = skin.script.surface("under").unwrap();
    skin.frame_on(&[], None);
    assert_eq!(edits(&skin), "loaded=true@1");
    for _ in 0..2 {
        let entry = gamebar_core::lua::Entry::Click;
        skin.script.enter(entry, |_| click.call::<()>(())).unwrap();
    }
    assert_eq!(edits(&skin), "clicks=2@1");
}
