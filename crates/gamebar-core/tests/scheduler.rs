//! When a skin's functions run, and when they do not.

mod common;

use common::{Skin, values};
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{Change, ErrorKind, Frame, Surface};
use gamebar_core::metrics::catalogue::Source;
use gamebar_core::metrics::registry::Registry;
use gamebar_core::metrics::value::Item;
use gamebar_core::metrics::value::MetricValue::{self, Count, Enum, Items, Percent};
use gamebar_core::text::JoinedEmoji;

/// A skin that says how often its function under the prompt ran, and the value of `body` in it.
fn counting(body: &str) -> Skin {
    Skin::new(&format!(
        "local runs = 0
        surfaces.under = function(s) runs += 1 local v = {body}
            return grid {{ text {{ value = runs .. ' ' .. tostring(v) }} }} end"
    ))
}

fn shown(skin: &Skin) -> String {
    let outline = skin.outline();
    outline.split('"').nth(1).unwrap_or_default().to_owned()
}

#[test]
fn a_value_reaches_its_element_without_a_script() {
    let skin = Skin::showing(
        "grid { text { value = metrics.context.used }, text { value = metrics.project.folder } }",
    );
    let folder = |name: &str| ("project.folder", MetricValue::text(name));
    skin.refresh(&[("context.used", Percent(1.0)), folder("a")]);
    skin.refresh(&[("context.used", Percent(1.0)), folder("a")]);
    let before = skin.script.counts();
    // A percentage has one width whatever it is.
    let change = skin.refresh(&[("context.used", Percent(42.0)), folder("a")]);
    assert_eq!(change, Change::Look);
    assert_eq!(skin.outline(), "grid\n  text \"42%\"\n  text \"a\"\n");
    let change = skin.refresh(&[("context.used", Percent(42.0)), folder("abc")]);
    assert_eq!(change, Change::Size);
    assert_eq!(skin.script.measured(Surface::Under).unwrap().ch_width, 4);
    let after = skin.script.counts();
    assert_eq!((after.calls, after.walks), (before.calls, before.walks));
}

