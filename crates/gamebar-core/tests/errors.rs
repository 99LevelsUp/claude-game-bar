//! What a session shows when its skin fails.

mod common;

use std::rc::Rc;
use std::sync::Arc;

use common::{OneFile, clock, values};
use gamebar_core::cells::Cells;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{
    Change, Entry, Frame, Key, Literal, Param, ParamKind, Skin, Stage, Surface, Vars,
};
use gamebar_core::metrics::registry::Registry;
use gamebar_core::metrics::value::{MetricValue, Values};
use gamebar_core::text::{JoinedEmoji, strip_ansi};

const MINIMAL: &str = "surfaces.under = function() return text { value = 'minimal' } end";
const BOTH: &[(Surface, usize, usize)] = &[(Surface::Under, 40, 3), (Surface::Above, 40, 3)];

fn skin(name: &str, source: &str) -> Skin {
    Skin {
        name: name.into(),
        package: Rc::new(OneFile(source.into())),
        vars: Vars::default(),
    }
}

/// A session, driven a second at a time.
struct Session {
    stage: Stage,
    now: f64,
    surfaces: &'static [(Surface, usize, usize)],
}

impl Session {
    fn of(chosen: Option<Skin>, minimal: &str, hangs: u32) -> Session {
        Session {
            stage: Stage::new(chosen, skin("minimal", minimal), hangs, clock()),
            now: 0.0,
            surfaces: BOTH,
        }
    }

    fn new(source: &str) -> Session {
        Session::of(Some(skin("doom", source)), MINIMAL, 0)
    }

    fn frame(&mut self, values: Option<Rc<Values>>) {
        self.now += 1.0;
        self.stage.frame(&Frame {
            now: self.now,
            values,
            surfaces: self.surfaces,
            glyphs: GlyphSets::default(),
            joined: JoinedEmoji::default(),
        });
        // As the bar does, which has saved nothing yet.
        if let Some(script) = self.stage.chosen() {
            script.read_vars();
        }
    }

    /// The rows of `surface`, without the spaces at their ends and the empty ones at the end.
    fn on(&self, surface: Surface) -> String {
        let mut cells = Cells::new(40, 3);
        self.stage.draw(surface, &mut cells);
        let lines = cells.lines();
        let rows: Vec<_> = lines.iter().map(|l| strip_ansi(l)).collect();
        let rows: Vec<_> = rows.iter().map(|row| row.trim_end()).collect();
        rows.join("\n").trim_end().to_owned()
    }

    fn under(&self) -> String {
        self.on(Surface::Under)
    }

    /// The text under the prompt in one line, and whether the last cell is marked.
    fn shown(&self) -> (String, bool) {
        let all = self.under();
        let text = all.strip_suffix('!').filter(|_| all.ends_with(" !"));
        let words = text.unwrap_or(&all).split_whitespace();
        (words.collect::<Vec<_>>().join(" "), text.is_some())
    }

    /// What the skin changed a variable to.
    fn var(&self, name: &str) -> Option<Literal> {
        let mut changes = self.stage.chosen()?.read_vars().1;
        changes.remove(&Key::from(name))?
    }
}

fn marked(text: &str) -> (String, bool) {
    (text.into(), true)
}

fn clean(text: &str) -> (String, bool) {
    (text.into(), false)
}

#[test]
fn a_surface_that_fails_says_where_and_the_others_draw_on() {
    let mut s = Session::new(
        "surfaces.above = function() return text { value = metrics.context.used } end
        surfaces.under = function()
            error('no ammo')
        end",
    );
    s.frame(values(&[("context.used", MetricValue::Count(1.0))]));
    assert_eq!(s.shown(), marked("skin.luau:3: no ammo"));
    assert_eq!(s.on(Surface::Above), "1");
    s.frame(values(&[("context.used", MetricValue::Count(2.0))]));
    assert_eq!(s.on(Surface::Above), "2");
    assert_eq!(
        s.stage.take_notices(),
        ["doom: skin.luau:3: no ammo"],
        "told once"
    );
}

