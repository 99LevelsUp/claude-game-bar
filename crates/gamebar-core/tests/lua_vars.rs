//! `vars`: what a script reads there, what is found of its changes, and what comes back.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::Skin;
use gamebar_core::lua::{
    Entry, Key, Literal, Over, Param, ParamKind, Stored, Surface, VARS_ENTRIES, VARS_SIZE, Vars,
    parse,
};

fn data(text: &str) -> Literal {
    parse(text.as_bytes(), 40, usize::MAX).unwrap()
}

fn vars(text: &str) -> Arc<Stored> {
    match data(text) {
        Literal::Table(vars) => Arc::new(vars),
        other => panic!("{other:?}"),
    }
}

fn param(name: &str, kind: ParamKind, default: Option<&str>) -> Param {
    Param {
        name: name.into(),
        kind,
        default: default.map(data),
    }
}

/// A skin with the parameters `size`, `title` and `marks`, whose file holds `stored`, and whose
/// function runs `code` in each frame.
fn skin(stored: &str, code: &str) -> Skin {
    let vars = Vars {
        params: vec![
            param("size", ParamKind::Number, Some("5")),
            param("title", ParamKind::Text, None),
            param("marks", ParamKind::Table, Some("{ 1, 2 }")),
        ],
        stored: vars(stored),
        ..Vars::default()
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

/// What is changed against the file, as it would be written.
fn changes(skin: &Skin) -> String {
    let write = |(key, value): (Key, Option<Literal>)| {
        let value = value.map_or("nil".into(), |v| v.write());
        format!("{key}={value}")
    };
    let all = skin.script.read_vars().1.into_iter().map(write);
    all.collect::<Vec<_>>().join(" ")
}

/// The keys of what is changed.
fn changed(skin: &Skin) -> Vec<String> {
    let keys = skin.script.read_vars().1.into_keys();
    keys.map(|key| key.to_string()).collect()
}

/// The file has `text` now.
fn take(skin: &Skin, text: &str) {
    skin.script.take_vars(vars(text), &Default::default());
}

fn notices(skin: &Skin) -> Vec<String> {
    skin.script.take_notices()
}

#[test]
fn a_stored_value_comes_before_the_default() {
    let new = skin("{}", "");
    assert_eq!(step(&new), "marks=#2 size=5");
    let old = skin("{ size = 7, title = 'x', [3] = true }", "");
    assert_eq!(step(&old), "3=true marks=#2 size=7 title=x");
    // Reading and defaults change nothing.
    assert_eq!((changes(&new).as_str(), changes(&old).as_str()), ("", ""));
    assert!(notices(&new).is_empty());

    // The wrong type stays in the file until someone changes it.
    let wrong = skin("{ size = 'big' }", "if step == 2 then vars.size = 6 end");
    assert_eq!(step(&wrong), "marks=#2 size=5");
    assert_eq!(changes(&wrong), "");
    let told = "vars.size in the file is not used: it must be a number";
    assert_eq!(notices(&wrong), [told]);
    step(&wrong);
    assert_eq!(changes(&wrong), "size=6");
}

#[test]
fn a_change_is_what_differs_from_the_file() {
    let skin = skin(
        "{ a = 1, b = 1 }",
        "if step == 1 then
            vars.a += 1
            vars.b = 1
            vars.t = { x = { 1 } }
            table.insert(vars.marks, 3)
            vars.came = 1
        end
        if step == 2 then vars.t.x[2] = 'y' vars.came = nil end
        if step == 3 then vars.a = 1 vars.marks = { 1, 2 } end",
    );
    step(&skin);
    assert_eq!(changes(&skin), "a=2 came=1 marks={1, 2, 3} t={x = {1}}");
    // It stays one until the file has it.
    assert_eq!(changes(&skin), "a=2 came=1 marks={1, 2, 3} t={x = {1}}");
    step(&skin);
    assert_eq!(changes(&skin), "a=2 marks={1, 2, 3} t={x = {1, \"y\"}}");
    step(&skin);
    assert_eq!(changes(&skin), "t={x = {1, \"y\"}}");
    take(&skin, "{ a = 1, b = 1, t = { x = { 1, 'y' } } }");
    assert_eq!(changes(&skin), "");
    assert_eq!(step(&skin), "a=1 b=1 marks=#2 size=5 t=#0");
}

#[test]
fn a_removed_parameter_is_gone_until_that_is_saved() {
    let skin = skin(
        "{ size = 7 }",
        "if step == 1 then vars.size = nil vars.marks = nil end",
    );
    step(&skin);
    assert_eq!(changes(&skin), "size=nil");
    // There was nothing to save for `marks`. The file could not be written.
    take(&skin, "{ size = 7 }");
    assert_eq!(step(&skin), "marks=#2");
    assert_eq!(changes(&skin), "size=nil");
    take(&skin, "{}");
    assert_eq!(step(&skin), "marks=#2 size=5");
    assert_eq!(changes(&skin), "");
}

#[test]
fn a_parameter_written_while_its_removal_is_saved_stays() {
    let skin = skin(
        "{ size = 7 }",
        "if step == 1 then vars.size = nil end
        if step == 2 then vars.size = 9 end",
    );
    step(&skin);
    assert_eq!(changes(&skin), "size=nil");
    step(&skin);
    take(&skin, "{}");
    assert_eq!(step(&skin), "marks=#2 size=9");
    assert_eq!(changes(&skin), "size=9");
}

#[test]
fn a_change_made_while_another_is_saved_comes_next() {
    let code = "if step == 1 then vars.x = 1 end if step == 2 then vars.x = 2 end";
    let own = skin("{}", code);
    step(&own);
    assert_eq!(changes(&own), "x=1");
    step(&own);
    take(&own, "{ x = 1 }");
    assert_eq!(changes(&own), "x=2");

    // Also when the next change is that it goes.
    let gone = skin(
        "{}",
        "if step == 1 then vars.x = 1 end if step == 2 then vars.x = nil end",
    );
    step(&gone);
    changes(&gone);
    step(&gone);
    take(&gone, "{ x = 1 }");
    assert_eq!(changes(&gone), "x=nil");

    // Another session was faster.
    let late = skin("{}", code);
    step(&late);
    changes(&late);
    step(&late);
    take(&late, "{ x = 5 }");
    assert_eq!(changes(&late), "");
    assert_eq!(step(&late), "marks=#2 size=5 x=5");
    assert_eq!(late.script.vars_in_trouble(), (vec![], vec!["x".into()]));
}

#[test]
fn others_changes_come_in_beside_the_own() {
    let skin = skin(
        "{ a = 1, b = 1, c = 1, d = 1 }",
        "if step == 1 then vars.a = 'own' vars.d = nil end",
    );
    step(&skin);
    changes(&skin);
    take(&skin, "{ a = 1, b = { 2 }, d = 1, size = 9, title = 1 }");
    assert_eq!(step(&skin), "a=own b=#1 marks=#2 size=9");
    assert_eq!(changes(&skin), "a=\"own\" d=nil");
    let told = "vars.title in the file is not used: it must be a string";
    assert_eq!(notices(&skin), [told]);
    // What both changed is the file's.
    take(&skin, "{ a = 3, b = { 2 }, d = 4 }");
    assert_eq!(changes(&skin), "");
    assert_eq!(step(&skin), "a=3 b=#1 d=4 marks=#2 size=5");
    let lost = ["a", "d"].map(String::from).to_vec();
    assert_eq!(skin.script.vars_in_trouble(), (vec![], lost));
    assert!(notices(&skin).is_empty(), "a lost change is no news");
}

#[test]
fn what_cannot_be_saved_stays_and_holds_up_nothing() {
    let skin = skin(
        "{ old = 1, size = 7 }",
        "if step == 1 then
            vars.f = function() end
            vars.old = function() end
            vars.size = 'big'
            vars.t = { x = { y = 0/0 } }
            vars.key = { [1.5] = 2 }
            vars.loop = { a = {} }
            vars.loop.a.up = vars.loop
            local shared = { 1 }
            vars.twice = { shared, shared }
            local deep = {}
            vars.deep = deep
            for i = 2, 33 do deep.d = {} deep = deep.d end
            vars[1.5] = 1
            vars.good = 1
        end
        assert(type(vars.old) == 'function' and vars.loop.a.up == vars.loop)
        if step == 3 then vars.t.x.y = 1 vars.old = 2 end",
    );
    step(&skin);
    let good = "good=1 twice={{1}, {1}}";
    skin.script.read_vars();
    assert_eq!(changes(&skin), good);
    let mut told = notices(&skin);
    told.sort();
    let key = "a key in it is neither a string nor a whole number between -2^53 and 2^53";
    let expected = [
        "vars.deep is not saved: it is more than 32 levels deep",
        "vars.f is not saved: a function is no data",
        &format!("vars.key is not saved: {key}"),
        "vars.loop is not saved: a table in it holds itself",
        "vars.old is not saved: a function is no data",
        "vars.size is not saved: it must be a number",
        "vars.t is not saved: a number in it is not finite",
        "vars: a key is not saved: a key in it is neither a string nor a whole number between \
         -2^53 and 2^53",
    ];
    assert_eq!(told, expected);
    let refused = ["deep", "f", "key", "loop", "old", "size", "t"];
    assert_eq!(skin.script.vars_in_trouble().0, refused);
    // Said once, and tried again each time.
    step(&skin);
    assert_eq!(changes(&skin), good);
    take(
        &skin,
        "{ old = 1, size = 7, good = 1, twice = { { 1 }, { 1 } } }",
    );
    // `old` is a number from now on, so the skin may no longer insist on its function.
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    assert_eq!(changes(&skin), "old=2 t={x = {y = 1}}");
    assert!(notices(&skin).is_empty());
}

#[test]
fn a_refused_value_takes_back_an_earlier_change_and_gives_way_to_the_file() {
    let skin = skin(
        "{ a = 1 }",
        "if step == 1 then vars.a = 2 end
        if step == 2 then vars.a = string.rep('x', 1100000) end",
    );
    step(&skin);
    assert_eq!(changes(&skin), "a=2");
    step(&skin);
    take(&skin, "{ a = 1 }");
    assert_eq!(changes(&skin), "");
    assert_eq!(notices(&skin), ["vars.a is not saved: it is too large"]);
    take(&skin, "{ a = 3 }");
    assert_eq!(step(&skin), "a=3 marks=#2 size=5");
    assert_eq!(changes(&skin), "");
    assert_eq!(skin.script.vars_in_trouble(), (vec![], vec!["a".into()]));
}

#[test]
fn a_variable_without_room_is_named_and_stays() {
    let skin = skin("{}", "if step == 1 then vars.a = { 1 } vars.b = 'x' end");
    step(&skin);
    changes(&skin);
    let left_out = [
        (Key::from("a"), Over::Entries),
        (Key::from("b"), Over::Bytes),
    ];
    let full = |text| skin.script.take_vars(vars(text), &left_out.clone().into());
    full("{}");
    full("{}");
    let told = [
        format!("vars.a is not saved: all of them would be over {VARS_ENTRIES} entries"),
        format!("vars.b is not saved: all of them would be over {VARS_SIZE} bytes"),
    ];
    assert_eq!(notices(&skin), told);
    assert_eq!(changes(&skin), "a={1} b=\"x\"");
    assert_eq!(skin.script.vars_in_trouble().0, ["a", "b"]);
    take(&skin, "{ a = { 1 }, b = 'x' }");
    assert_eq!(skin.script.vars_in_trouble(), Default::default());
}

#[test]
fn a_table_that_the_script_holds_is_filled_in_place() {
    let skin = skin(
        "{ t = { n = 1, inner = { 1, 2 }, old = true } }",
        "if step == 1 then held = vars.t inner = vars.t.inner end
        assert(held == vars.t and inner == vars.t.inner)
        if step == 2 then assert(held.n == 2 and #inner == 3 and held.old == nil) end",
    );
    step(&skin);
    changes(&skin);
    take(&skin, "{ t = { n = 2, inner = { 1, 2, 3 } } }");
    step(&skin);
    assert_eq!(changes(&skin), "");
}

#[test]
fn a_table_in_several_places_is_replaced() {
    let skin = skin(
        "{ a = { 1 }, b = { 1 }, c = { x = { 1 } }, d = { x = { 1 } }, f = { 1 } }",
        "if step == 1 then table.freeze(vars.f) end
        if step == 2 then vars.b = vars.a vars.d.x = vars.c.x end
        if step == 3 then
            assert(#vars.a == 2 and #vars.b == 1 and #vars.c.x == 2 and #vars.d.x == 1)
            assert(#vars.f == 2)
        end",
    );
    step(&skin);
    changes(&skin);
    // The script made one of two only after it was read.
    step(&skin);
    take(
        &skin,
        "{ a = { 1, 2 }, b = { 1 }, c = { x = { 1, 2 } }, d = { x = { 1 } }, f = { 1, 2 } }",
    );
    assert!(step(&skin).starts_with("a=#2 b=#1 "));
    assert_eq!(changes(&skin), "");
}

#[test]
fn no_code_of_the_script_runs_for_it() {
    let skin = skin(
        "{ t = { 1 } }",
        "if step == 1 then
            local function no() error('it ran') end
            local all = { __index = no, __newindex = no, __iter = no, __len = no, __eq = no }
            setmetatable(vars.t, all)
            vars.u = setmetatable({ x = 1 }, all)
            setmetatable(vars, { __newindex = no, __index = no })
            return text { value = '' }
        end
        if step == 2 then setmetatable(vars, nil) assert(rawlen(vars.t) == 2) vars.t = nil vars.u = nil end",
    );
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    assert_eq!(changes(&skin), "u={x = 1}");
    take(&skin, "{ t = { 1, 2 }, u = { x = 2 }, new = 1 }");
    assert_eq!(step(&skin), "marks=#2 new=1 size=5");
}

#[test]
fn another_table_takes_the_place_of_the_first() {
    let skin = skin(
        "{ a = 1, b = 1, size = 7 }",
        "if step == 1 then old = vars vars = { b = 2 } end
        if step == 2 then old.a = 5 vars = 7 return text { value = '' } end
        if step == 3 then
            assert(vars.b == 2)
            frozen = table.freeze(vars)
            vars = math
        end
        if step == 4 then assert(table.isfrozen(math) and math.b == nil and vars.pi == math.pi) end
        if step == 5 then vars = {} end",
    );
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    assert_eq!(changes(&skin), "a=nil b=2 size=nil");
    take(&skin, "{ b = 2 }");
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    assert_eq!(changes(&skin), "");
    assert_eq!(notices(&skin), ["vars has to be a table"]);
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    take(&skin, "{ b = 3 }");
    skin.frame_on(&[(Surface::Under, 200, 1)], None);
    assert_eq!(skin.error(), "");
    step(&skin);
    assert_eq!(changes(&skin), "b=nil");
}

#[test]
fn a_table_that_is_a_key_too_is_replaced() {
    let skin = skin(
        "{ a = { 1 } }",
        "if step == 1 then key = vars.a vars.cache = { [key] = true } end
        if step == 2 then assert(#key == 1 and #vars.a == 2 and vars.cache[key]) end",
    );
    step(&skin);
    changes(&skin);
    take(&skin, "{ a = { 1, 2 } }");
    step(&skin);
    assert_eq!(skin.error(), "");
}

#[test]
fn a_removal_by_others_wins_over_a_write_meanwhile() {
    // The default is what was stored, so nothing seems to change.
    let skin = skin("{ size = 5 }", "if step == 2 then vars.size = 7 end");
    step(&skin);
    assert_eq!(changes(&skin), "");
    assert_eq!(step(&skin), "marks=#2 size=7");
    take(&skin, "{}");
    assert_eq!(changes(&skin), "");
    assert_eq!(step(&skin), "marks=#2 size=5");
}

#[test]
fn a_table_that_must_not_change_is_replaced() {
    let skin = skin(
        "{ a = 1 }",
        "if step == 1 then vars.t = table.freeze({ 1 }) vars.me = vars end",
    );
    step(&skin);
    changes(&skin);
    take(&skin, "{ a = 1, me = { 7 }, t = { 1, 2 } }");
    assert_eq!(step(&skin), "a=1 marks=#2 me=#1 size=5 t=#2");
    assert_eq!(skin.error(), "");
}

#[test]
fn what_others_changed_comes_into_a_new_table() {
    let skin = skin("{ a = 1 }", "if step == 2 then vars = {} end");
    step(&skin);
    changes(&skin);
    step(&skin);
    take(&skin, "{ a = 1, x = 5 }");
    assert_eq!(changes(&skin), "a=nil");
    assert_eq!(step(&skin), "marks=#2 size=5 x=5");
}

#[test]
fn large_values_do_not_keep_a_small_one_waiting() {
    let skin = skin(
        "{}",
        "if step == 1 then
            local large = string.rep('x', 1048576)
            for i = 1, 30 do vars['a' .. i] = large end
            vars.short = 'x'
            vars.text = string.rep('x', 200)
        end",
    );
    step(&skin);
    let first = changed(&skin);
    assert!(
        first.contains(&"short".into()) && first.len() < 9,
        "{first:?}"
    );
    let is_there = |_| changed(&skin).contains(&"text".into());
    assert!((0..40).any(is_there));
}

/// A skin with the parameter `a`, 1 in the file, that has the table `vars` from its second frame on.
fn skin_with_table(vars_source: &str) -> Skin {
    // Made while the skin loads, for which there is more time than for a frame.
    let source = format!(
        "local new = {vars_source}
        local step = 0
        surfaces.under = function()
            step += 1
            refresh()
            if step == 2 then vars = new new = nil end
            return text {{ value = tostring(vars.a) }}
        end"
    );
    let vars = Vars {
        stored: vars("{ a = 1 }"),
        ..Vars::default()
    };
    let skin = Skin::with_vars(&source, vars);
    assert_eq!(step(&skin), "1");
    changes(&skin);
    step(&skin);
    skin
}

#[test]
fn long_names_do_not_hide_another_one() {
    let skin = skin_with_table(
        "(function()
            local all = { a = 1 }
            for i = 1, 9 do all[string.rep(tostring(i), 900000)] = true end
            for i = 1, 40 do all['k' .. i] = i end
            return all
        end)()",
    );
    assert_eq!(changed(&skin).len(), 49);
}

#[test]
fn a_frozen_table_is_not_copied_to_be_read() {
    // There is no room for it twice.
    let skin = skin_with_table("table.freeze(table.create(1200000, true))");
    changes(&skin);
    take(&skin, "{ a = 1 }");
    assert!(skin.script.next_wake().is_some(), "it is not full");
    assert_eq!(step(&skin), "nil");
}

#[test]
fn a_copy_of_a_frozen_table_has_everything() {
    let skin = skin_with_table("table.freeze({ [false] = 42, f = print, a = 1 })");
    changes(&skin);
    take(&skin, "{ a = 7 }");
    assert_eq!(step(&skin), "7");
    let is_whole = "surfaces.under = function()
        if not done then done = true vars = table.freeze({ [false] = 42 }) end
        return text { value = `{vars[false]} {vars.size}` }
    end";
    let copied = Skin::with_vars(is_whole, self::skin("{}", "").script.vars());
    assert_eq!(step(&copied), "42 nil");
    changes(&copied);
    assert_eq!(step(&copied), "42 5");
}

#[test]
fn a_table_that_comes_back_is_drawn() {
    for is_read in [true, false] {
        let back = Skin::new(
            "surfaces.under = function()
                if not done then done = true vars = 5 end
                return text { value = type(vars) }
            end",
        );
        assert_eq!(step(&back), "number");
        if is_read {
            changes(&back);
        } else {
            take(&back, "{}");
        }
        assert_eq!(step(&back), "table");
    }
}

#[test]
fn a_default_that_comes_back_is_drawn() {
    let source = "surfaces.under = function()
        if not done then done = true vars.size = nil end
        return text { value = tostring(vars.size) }
    end";
    let removes = Skin::with_vars(source, skin("{}", "").script.vars());
    assert_eq!(step(&removes), "nil");
    changes(&removes);
    assert_eq!(step(&removes), "5");
}

#[test]
fn a_table_of_very_many_names_does_not_take_long() {
    let skin = skin("{ a = 1 }", "");
    step(&skin);
    let source = "surfaces.under = function() vars = table.create(1000000, {}) vars.a = 2
        return text { value = '' } end";
    let many = Skin::with_vars(source, skin.script.vars());
    many.frame_on(&[(Surface::Under, 200, 1)], None);
    let start = std::time::Instant::now();
    let changed = changed(&many);
    take(&many, "{ a = 1, b = 1 }");
    let took = start.elapsed();
    assert!(changed.contains(&"a".into()) && changed.len() < 30_000);
    assert!(took.as_secs() < 3, "{took:?}");
}

#[test]
fn the_most_there_can_be_is_read() {
    let skin = skin(
        "{}",
        "if step == 1 then
            vars.a = table.create(9000, 1)
            vars.b = string.rep('x', 1000000)
            local t = { 'x' }
            for i = 1, 30 do t = { t, t } end
            vars.endless = t
            vars.z = 1
        end",
    );
    step(&skin);
    // A computer that is too slow for all of it goes on the next time.
    let is_all = |_| {
        let changed = changed(&skin);
        changed == ["a", "b", "z"] && skin.script.vars_in_trouble().0 == ["endless"]
    };
    assert!((0..20).any(is_all));
}

#[test]
fn of_too_much_every_variable_has_its_turn() {
    let skin = skin(
        "{ k01 = 1, k40 = 1 }",
        "if step == 1 then
            local much = table.create(9000, 1)
            for i = 1, 40 do vars[string.format('k%02d', i)] = much end
            vars.zero = 0
        end",
    );
    step(&skin);
    let first = changed(&skin);
    assert!(
        first.contains(&"zero".into()) && first.len() < 41,
        "{first:?}"
    );
    // Nothing is taken for removed, and no script has to run for the rest.
    let mut all: BTreeSet<_> = first.into_iter().collect();
    for _ in 0..60 {
        let changes = skin.script.read_vars().1;
        assert!(changes.values().all(Option::is_some));
        all.extend(changes.into_keys().map(|key| key.to_string()));
    }
    assert_eq!(all.len(), 41);
}

#[test]
fn a_state_goes_on_with_what_nobody_saved() {
    let skin = skin(
        "{ a = 1, size = 7 }",
        "if step == 1 and vars.a == 1 then vars.a = 2 vars.size = nil vars.new = { 1 } end",
    );
    step(&skin);
    changes(&skin);
    let vars = skin.script.vars();
    let source = "surfaces.under = function() return text { value =
        `{vars.a} {vars.size} {#vars.new}` } end";
    let next = Skin::with_vars(source, vars);
    assert_eq!(step(&next), "2 nil 1");
    assert_eq!(changes(&next), "a=2 new={1} size=nil");
    // The answer to what the state before had sent.
    take(&next, "{ a = 2, new = { 1 } }");
    assert_eq!(changes(&next), "");
    assert_eq!(step(&next), "2 5 1");
}

#[test]
fn a_change_from_outside_builds_the_surfaces_again() {
    let source = "surfaces.under = function() return text { value = vars.a or '-' } end";
    let skin = Skin::with_vars(source, Vars::default());
    step(&skin);
    let calls = |text| {
        take(&skin, text);
        let before = skin.script.counts().calls;
        (step(&skin), skin.script.counts().calls - before)
    };
    assert_eq!(calls("{ a = 3 }"), ("3".to_owned(), 1));
    assert_eq!(calls("{ a = 3 }"), ("3".to_owned(), 0));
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
    assert_eq!(changes(&skin), "loaded=true");
    for _ in 0..2 {
        skin.script
            .enter(Entry::Click, |_| click.call::<()>(()))
            .unwrap();
    }
    assert_eq!(changes(&skin), "clicks=2 loaded=true");
}

#[test]
fn a_name_is_shown_short_and_so_many_notices_are_kept() {
    let skin = skin(
        "{}",
        "if step == 1 then
            vars[string.rep('n', 100000)] = tostring
        end
        if step == 2 then for i = 1, 200 do vars['k' .. i] = tostring end end",
    );
    step(&skin);
    changes(&skin);
    let told = notices(&skin);
    assert!(told[0].starts_with("vars.nnn") && told[0].len() <= 300);
    step(&skin);
    changes(&skin);
    assert_eq!(notices(&skin).len(), 49);
}