#[test]
fn a_surface_is_told_its_size_and_the_glyphs() {
    let skin = Skin::new(
        "surfaces.under = function(s)
            local names = {}
            for name in pairs(s) do names[#names + 1] = name end
            table.sort(names)
            return text { value = `{table.concat(names, ' ')} {s.ch_width}x{s.ch_height} {s.glyphs.braille} {s.glyphs.octant}` }
        end",
    );
    skin.frame(None);
    assert_eq!(shown(&skin), "ch_height ch_width glyphs 80x5 true nil");
}

#[test]
fn a_surface_is_built_again_only_for_a_reason() {
    let skin = counting("s.ch_width");
    for _ in 0..3 {
        skin.refresh(&[("context.used", Percent(1.0))]);
    }
    assert_eq!(shown(&skin), "1 80");
    skin.frame_on(&[(Surface::Under, 81, 5)], None);
    assert_eq!(shown(&skin), "2 81");
    skin.frame_on(&[], None);
    assert_eq!(skin.outline(), "");
    skin.frame_on(&[(Surface::Under, 81, 5)], None);
    assert_eq!(shown(&skin), "3 81");
}

#[test]
fn a_metric_that_came_or_went_must_stay_so_for_a_refresh() {
    let skin = counting("metrics.git.pr.value");
    let open = &[("git.pr", Enum("open".into()))][..];
    skin.refresh(&[]);
    assert_eq!(shown(&skin), "1 nil");
    // A flicker.
    skin.refresh(open);
    skin.refresh(&[]);
    skin.refresh(open);
    // Frames between refreshes confirm nothing.
    skin.frame(None);
    skin.frame(None);
    assert_eq!(shown(&skin), "1 nil");
    skin.refresh(open);
    assert_eq!(shown(&skin), "2 open");
    skin.refresh(&[]);
    assert_eq!(shown(&skin), "2 open");
    skin.refresh(&[]);
    assert_eq!(shown(&skin), "3 nil");
}

#[test]
fn a_shown_metric_that_came_builds_its_surface_too() {
    let skin = Skin::new(
        "local runs = 0
        surfaces.under = function() runs += 1
            return grid { text { value = tostring(runs) }, text { value = metrics.context.used } } end",
    );
    skin.refresh(&[]);
    let used = &[("context.used", Percent(1.0))][..];
    skin.refresh(used);
    assert_eq!(shown(&skin), "1");
    skin.refresh(used);
    assert_eq!(shown(&skin), "2");
}

#[test]
fn a_decision_on_a_value_is_made_again_when_it_can_differ() {
    let item = |key: &str| Item {
        key: key.into(),
        fields: vec![("title", MetricValue::text(key))],
    };
    type Read = (
        &'static str,
        &'static str,
        MetricValue,
        MetricValue,
        &'static str,
    );
    let cases: [Read; 5] = [
        (
            "model.effort",
            "x",
            Enum("low".into()),
            Enum("high".into()),
            "2 high",
        ),
        (
            "model.name",
            "x",
            MetricValue::text("a"),
            MetricValue::text("b"),
            "2 b",
        ),
        ("context.used", "x", Percent(1.0), Percent(99.0), "1 1"),
        (
            "agents.list",
            "#x",
            Items(vec![item("a")]),
            Items(vec![item("b")]),
            "1 1",
        ),
        (
            "agents.list",
            "x[2].title",
            Items(vec![item("a"), item("b")]),
            Items(vec![item("c"), item("d"), item("e")]),
            "2 d",
        ),
    ];
    for (key, read, from, to, want) in cases {
        let skin = counting(&format!(
            "(function(x) return {read} end)(metrics.{key}.value)"
        ));
        skin.refresh(&[(key, from.clone())]);
        skin.refresh(&[(key, from)]);
        skin.refresh(&[(key, to)]);
        assert_eq!(shown(&skin), want, "{key}");
    }
}

#[test]
fn a_script_can_ask_for_its_surfaces() {
    let both = &[(Surface::Under, 80, 5), (Surface::Above, 80, 5)][..];
    let skin = Skin::new(
        "local n = { under = 0, above = 0 }
        for name in pairs(n) do
            surfaces[name] = function() n[name] += 1 return text { value = tostring(n[name]) } end
        end
        animate(function() wait(1) refresh('above') wait(1) refresh() wait(1) refresh('sideways') end)",
    );
    let runs =
        || [Surface::Under, Surface::Above].map(|s| skin.script.outline(s).unwrap_or_default());
    let is = |under: &str, above: &str| [under, above].map(|n| format!("text \"{n}\"\n"));
    skin.frame_on(both, None);
    assert_eq!(runs(), is("1", "1"));
    skin.frame_on(both, None);
    skin.frame_on(both, None);
    assert_eq!(runs(), is("1", "2"));
    skin.frame_on(both, None);
    assert_eq!(runs(), is("2", "3"));
    let error = skin.script.error(Surface::Under).unwrap().message;
    assert_eq!(error, "skin.luau:5: there is no surface \"sideways\"");
}

#[test]
fn a_surface_leaves_the_others_alone() {
    let skin = Skin::new(
        "surfaces.under = function()
            local t = text { value = '0' }
            animate(function() for i = 1, 9 do t.value = tostring(i) wait(1) end end)
            return t
        end
        surfaces.above = function() return text { value = metrics.git.pr.value or 'none' } end",
    );
    let both = &[(Surface::Under, 80, 5), (Surface::Above, 80, 5)][..];
    let pr = |state: &str| values(&[("git.pr", Enum(state.into()))]);
    for state in ["open", "open", "merged"] {
        skin.frame_on(both, pr(state));
    }
    assert_eq!(
        skin.script.outline(Surface::Above).unwrap(),
        "text \"merged\"\n"
    );
    // Its element is the one that the coroutine still counts in.
    assert_eq!(shown(&skin), "3");
    // An element of both is refused by the second, and the first draws on.
    let skin = Skin::new(
        "local t = text { value = 'x' }
        surfaces.under = function() return t end
        surfaces.above = function() return grid { t } end",
    );
    skin.frame_on(both, None);
    assert_eq!(shown(&skin), "x");
    let error = skin.script.error(Surface::Above).unwrap().message;
    assert_eq!(
        error,
        "above: grid[1] text: the same element is placed twice"
    );
}

#[test]
fn a_function_that_returns_nothing_leaves_its_surface() {
    let skin = Skin::new("surfaces.under = function() end");
    skin.frame(None);
    assert_eq!(
        (skin.outline(), skin.error()),
        (String::new(), String::new())
    );
    let skin = Skin::new("");
    skin.frame(None);
    assert_eq!(
        (skin.outline(), skin.error()),
        (String::new(), String::new())
    );
}

#[test]
fn the_trees_are_compared_once_and_only_after_a_script() {
    let skin = Skin::new(
        "local t = grid {}
        for i = 1, 50 do
            t[i] = text { value = '' }
            animate(function() for n = 1, 2 do t[i].value = tostring(n) wait(1) end end)
        end
        surfaces.under = function() return t end",
    );
    skin.frame(None);
    skin.frame(None);
    let before = skin.script.counts();
    skin.frame(None);
    let after = skin.script.counts();
    assert_eq!(
        (after.calls - before.calls, after.walks - before.walks),
        (50, 1)
    );
    for _ in 0..3 {
        assert_eq!(skin.refresh(&[]), Change::None);
    }
    assert_eq!(skin.script.counts(), after);
}

#[test]
fn a_coroutine_sleeps_as_long_as_it_says() {
    let skin = Skin::new(
        "local t = text { value = '' }
        surfaces.under = function() return t end
        animate(function() for i = 1, 3 do t.value ..= i wait(2.5) end end)",
    );
    let mut seen = Vec::new();
    for _ in 0..8 {
        skin.frame(None);
        seen.push(shown(&skin).len());
    }
    // At 1 s, 3.5 s and 6 s, drawn at the first frame from then on.
    assert_eq!(seen, [1, 1, 1, 2, 2, 3, 3, 3]);
    let skin = Skin::new("animate(function() wait(5) end)");
    skin.frame(None);
    assert_eq!(skin.script.next_wake(), Some(6.0));
    for bad in [
        "wait()",
        "wait(-1)",
        "wait(0 / 0)",
        "wait(math.huge)",
        "wait('1')",
        "animate(1)",
    ] {
        let skin = Skin::new(&format!("animate(function() {bad} end)"));
        skin.frame(None);
        assert!(
            skin.error().starts_with("skin.luau:1: "),
            "{bad}: {}",
            skin.error()
        );
        assert_eq!(skin.script.next_wake(), None);
    }
}

#[test]
fn a_coroutine_that_sleeps_too_late_is_stopped() {
    // A library function asks nothing while it runs: `wait` is where this one is stopped.
    let skin = Skin::new(
        "local t = text { value = '0' }
        surfaces.under = function() return t end
        animate(function()
            for n = 1, 9 do
                t.value = tostring(n)
                local _ = string.find(string.rep('a', 20000), '.-.-b')
                wait(1)
            end
        end)",
    );
    for _ in 0..3 {
        skin.frame(None);
        assert_eq!(shown(&skin), "1");
        let error = skin.script.error(Surface::Under).unwrap();
        assert_eq!(error.kind, ErrorKind::Budget);
        assert_eq!(skin.script.next_wake(), None);
    }
}

#[test]
fn a_coroutine_that_fails_stops_alone() {
    let skin = Skin::new(
        "local t = text { value = '' }
        surfaces.under = function() return t end
        animate(function() error('broken') end)
        animate(function() while true do end end)
        animate(function() for i = 1, 9 do t.value = tostring(i) wait(1) end end)",
    );
    for _ in 0..3 {
        skin.frame(None);
    }
    assert_eq!(shown(&skin), "3");
    assert!(skin.error().starts_with("skin.luau:"));
}

#[test]
fn there_is_a_limit_to_the_coroutines() {
    let start = |count| {
        let skin = Skin::new(&format!(
            "surfaces.under = function()
                for _ = 1, {count} do animate(function() wait(1) end) end
                return text {{ value = 'x' }}
            end"
        ));
        skin.frame(None);
        skin
    };
    assert_eq!(start(256).error(), "");
    let skin = start(300);
    assert!(
        skin.error().contains("already 256 animations"),
        "{}",
        skin.error()
    );
    // Those that end make room.
    let skin = Skin::new(
        "surfaces.under = function() refresh()
            for _ = 1, 200 do animate(function() end) end
            return text {} end",
    );
    for _ in 0..3 {
        skin.frame(None);
        assert_eq!(skin.error(), "");
    }
}

#[test]
fn the_scripts_of_a_frame_share_its_time() {
    let skin = Skin::new(
        "local t = text { value = metrics.activity.errors }
        surfaces.under = function() return t end
        for _ = 1, 50 do
            animate(function() while true do for _ = 1, 200000 do end wait(1) end end)
        end",
    );
    let mut error = None;
    for n in 0..20 {
        skin.refresh(&[("activity.errors", Count(n.into()))]);
        assert_eq!(shown(&skin), n.to_string());
        error = error.or(skin.script.error(Surface::Under));
    }
    assert_eq!(error.expect("too much for a frame").kind, ErrorKind::Budget);
}

#[test]
fn a_coroutine_that_had_no_time_goes_on_in_the_next_frame() {
    let skin = Skin::new(
        "local t = text { value = '0' }
        surfaces.under = function()
            animate(function() t.value = '1' end)
            return t
        end
        surfaces.above = function() while true do end end
        surfaces.pane = surfaces.above",
    );
    let all = [Surface::Under, Surface::Above, Surface::Pane].map(|s| (s, 9, 1));
    skin.frame_on(&all, None);
    assert_eq!(skin.error(), "ran past the frame's 30 ms");
    assert_eq!(shown(&skin), "0");
    skin.script.take_change(Surface::Under);
    skin.frame_on(&all, None);
    assert_eq!(skin.error(), "");
    assert_eq!(shown(&skin), "1");
}

#[test]
fn a_skin_demands_what_it_uses() {
    let skin = Skin::new(
        "metrics.git.branch.every = 60
        metrics.git.changed.every = 1
        surfaces.under = function(s)
            if s.ch_width < 50 then return text {} end
            return grid { text { value = metrics.git.branch }, text { value = tostring(metrics.git.pr.value) } }
        end
        animate(function() local _ = metrics.system.clock.value end)",
    );
    let mut registry = Registry::new();
    let mut every = |width, key: &str| {
        skin.frame_on(&[(Surface::Under, width, 5)], None);
        skin.script.demand(&mut registry);
        registry.every(key)
    };
    assert_eq!(every(80, "git.branch"), Some(60.0));
    assert_eq!(every(80, "git.pr"), Some(60.0));
    assert_eq!(every(80, "system.clock"), Some(1.0));
    // Asked for more often than it may be, but shown nowhere.
    assert_eq!(every(80, "git.changed"), None);
    assert_eq!(every(40, "git.branch"), None);
    assert_eq!(every(40, "git.pr"), None);
    assert_eq!(registry.wants(Source::Clock), Some(1.0));
    let _ = Skin::new("metrics.git.changed.every = 1 assert(metrics.git.changed.every == 4)");
}

#[test]
fn a_metric_that_is_shown_no_more_is_let_go() {
    let skin = Skin::new(
        "local t = text { value = metrics.system.cpu }
        surfaces.under = function() return t end
        animate(function() wait(1) metrics.system.cpu.every = 7 wait(1) t.value = 'x' end)",
    );
    let mut registry = Registry::default();
    let mut every = || {
        skin.frame(None);
        skin.script.demand(&mut registry);
        registry.every("system.cpu")
    };
    let first = every();
    let second = every();
    assert!(first.is_some() && second.is_some() && first != second);
    assert_eq!(every(), None);
}

#[test]
fn nothing_is_missed_by_a_bar_that_sleeps_until_the_next_wake() {
    let skin = Skin::new(
        "local n, t = 0, text { value = '' }
        surfaces.under = function()
            n += 1
            if n == 1 then refresh('under') end
            t.value = 'built ' .. n
            return t
        end
        animate(function() for i = 1, 3 do wait(0.7) t.value = 'moved ' .. i end end)",
    );
    let mut seen = Vec::new();
    let mut now = 1.0;
    loop {
        skin.script.frame(&Frame {
            now,
            values: None,
            surfaces: &[(Surface::Under, 20, 1)],
            glyphs: GlyphSets::default(),
            joined: JoinedEmoji::default(),
        });
        seen.push(skin.drawn(20, 1).trim_end().to_owned());
        let Some(at) = skin.script.next_wake() else {
            break;
        };
        now = at.max(now + 0.001);
        assert!(seen.len() < 20, "{seen:?}");
    }
    assert_eq!(
        seen,
        ["built 1", "built 2", "moved 1", "moved 2", "moved 3"]
    );
}