#[test]
fn an_error_of_another_surface_marks_the_one_under_the_prompt() {
    let mut s = Session::new(
        "surfaces.under = function() return text { value = 'under' } end
        surfaces.above = function() if metrics.context.used.value then error('gone') end return text { value = 'above' } end",
    );
    s.frame(None);
    s.stage.take_change(Surface::Under);
    assert_eq!(s.shown(), clean("under"));
    let used = values(&[("context.used", MetricValue::Count(1.0))]);
    s.frame(used.clone());
    s.frame(used);
    assert_eq!(s.shown(), marked("under"));
    assert_eq!(s.on(Surface::Above), "skin.luau:2: gone");
    assert_ne!(s.stage.take_change(Surface::Under), Change::None);
    s.frame(None);
    assert_eq!(s.stage.take_change(Surface::Under), Change::None);
}

#[test]
fn a_failed_surface_is_tried_again_at_a_trigger_but_not_all_the_time() {
    let mut s = Session::new(
        "local n = 0
        surfaces.above = function() return text { value = 'above' } end
        surfaces.under = function() n += 1 error('try ' .. n) end
        animate(function() for i = 1, 12 do refresh('under') wait(1) end end)",
    );
    let mut tries = Vec::new();
    for _ in 0..40 {
        s.frame(None);
        tries.push(s.shown().0);
    }
    let first = |n: usize| {
        let text = format!("skin.luau:3: try {n}");
        tries.iter().position(|t| *t == text)
    };
    // The trigger that comes too early is not lost, and without another one nothing happens.
    assert_eq!(
        [first(1), first(2), first(3)],
        [Some(0), Some(10), Some(20)]
    );
    assert_eq!(first(4), None);
    assert_eq!(s.stage.next_wake(), None);

    let mut s = Session::new(
        "surfaces.above = function() return text { value = 'above' } end
        surfaces.under = function() refresh('under') error('no') end",
    );
    s.frame(None);
    s.frame(None);
    assert_eq!(s.stage.next_wake(), Some(11.0));
}

#[test]
fn a_surface_that_ran_too_long_is_tried_again_by_itself() {
    let mut s = Session::new(
        "surfaces.under = function()
            if not vars.was_slow then vars.was_slow = true while true do end end
            return text { value = 'fast' }
        end",
    );
    s.frame(None);
    assert_eq!(s.shown(), marked("minimal"));
    let notices = s.stage.take_notices().join("");
    assert!(
        notices.contains("skin.luau:2: ran past its 20 ms"),
        "{notices}"
    );
    while s.now < 10.0 {
        s.frame(None);
        assert_eq!(s.shown(), marked("minimal"));
    }
    s.frame(None);
    assert_eq!(s.shown(), clean("fast"));
}

#[test]
fn a_coroutine_that_fails_stops_and_shows_on_its_surface() {
    let mut s = Session::new(
        "local t = text { value = '0' }
        surfaces.above = function() return text { value = 'above' } end
        surfaces.under = function()
            if metrics.context.used.value then return t end
            animate(function()
                t.value = '1' wait(1)
                t.value = '2' error('tripped')
            end)
            return t
        end",
    );
    s.frame(None);
    assert_eq!(s.shown(), clean("1"));
    for _ in 0..3 {
        s.frame(None);
        // The mark is on the last row that is drawn.
        let row = format!("{:39}!", "skin.luau:7: tripped");
        assert_eq!(s.under(), format!("2\n{row}"));
        assert_eq!(s.on(Surface::Above), "above");
    }
    assert_eq!(s.stage.next_wake(), None);
    // Built again, the surface is as good as new.
    let used = values(&[("context.used", MetricValue::Count(1.0))]);
    s.frame(used.clone());
    s.frame(used);
    assert_eq!(s.shown(), clean("2"));
}

const HUNGRY: &str = "
vars.starts = (vars.starts or 0) + 1
local function show()
    return row { spacing = 1, text { value = tostring(vars.starts) }, text { value = metrics.context.used } }
end
surfaces.under, surfaces.above = show, show
animate(function()
    wait(2)
    vars.lost = true
    string.rep('x', 64 * 1024 * 1024)
end)";

#[test]
fn a_full_memory_starts_the_skin_again_with_its_variables() {
    let mut s = Session::new(HUNGRY);
    s.frame(values(&[("context.used", MetricValue::Count(7.0))]));
    s.frame(None);
    assert_eq!(s.shown(), clean("1 7"));
    s.frame(None);
    assert_eq!(s.shown(), clean("2 7"));
    assert_eq!(s.on(Surface::Above), "2 7");
    assert_eq!(s.stage.take_notices(), ["doom: ran out of memory"]);
    // What it changed before that frame goes on, and what it did as it failed does not.
    assert_eq!(s.var("starts"), Some(Literal::Number(2.0)));
    assert_eq!(s.var("lost"), None);

    // It fills up again two seconds later, and now it waits.
    s.frame(None);
    s.frame(None);
    assert_eq!(s.shown(), marked("2 7 ran out of memory"));
    assert_eq!(s.stage.next_wake(), Some(13.0));
    let mut starts = Vec::new();
    let mut last = s.var("starts");
    while s.now < 40.0 {
        s.frame(None);
        let count = s.var("starts");
        if count != last {
            starts.push(s.now);
            last = count;
        }
    }
    assert_eq!(starts, [13.0, 23.0, 33.0]);
}

