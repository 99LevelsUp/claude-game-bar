//! Elements: plain tables that the bar compares after scripts have run.

mod common;

use common::Skin;
use gamebar_core::lua::{Change, DEPTH, ELEMENTS, Surface, TEXT};
use gamebar_core::metrics::value::MetricValue::{Money, Percent};

/// What the surface shows once a coroutine ran `step` on the tree `t` in a second frame.
fn after(step: &str) -> (Change, Skin) {
    let skin = Skin::new(&format!(
        "local a, b = text {{ value = 'a' }}, text {{ value = 'b' }}
        local t = grid {{ a, b }}
        surfaces.under = function() return t end
        animate(function() wait(1) {step} end)"
    ));
    assert_eq!(skin.frame(None), Change::Size);
    let change = skin.frame(None);
    (change, skin)
}

#[test]
fn an_element_is_an_ordinary_table() {
    let source = "local t = grid { text { value = 'a' }, align = 'end' }
        assert(type(t) == 'table' and #t == 1)
        local names = {}
        for k in pairs(t) do names[#names + 1] = tostring(k) end
        assert(table.concat(names, ' ') == '1 align', table.concat(names, ' '))
        surfaces.under = function() return t end";
    let skin = Skin::new(source);
    skin.frame(None);
    assert_eq!(skin.outline(), "grid\n  text \"a\"\n");
}

#[test]
fn a_write_is_seen_for_what_it_touches() {
    for (step, change, outline) in [
        ("", Change::None, "a b"),
        ("a.color = '#ff0000'", Change::Look, "a b"),
        ("a.on_click = function() end", Change::Look, "a b"),
        ("a.ch_width = 4", Change::Size, "a b"),
        ("a.ch_width = nil", Change::None, "a b"),
        ("a.value = 'c'", Change::Size, "c b"),
        ("a.value = 'c' a.value = 'a'", Change::None, "a b"),
        ("t[2] = text { value = 'c' }", Change::Size, "a c"),
        ("t[2] = nil", Change::Size, "a"),
        (
            "table.insert(t, text { value = 'c' })",
            Change::Size,
            "a b c",
        ),
        (
            "table.insert(t, 1, text { value = 'c' })",
            Change::Size,
            "c a b",
        ),
        (
            "table.move({ text { value = 'c' } }, 1, 1, 2, t)",
            Change::Size,
            "a c",
        ),
        ("t[1], t[2] = b, a", Change::Size, "b a"),
        // Filled in another order than it reads.
        (
            "for i = 100, 60, -10 do t[i] = text { value = tostring(i) } end",
            Change::Size,
            "a b 60 70 80 90 100",
        ),
        (
            "t[5] = text { value = 'e' } t[4] = text { value = 'd' }",
            Change::Size,
            "a b d e",
        ),
    ] {
        let (got, skin) = after(step);
        assert_eq!(got, change, "{step}");
        assert_eq!(skin.error(), "", "{step}");
        let lines = skin.outline();
        let shown: Vec<_> = lines.split('"').skip(1).step_by(2).collect();
        assert_eq!(shown.join(" "), outline, "{step}");
    }
}

#[test]
fn measured_follows_every_change_before_it() {
    let source = "local a = text { value = 'ab' }
        local t = grid { grid { a } }
        local out = {}
        surfaces.under = function() return t end
        animate(function()
            out[1] = t.measured.ch_width
            a.value = 'abcd'
            out[2] = t.measured.ch_width
            a.min_ch_width = 6
            out[3] = a.measured.ch_width
            out[4] = t.measured.ch_width
            local alone = grid { text { value = 'xyz' } }
            out[5] = alone.measured.ch_width
            alone[1].value = 'x'
            out[6] = alone.measured.ch_width
            a.value = table.concat(out, ' ')
        end)";
    let skin = Skin::new(source);
    skin.frame(None);
    assert_eq!(skin.outline(), "grid\n  grid\n    text \"2 4 6 6 3 1\"\n");
    // The write was read by `measured` first, and is a change all the same.
    let (change, _) = after("a.ch_width = 4 local _ = t.measured");
    assert_eq!(change, Change::Size);
}

#[test]
fn measured_is_worked_out_once() {
    let skin = Skin::new(
        "local t = grid { text { value = 'ab' }, text { value = 'c' } }
        surfaces.under = function() return t end
        animate(function() while true do local _ = t.measured, t.measured wait(1) end end)",
    );
    skin.frame(None);
    assert_eq!(skin.script.measured(Surface::Under).unwrap().ch_width, 2);
    let measures = skin.script.counts().measures;
    skin.frame(None);
    skin.frame(None);
    assert_eq!(skin.script.counts().measures, measures);
}

#[test]
fn a_size_is_what_the_properties_say_of_the_content() {
    for (props, natural, min, max, rows) in [
        ("value = 'abcde'", 5, 1, 5, 1),
        ("value = 'abcde', ch_width = 3", 3, 3, 3, 2),
        ("value = 'abcde', max_ch_width = 3", 3, 1, 3, 2),
        ("value = 'abcde', min_ch_width = 8", 8, 8, 8, 1),
        (
            "value = 'abcde', min_ch_width = 4, max_ch_width = 9",
            5,
            4,
            9,
            1,
        ),
        ("value = metrics.context.used", 4, 3, 4, 1),
        ("value = metrics.session.cost", 0, 0, 0, 0),
        ("value = '👩‍🚀'", 2, 1, 2, 1),
    ] {
        let skin = Skin::showing(&format!("text {{ {props} }}"));
        skin.refresh(&[("context.used", Percent(7.0))]);
        let m = skin.script.measured(Surface::Under).unwrap();
        assert_eq!(
            (m.ch_width, m.min_ch_width, m.max_ch_width),
            (natural, min, max),
            "{props}"
        );
        assert_eq!(m.ch_height, rows, "{props}");
    }
}

#[test]
fn measured_cannot_be_written() {
    for step in [
        "a.measured = 1",
        "text { measured = 1 }",
        "rawset(a, 'measured', 1)",
        "setmetatable(a, nil)",
        "setmetatable(a, {})",
        "table.clone(a).measured = 1",
        "getmetatable(a).__index = nil",
        "a.measured.ch_width = 1",
    ] {
        let (_, skin) = after(step);
        assert!(
            skin.error().starts_with("skin.luau:4: "),
            "{step}: {}",
            skin.error()
        );
    }
    let (_, skin) = after("a.value = tostring(getmetatable(a))");
    assert!(skin.outline().contains("\"element\""));
}

#[test]
fn an_element_has_one_place() {
    for (step, message) in [
        (
            "t[3] = a",
            "under: grid[3] text: the same element is placed twice",
        ),
        (
            "t[1] = grid { a } t[3] = a",
            "under: grid[3] text: the same element is placed twice",
        ),
        (
            "local g = grid { t } t[3] = g",
            "under: grid[3] grid[1] grid: the same element is placed twice",
        ),
    ] {
        let (_, skin) = after(step);
        assert_eq!(skin.error(), message, "{step}");
        assert_eq!(skin.outline(), "", "{step}");
    }
    let (_, skin) = after("t[1] = grid { a } t[2] = grid { b }");
    assert_eq!(skin.error(), "");
}

#[test]
fn what_is_wrong_with_an_element_is_said() {
    for (tree, message) in [
        ("7", "a number is not an element"),
        ("{}", "a table is not an element"),
        ("grid { 'x' }", "grid[1] a string is not an element"),
        ("grid { false }", "grid[1] a boolean is not an element"),
        (
            "grid { [1.5] = text {} }",
            "grid: 1.5 is not the position of a child",
        ),
        (
            "grid { [true] = text {} }",
            "grid: a boolean is not a property",
        ),
        ("text { text {} }", "text: it takes no children"),
        (
            "text { colour = 'red' }",
            "text: there is no property \"colour\"",
        ),
        (
            "text { color = 'blurple' }",
            "text: color: \"blurple\" is not a colour",
        ),
        (
            "text { ch_width = 1.5 }",
            "text: ch_width: 1.5 is not a whole number of cells",
        ),
        (
            "text { ch_width = 0 / 0 }",
            "text: ch_width: NaN is not a whole number of cells",
        ),
        (
            "text { align = 'left' }",
            "text: align: \"left\" is not one of start, center, end, stretch",
        ),
        (
            "text { link = 'file:///x' }",
            "text: link: \"file:///x\" is not an https: or http: address",
        ),
        (
            "text { on_click = 1 }",
            "text: on_click: 1 is not a function",
        ),
        (
            "text { value = function() end }",
            "text: value: a function is not text, a number or a metric",
        ),
        ("text { value = metrics.context.used.value }", ""),
    ] {
        let skin = Skin::showing(tree);
        skin.frame(None);
        let want = if message.is_empty() {
            String::new()
        } else {
            format!("under: {message}")
        };
        assert_eq!(skin.error(), want, "{tree}");
    }
    let skin = Skin::showing("text { value = metrics.context.usage }");
    skin.frame(None);
    assert_eq!(
        skin.error(),
        "skin.luau:1: there is no metric context.usage"
    );
}

#[test]
fn a_wrong_element_stays_wrong_until_it_is_mended() {
    let skin = Skin::new(
        "local a = text { value = 'a' }
        local t = grid { a }
        surfaces.under = function() return t end
        animate(function()
            a.color = 'blurple' wait(1) refresh() wait(12) a.color = 'red' refresh()
        end)",
    );
    // It is built again after ten seconds and after twenty.
    for _ in 0..20 {
        skin.frame(None);
        assert!(skin.error().contains("blurple"));
    }
    skin.frame(None);
    assert_eq!(skin.error(), "");
    assert_eq!(skin.outline(), "grid\n  text \"a\"\n");
}

#[test]
fn a_tree_has_a_limit_to_its_depth_and_size() {
    let nested = |depth: usize| {
        // Made while the skin loads: a surface function has less time than a busy machine needs.
        let skin = Skin::new(&format!(
            "local t = text {{ value = 'x' }} for _ = 2, {depth} do t = grid {{ t }} end
            surfaces.under = function() return t end"
        ));
        skin.frame(None);
        skin.error()
    };
    assert_eq!(nested(DEPTH), "");
    assert!(nested(DEPTH + 1).contains("nest deeper"));
    assert!(nested(5000).contains("nest deeper"));
    let wide = |count: usize| {
        let skin = Skin::new(&format!(
            "local t = grid {{}} for i = 2, {count} do t[i - 1] = text {{}} end
            surfaces.under = function() return t end"
        ));
        skin.frame(None);
        skin.error()
    };
    assert_eq!(wide(ELEMENTS), "");
    assert!(wide(ELEMENTS + 1).contains("more than"));
    let long = |bytes: usize| {
        let skin = Skin::showing(&format!(
            "grid {{ text {{ value = string.rep('x', {bytes} - 1) }},
                text {{ spans = {{ {{ value = 'y' }} }} }} }}"
        ));
        skin.refresh(&[]);
        skin.error()
    };
    assert_eq!(long(TEXT), "");
    assert!(long(TEXT + 1).contains("bytes of text"));
}