#[test]
fn a_memory_that_is_full_between_two_frames_starts_the_skin_again() {
    let mut s = Session::new(
        "vars.starts = (vars.starts or 0) + 1
        surfaces.under = function() return text { value = tostring(vars.starts) } end
        surfaces.above = function() return text { value = string.rep('x', 64 * 1024 * 1024) } end",
    );
    s.surfaces = &[(Surface::Under, 40, 3)];
    s.frame(None);
    assert_eq!(s.shown(), clean("1"));
    let script = s.stage.chosen().unwrap();
    let click = script.surface("above").unwrap();
    script
        .enter(Entry::Click, |_| click.call::<()>(()))
        .unwrap_err();
    assert_eq!(s.stage.next_wake(), Some(f64::NEG_INFINITY));
    s.frame(None);
    assert_eq!(s.shown(), clean("2"));
}

#[test]
fn stored_variables_and_changes_survive_a_full_memory() {
    let mut doom = skin(
        "doom",
        "surfaces.under = function() return text { value = vars.a .. (vars.b or '-') } end
        animate(function() vars.b = 'new' wait(1) string.rep('x', 64 * 1024 * 1024) end)",
    );
    let stored = [(Key::from("a"), Literal::Text(b"old ".to_vec()))];
    doom.vars.stored = Arc::new(stored.into());
    let mut s = Session::of(Some(doom), MINIMAL, 0);
    s.frame(None);
    s.frame(None);
    assert_eq!(s.shown(), clean("old new"));
    assert_eq!(s.var("b"), Some(Literal::Text(b"new".to_vec())));
}

#[test]
fn a_default_is_no_stored_variable_after_a_full_memory() {
    let mut doom = skin(
        "doom",
        "if vars.again then vars.size = nil end
        surfaces.under = function() return text { value = tostring(vars.size) } end
        animate(function() vars.again = true wait(1) string.rep('x', 64 * 1024 * 1024) end)",
    );
    doom.vars.params = vec![Param {
        name: "size".into(),
        kind: ParamKind::Number,
        default: Some(Literal::Number(3.0)),
    }];
    let mut s = Session::of(Some(doom), MINIMAL, 0);
    s.frame(None);
    s.frame(None);
    assert_eq!(s.stage.take_notices(), ["doom: ran out of memory"]);
    s.frame(None);
    let changes = s.stage.chosen().unwrap().read_vars().1;
    let keys: Vec<_> = changes.into_keys().collect();
    assert_eq!(keys, [Key::from("again")], "nothing was removed");
}

#[test]
fn a_skin_that_starts_again_demands_only_what_it_uses_now() {
    let mut s = Session::new(
        "local cpu = not vars.again and metrics.system.cpu.value
        surfaces.under = function() return text { value = 'x' } end
        animate(function() vars.again = true wait(1) string.rep('x', 64 * 1024 * 1024) end)",
    );
    let mut registry = Registry::default();
    s.frame(None);
    s.stage.demand(&mut registry);
    assert!(registry.every("system.cpu").is_some());
    s.frame(None);
    assert_eq!(s.stage.take_notices(), ["doom: ran out of memory"]);
    s.stage.demand(&mut registry);
    assert_eq!(registry.every("system.cpu"), None);
}

/// A skin whose surface fails when it is built the second time, in the third frame.
const FAILS_LATER: &str = "
local n = 0
surfaces.under = function()
    n += 1
    if n == 2 then error('second') end
    return text { value = 'doom' }
end
animate(function() wait(1) refresh('under') wait(10) refresh('under') end)";

#[test]
fn the_minimal_skin_starts_with_the_values_there_are() {
    let minimal = "surfaces.under = function() return text { value = metrics.context.used } end";
    let mut s = Session::of(Some(skin("doom", FAILS_LATER)), minimal, 0);
    s.frame(values(&[("context.used", MetricValue::Count(7.0))]));
    s.frame(None);
    assert_eq!(s.shown(), clean("doom"));
    s.frame(None);
    assert_eq!(s.shown(), marked("7"));
}

#[test]
fn the_demands_of_the_minimal_skin_end_with_it() {
    let minimal = "surfaces.under = function() return text { value = metrics.system.cpu } end";
    let mut s = Session::of(Some(skin("doom", FAILS_LATER)), minimal, 0);
    let mut registry = Registry::default();
    let mut seen = Vec::new();
    while s.now < 13.0 {
        s.frame(None);
        s.stage.demand(&mut registry);
        seen.push(registry.every("system.cpu").is_some());
    }
    assert_eq!(s.shown(), clean("doom"));
    assert!(!seen[1] && seen[2] && !seen[12], "{seen:?}");
}

#[test]
fn the_minimal_skin_draws_while_nothing_of_the_chosen_one_does() {
    let mut s = Session::new(
        "surfaces.under = function()
            local used = metrics.context.used.value
            if not used then error('no context') end
            return text { value = metrics.context.used }
        end",
    );
    let mut registry = Registry::default();
    s.frame(None);
    assert_eq!(s.shown(), marked("minimal"));
    assert_eq!(s.stage.take_notices(), ["doom: skin.luau:3: no context"]);
    s.stage.demand(&mut registry);
    assert!(registry.every("context.used").is_some(), "to try it again");
    s.stage.take_change(Surface::Under);
    let used = values(&[("context.used", MetricValue::Count(5.0))]);
    while s.now < 11.0 {
        s.frame(used.clone());
    }
    assert_eq!(s.shown(), clean("5"));
    assert_eq!(s.stage.take_change(Surface::Under), Change::Size);
}

#[test]
fn only_the_skin_that_draws_demands_metrics() {
    let model = "surfaces.under = function() return text { value = metrics.system.cpu } end";
    let doom = skin(
        "doom",
        "surfaces.under = function() if not metrics.context.used.value then error('no') end return text {} end",
    );
    let mut s = Session::of(Some(doom), model, 0);
    let mut registry = Registry::default();
    s.frame(None);
    s.stage.demand(&mut registry);
    assert!(registry.every("system.cpu").is_some());
    while s.now < 11.0 {
        s.frame(values(&[("context.used", MetricValue::Count(5.0))]));
        s.stage.demand(&mut registry);
    }
    assert_eq!(registry.every("system.cpu"), None);
    assert!(registry.every("context.used").is_some());

    s.stage.choose(None);
    s.frame(None);
    s.stage.demand(&mut registry);
    assert_eq!(registry.every("context.used"), None);
    assert!(registry.every("system.cpu").is_some());
}

#[test]
fn a_skin_that_cannot_load_gives_way_to_the_minimal_one() {
    for source in ["surfaces.under = function(", "error('no level')"] {
        let mut s = Session::new(source);
        s.frame(None);
        assert_eq!(s.shown(), marked("minimal"));
        assert!(s.stage.take_notices()[0].starts_with("doom: skin.luau:1: "));
        s.frame(None);
        assert_eq!(s.stage.next_wake(), None, "only other files can help");
        s.stage.choose(Some(skin("quake", MINIMAL)));
        s.frame(None);
        assert_eq!(s.shown(), clean("minimal"));
    }
}

#[test]
fn a_skin_that_loads_too_slowly_is_loaded_again() {
    let mut s = Session::new("while true do end");
    s.frame(None);
    assert_eq!(s.shown(), marked("minimal"));
    assert_eq!(s.stage.next_wake(), Some(11.0));
}

#[test]
fn without_any_skin_the_bar_says_why() {
    let broken = "surfaces.under = function() error('worse') end";
    let mut s = Session::of(Some(skin("doom", "error('bad')")), broken, 0);
    s.frame(None);
    assert_eq!(s.shown(), marked("doom: skin.luau:1: bad"));
    let mut s = Session::of(None, broken, 0);
    s.frame(None);
    assert_eq!(s.shown(), marked("minimal: skin.luau:1: worse"));
    let mut s = Session::of(Some(skin("doom", MINIMAL)), broken, 2);
    s.frame(None);
    let (text, _) = s.shown();
    assert!(
        text.starts_with("minimal: skin.luau:1: worse doom: the bar hung"),
        "{text}"
    );
}