#[test]
fn comparing_runs_none_of_the_skins_code() {
    let hostile = "setmetatable({}, {
        __index = function() while true do end end, __len = function() while true do end end,
        __iter = function() while true do end end, __eq = function() while true do end end,
        __tostring = function() while true do end end, __metatable = 'x' })";
    for tree in [
        format!("text {{ value = {hostile} }}"),
        format!("grid {{ {hostile} }}"),
        hostile.into(),
    ] {
        let skin = Skin::showing(&tree);
        skin.frame(None);
        assert!(skin.error().starts_with("under: "), "{}", skin.error());
    }
}

#[test]
fn a_new_element_in_the_place_of_a_freed_one_is_new() {
    let skin = Skin::new(
        "local t = grid {}
        surfaces.under = function() return t end
        animate(function() local n = 0 while true do
            n += 1
            t[1] = text { value = tostring(n) }
            for _ = 1, 200 do local _ = text { value = 'garbage' } end
            wait(1)
        end end)",
    );
    for n in 1..200 {
        assert_eq!(skin.frame(None), Change::Size);
        assert_eq!(skin.outline(), format!("grid\n  text \"{n}\"\n"));
        if n % 10 == 0 {
            skin.script.memory();
        }
    }
}

#[test]
fn rebuilds_leave_nothing_behind() {
    let skin = Skin::new(
        "surfaces.under = function()
            local t = grid {}
            for i = 1, 10 do
                local el = text { value = metrics.session.cost }
                el.on_click = function() el.color = 'red' end
                t[i] = el
            end
            refresh()
            return t
        end",
    );
    let after = |rebuilds| {
        for _ in 0..rebuilds {
            skin.refresh(&[("session.cost", Money(1.0))]);
        }
        assert_eq!(skin.error(), "");
        skin.script.memory()
    };
    // The memory goes up and down by a few pages of 16 KiB. One empty table left behind by each
    // rebuild would come to more than twice the limit.
    after(500);
    let before = after(500);
    let grown = after(5000).saturating_sub(before);
    assert!(grown < 100 * 1024, "{grown} bytes");
}