#[test]
fn a_skin_that_hung_twice_stays_off_until_it_is_chosen_again() {
    let source = "surfaces.under = function() return text { value = 'doom' } end";
    for (hangs, is_off) in [(0, false), (1, false), (2, true), (3, true)] {
        let mut s = Session::of(Some(skin("doom", source)), MINIMAL, hangs);
        s.frame(None);
        if is_off {
            let (text, is_marked) = s.shown();
            assert!(is_marked);
            assert!(text.starts_with("minimal doom: the bar hung"), "{text}");
            assert_eq!(s.stage.take_notices().len(), 1);
            let mut row = Cells::new(12, 1);
            s.stage.draw(Surface::Under, &mut row);
            assert_eq!(strip_ansi(&row.lines()[0]), "minimal    !");
            s.stage.choose(Some(skin("doom", source)));
            s.frame(None);
        }
        assert_eq!(s.shown(), clean("doom"));
    }
}

#[test]
fn a_skin_that_uses_no_surface_has_not_failed() {
    let mut s = Session::new("surfaces.under = function() return nil end");
    s.frame(None);
    assert_eq!(s.shown(), clean(""));
    assert!(!s.stage.has_error());
}

#[test]
fn no_error_can_steer_the_terminal() {
    let source = "surfaces.above = function() return text { value = 'x' } end
        surfaces.under = function() error('a\\27[2Jb\\u{202e}c' .. string.rep('z', 100000), 0) end";
    let mut s = Session::of(Some(skin("do\x1bom\nx", source)), MINIMAL, 0);
    s.frame(None);
    let mut cells = Cells::new(80, 1);
    s.stage.draw(Surface::Under, &mut cells);
    let line = strip_ansi(&cells.lines()[0]);
    assert!(line.starts_with("a\u{fffd}[2Jb\u{fffd}czzz"), "{line:?}");
    assert!(line.ends_with("z… !"), "{line:?}");
    let notice = s.stage.take_notices().join("");
    assert!(notice.starts_with("do\u{fffd}om\u{fffd}x: a\u{fffd}[2J"));
    assert!(notice.chars().count() < 400);
}

#[test]
fn a_skin_that_says_something_new_each_time_is_not_told_for_ever() {
    let mut s = Session::new(
        "surfaces.above = function() return text { value = 'x' } end
        local n = 0
        animate(function()
            while true do n += 1 local k = n animate(function() error('no ' .. k) end) wait(1) end
        end)",
    );
    let mut count = 0;
    for _ in 0..200 {
        s.frame(None);
        count += s.stage.take_notices().len();
    }
    assert_eq!(count, 50);
}

#[test]
fn a_skin_that_starts_again_later_sees_the_newest_values() {
    let branch = |name: &str| values(&[("git.branch", MetricValue::text(name))]);
    let mut s = Session::new(
        "surfaces.under = function()
            local branch = metrics.git.branch.value
            if branch == 'old' then string.rep('x', 64 * 1024 * 1024) end
            return text { value = branch }
        end",
    );
    s.frame(branch("old"));
    assert_eq!(
        s.stage.next_wake(),
        Some(11.0),
        "it filled its memory twice"
    );
    s.frame(branch("new"));
    while s.now < 11.0 {
        s.frame(None);
    }
    assert_eq!(s.shown(), clean("new"));
}

#[test]
fn a_memory_that_is_full_before_anything_was_drawn_brings_the_minimal_skin() {
    let mut s = Session::new(
        "surfaces.under = function() return text { value = 'doom' } end
        surfaces.above = function() string.rep('x', 64 * 1024 * 1024) end",
    );
    s.surfaces = BOTH;
    s.frame(None);
    assert_eq!(s.shown(), marked("minimal"));
}

#[test]
fn a_failing_skin_and_the_one_in_its_place_both_get_their_metrics() {
    // Both want the CPU, each at its own rate.
    let minimal = "metrics.system.cpu.every = 60
        surfaces.under = function() return row { text { value = metrics.system.memory },
            text { value = metrics.system.cpu } } end";
    let source = "metrics.system.cpu.every = 2
        surfaces.under = function() error(tostring(metrics.system.cpu.value)) end";
    let mut s = Session::of(Some(skin("doom", source)), minimal, 0);
    let mut registry = Registry::default();
    s.frame(None);
    s.stage.demand(&mut registry);
    assert_eq!(registry.every("system.cpu"), Some(2.0));
    assert!(registry.every("system.memory").is_some());
}
