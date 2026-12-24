//! The window over the items of a list: which are built, when, and which are shown.

mod common;

use common::{Skin, values};
use gamebar_core::cells::View;
use gamebar_core::lua::Surface;
use gamebar_core::metrics::value::{Item, MetricValue};

const UNDER: Surface = Surface::Under;

/// The task list with a key, a status and a title each.
fn tasks(all: &[(&str, &str, &str)]) -> (&'static str, MetricValue) {
    let item = |(key, status, title): &(&str, &str, &str)| Item {
        key: (*key).into(),
        fields: vec![
            ("status", MetricValue::Enum((*status).into())),
            ("title", MetricValue::text(*title)),
        ],
    };
    (
        "tasks.list",
        MetricValue::Items(all.iter().map(item).collect()),
    )
}

/// Tasks whose keys and titles are the words of `names`.
fn named(names: &str) -> (&'static str, MetricValue) {
    let all: Vec<_> = names.split(' ').map(|n| (n, "pending", n)).collect();
    tasks(&all)
}

/// `count` tasks with their numbers from 1 as titles.
fn numbered(count: usize) -> (&'static str, MetricValue) {
    let names: Vec<String> = (1..=count).map(|n| n.to_string()).collect();
    named(&names.join(" "))
}

/// A list of the tasks, one text for each, with more properties.
fn of_tasks(more: &str) -> Skin {
    Skin::showing(&format!(
        "list {{ values = metrics.tasks.list,
            item = function(task) return text {{ value = task.title }} end, {more} }}"
    ))
}

/// The surface after a refresh, its lines joined.
fn show(skin: &Skin, width: usize, height: usize, metric: (&'static str, MetricValue)) -> String {
    skin.frame_on(&[(UNDER, width, height)], values(&[metric]));
    assert_eq!(skin.error(), "");
    lines(skin, width, height)
}

fn lines(skin: &Skin, width: usize, height: usize) -> String {
    let drawn = skin.drawn(width, height);
    drawn.trim_end_matches('\n').replace('\n', "|")
}

/// Clicks at `x`, `y` and draws the next frame.
fn click(skin: &Skin, (x, y): (usize, usize), width: usize, height: usize) -> String {
    assert!(skin.script.scroll(UNDER, x, y), "there is no sign");
    skin.frame_on(&[(UNDER, width, height)], None);
    lines(skin, width, height)
}

/// The calls into the script that `run` causes.
fn calls(skin: &Skin, run: impl FnOnce()) -> usize {
    let before = skin.script.counts().calls;
    run();
    skin.script.counts().calls - before
}

#[test]
fn an_item_is_built_once_for_as_long_as_its_key_exists() {
    let skin = of_tasks("");
    let refresh = |all: &[(&str, &str, &str)], want: &str| {
        calls(&skin, || {
            assert_eq!(show(&skin, 9, 4, tasks(all)), want);
        })
    };
    // The surface function, and one call for each item.
    assert_eq!(refresh(&[("1", "", "a"), ("2", "", "b")], "a|b"), 3);
    assert_eq!(refresh(&[("1", "", "A"), ("2", "", "b")], "A|b"), 0);
    assert_eq!(
        refresh(&[("2", "", "b"), ("3", "", "c"), ("1", "", "A")], "b|c|A"),
        1
    );
    assert_eq!(refresh(&[("3", "", "c")], "c"), 0);
    assert_eq!(refresh(&[("3", "", "c"), ("1", "", "x")], "c|x"), 1);
    assert_eq!(refresh(&[], ""), 0);
}

#[test]
fn a_field_that_was_read_builds_its_item_again() {
    let skin = Skin::showing(
        "list { values = metrics.tasks.list, item = function(task)
            local mark = if task.status.value == 'completed' then '+' else '-'
            return text { spans = { { value = mark }, { value = task.title } } }
        end }",
    );
    let refresh = |a: &str, title: &str, want: &str| {
        let all = [("1", a, title), ("2", "pending", "b")];
        calls(&skin, || {
            assert_eq!(show(&skin, 9, 4, tasks(&all)), want);
        })
    };
    assert_eq!(refresh("pending", "a", "-a|-b"), 3);
    assert_eq!(refresh("pending", "A", "-A|-b"), 0);
    assert_eq!(refresh("completed", "A", "+A|-b"), 1);
    assert_eq!(refresh("completed", "A", "+A|-b"), 0);
}

#[test]
fn any_field_that_was_read_counts() {
    let skin = Skin::showing(
        "list { values = metrics.tasks.list, item = function(task)
            return text { value = `{task.status.value}:{task.title.value}` }
        end }",
    );
    let refresh = |status, title| show(&skin, 20, 1, tasks(&[("1", status, title)]));
    assert_eq!(refresh("pending", "a"), "pending:a");
    assert_eq!(refresh("done", "a"), "done:a");
    assert_eq!(refresh("done", "b"), "done:b");
}

#[test]
fn a_binding_finds_its_item_wherever_it_moved() {
    let skin = Skin::showing(
        "list { values = metrics.tasks.list, item = function(task)
            local el = text { value = '' }
            animate(function() while true do
                el.value = task.title.value or 'gone'
                wait(1)
            end end)
            return el
        end }",
    );
    show(&skin, 9, 3, named("a b c"));
    assert_eq!(show(&skin, 9, 3, named("a b c")), "a|b|c");
    assert_eq!(show(&skin, 9, 3, named("c a b")), "c|a|b");
}

#[test]
fn a_list_that_the_skin_holds_is_built_again_with_its_surface() {
    let skin = Skin::new(
        "held = list { values = metrics.tasks.list,
            item = function(task) return text { value = task.title } end }
        count = 0
        surfaces.under = function() refresh() return held end",
    );
    show(&skin, 9, 3, named("a b"));
    assert_eq!(
        calls(&skin, || assert_eq!(show(&skin, 9, 3, named("a b")), "a|b")),
        3
    );
}

#[test]
fn an_item_may_change_another_element() {
    let skin = Skin::showing(
        "(function()
            local other = text { value = 'x' }
            return grid { column_defs = { 'auto', '*' }, row_defs = { '*' }, other, function()
                return list { values = metrics.tasks.list, item = function(task)
                    other.value = `<{task.title.value}>`
                    return text { value = task.title }
                end }
            end }
        end)()",
    );
    assert_eq!(show(&skin, 12, 1, named("long")), "<long>long");
}

#[test]
fn a_field_that_comes_or_goes_must_do_so_for_one_refresh() {
    let skin = Skin::showing(
        "list { values = metrics.agents.list, item = function(agent)
            return text { value = if agent.elapsed.value then 'runs' else 'waits' }
        end }",
    );
    let refresh = |elapsed: Option<f64>| {
        let elapsed = elapsed.map(|n| ("elapsed", MetricValue::Duration(n)));
        let agent = Item {
            key: "1".into(),
            fields: elapsed.into_iter().collect(),
        };
        show(
            &skin,
            9,
            1,
            ("agents.list", MetricValue::Items(vec![agent])),
        )
    };
    assert_eq!(refresh(None), "waits");
    assert_eq!(refresh(Some(1.0)), "waits");
    assert_eq!(refresh(None), "waits");
    assert_eq!(refresh(Some(1.0)), "waits");
    assert_eq!(refresh(Some(2.0)), "runs");
    assert_eq!(calls(&skin, || assert_eq!(refresh(Some(9.0)), "runs")), 0);
}

#[test]
fn a_field_keeps_its_type_while_it_is_absent() {
    let skin = Skin::showing(
        "list { values = metrics.agents.list, item = function(agent)
            return text { value = agent.elapsed, fallback = 0 }
        end }",
    );
    let agent = |fields| Item {
        key: "1".into(),
        fields,
    };
    let of = |fields| ("agents.list", MetricValue::Items(vec![agent(fields)]));
    let absent = show(&skin, 9, 1, of(vec![]));
    let zero = show(
        &skin,
        9,
        1,
        of(vec![("elapsed", MetricValue::Duration(0.0))]),
    );
    assert_eq!(absent, zero);
    assert_ne!(zero, "0");
}

#[test]
fn the_focus_stays_in_view() {
    let last = of_tasks("focus = 'last'");
    assert_eq!(show(&last, 9, 3, numbered(2)), "1|2");
    assert_eq!(show(&last, 9, 3, numbered(4)), "2|3|4");
    assert_eq!(show(&last, 9, 3, numbered(5)), "3|4|5");

    let fourth = of_tasks("focus = 4, focus_align = 'end'");
    assert_eq!(show(&fourth, 9, 3, numbered(9)), "2|3|4");
    assert_eq!(show(&fourth, 9, 3, numbered(2)), "1|2");

    let open =
        of_tasks("focus = { field = 'status', equals = 'in_progress' }, focus_align = 'center'");
    let with_open = |at: usize| {
        let status = |n| if n == at { "in_progress" } else { "pending" };
        let names = ["1", "2", "3", "4", "5", "6"].into_iter().enumerate();
        let all = names.map(|(n, name)| (name, status(n), name));
        tasks(&all.collect::<Vec<_>>())
    };
    assert_eq!(show(&open, 9, 3, with_open(3)), "3|4|5");
    assert_eq!(show(&open, 9, 3, with_open(4)), "4|5|6");
    assert_eq!(show(&open, 9, 3, with_open(5)), "4|5|6");
    // None is in progress.
    assert_eq!(show(&open, 9, 3, with_open(9)), "1|2|3");
}

#[test]
fn signs_for_more_items_sit_in_the_border() {
    let of = |grid: &str| {
        let skin = Skin::showing(&format!(
            "grid {{ border = 'single', {grid}, list {{ values = metrics.tasks.list,
                item = function(task) return text {{ value = task.title }} end,
                more_above = '↑{{count}}', more_below = '↓{{count}}', focus = 3 }} }}"
        ));
        let one = show(&skin, 11, 4, numbered(9));
        let two = show(&skin, 11, 4, numbered(4));
        (one, two)
    };
    let (many, few) = of("header = 'T'");
    assert_eq!(many, "┌─ T ──↑2─┐|│3        │|│4        │|└──────↓5─┘");
    // Nothing is below.
    assert!(few.ends_with("└─────────┘"), "{few}");
    // It leaves the end to a title that is there.
    let (many, _) = of("header = 'T', header_align = 'end'");
    assert!(many.starts_with("┌─↑2── T ─┐"), "{many}");
    // Nor when it is in another row of the grid.
    let skin = Skin::showing(
        "grid { border = 'single', text { value = 'T' }, list { values = metrics.tasks.list,
            item = function(task) return text { value = task.title } end,
            more_above = '^{count}', focus = 3 } }",
    );
    let drawn = show(&skin, 5, 5, numbered(9));
    assert_eq!(drawn, "┌───┐|│T  │|│^2 │|│3  │|└───┘");
    // The line is not the list's when there is room between.
    let (many, _) = of("padding = { ch_height = 1 }");
    assert_eq!(many, "┌─────────┐|│         │|│         │|└─────────┘");
}

#[test]
fn signs_take_a_row_of_a_list_without_a_border() {
    let more = "more_above = '^{count}', more_below = 'v{count}', focus = 3";
    let skin = of_tasks(more);
    assert_eq!(show(&skin, 9, 4, numbered(9)), "^2|3|4|v5");
    // The row stays while there is anything to scroll to, so that nothing jumps.
    assert_eq!(show(&skin, 9, 4, numbered(5)), "^2|3|4|v1");
    assert_eq!(click(&skin, (0, 3), 9, 4), "^3|4|5");
    assert_eq!(click(&skin, (0, 0), 9, 4), "^2|3|4|v1");
    assert_eq!(show(&skin, 9, 4, numbered(4)), "1|2|3|4");
    // An item comes before the signs, and the one above before the one below.
    assert_eq!(show(&skin, 9, 1, numbered(9)), "3");
    assert_eq!(show(&skin, 9, 2, numbered(9)), "^2|3");
}

#[test]
fn a_click_scrolls_by_an_item_a_page_or_rows() {
    let more = "more_above = '^{count}', more_below = 'v{count}'";
    let (up, down) = ((0, 0), (1, 4));

    let skin = of_tasks(more);
    assert_eq!(show(&skin, 9, 5, numbered(9)), "|1|2|3|v6");
    assert!(!skin.script.scroll(UNDER, 0, 0) && !skin.script.scroll(UNDER, 2, 4));
    assert_eq!(click(&skin, down, 9, 5), "^1|2|3|4|v5");
    assert_eq!(click(&skin, down, 9, 5), "^2|3|4|5|v4");
    assert_eq!(click(&skin, up, 9, 5), "^1|2|3|4|v5");

    let skin = of_tasks(&format!("{more}, scroll_step = 'page'"));
    show(&skin, 9, 5, numbered(8));
    assert_eq!(click(&skin, down, 9, 5), "^3|4|5|6|v2");
    assert_eq!(click(&skin, down, 9, 5), "^5|6|7|8");
    assert_eq!(click(&skin, up, 9, 5), "^2|3|4|5|v3");
    assert_eq!(click(&skin, up, 9, 5), "|1|2|3|v5");

    let skin = of_tasks(&format!("{more}, scroll_step = 2"));
    show(&skin, 9, 5, numbered(9));
    assert_eq!(click(&skin, down, 9, 5), "^2|3|4|5|v4");
    assert_eq!(click(&skin, down, 9, 5), "^4|5|6|7|v2");
    assert_eq!(click(&skin, up, 9, 5), "^2|3|4|5|v4");
}

/// Tasks whose titles wrap into `heights` rows of three cells: `a0`, `a1` and so on.
fn tall(heights: &[usize]) -> (&'static str, MetricValue) {
    let title = |(n, rows): (usize, &usize)| {
        let name = char::from(b'a' + n as u8);
        let words: Vec<String> = (0..*rows).map(|row| format!("{name}{row}")).collect();
        words.join(" ")
    };
    let titles: Vec<String> = heights.iter().enumerate().map(title).collect();
    let all: Vec<_> = titles
        .iter()
        .map(|t| (t.as_str(), "", t.as_str()))
        .collect();
    tasks(&all)
}

#[test]
fn a_page_never_cuts_an_item_and_rows_do() {
    let more = "more_above = '^{count}', more_below = 'v{count}'";
    let skin = of_tasks(&format!("{more}, scroll_step = 'page'"));
    assert_eq!(show(&skin, 3, 5, tall(&[2, 2, 1, 3, 1])), "|a0|a1||v4");
    assert_eq!(click(&skin, (0, 4), 3, 5), "^1|b0|b1|c0|v2");
    assert_eq!(click(&skin, (0, 4), 3, 5), "^3|d0|d1|d2|v1");
    assert_eq!(click(&skin, (0, 4), 3, 5), "^4|e0");
    assert_eq!(click(&skin, (0, 0), 3, 5), "^3|d0|d1|d2|v1");

    let skin = of_tasks(&format!("{more}, scroll_step = 1"));
    assert_eq!(show(&skin, 3, 5, tall(&[2, 2, 1, 3, 1])), "|a0|a1|b0|v4");
    assert_eq!(click(&skin, (0, 4), 3, 5), "^1|a1|b0|b1|v3");
    assert_eq!(click(&skin, (0, 4), 3, 5), "^1|b0|b1|c0|v2");
    assert_eq!(click(&skin, (0, 4), 3, 5), "^2|b1|c0|d0|v2");
    assert_eq!(click(&skin, (0, 0), 3, 5), "^1|b0|b1|c0|v2");
}

#[test]
fn an_item_has_a_fixed_height_or_the_one_of_its_text() {
    let of = |height: &str| {
        let skin = Skin::showing(&format!(
            "list {{ values = metrics.tasks.list, item = function(task)
                return text {{ value = task.title, {height} }}
            end }}"
        ));
        show(&skin, 3, 6, tall(&[3, 1]))
    };
    assert_eq!(of(""), "a0|a1|a2|b0");
    assert_eq!(of("max_ch_height = 2"), "a0|a1…|b0");
    assert_eq!(of("ch_height = 1"), "a0…|b0");
    assert_eq!(of("ch_height = 2"), "a0|a1…|b0");
}

#[test]
fn a_scrolled_list_returns_to_its_focus() {
    let skin = of_tasks("more_below = 'v{count}', focus_return = 5");
    show(&skin, 9, 3, numbered(9));
    let refresh = || show(&skin, 9, 3, numbered(9));
    assert_eq!(skin.script.next_wake(), None);
    assert_eq!(click(&skin, (0, 2), 9, 3), "2|3|v6");
    // A second click counts from then on.
    assert_eq!(click(&skin, (0, 2), 9, 3), "3|4|v5");
    assert_eq!(skin.script.next_wake(), Some(skin.now.get() - 1.0 + 5.0));
    for _ in 0..3 {
        assert_eq!(refresh(), "3|4|v5");
    }
    // It needs no new values for that.
    skin.frame_on(&[(UNDER, 9, 3)], None);
    assert_eq!(lines(&skin, 9, 3), "1|2|v7");
    assert_eq!(skin.script.next_wake(), None);

    // Without a time it stays, at the same item when others come before it.
    let skin = of_tasks("more_below = 'v{count}'");
    show(&skin, 9, 3, named("a b c d e"));
    assert_eq!(click(&skin, (0, 2), 9, 3), "b|c|v2");
    for _ in 0..20 {
        assert_eq!(show(&skin, 9, 3, named("x y a b c d e")), "b|c|v2");
    }
    assert_eq!(show(&skin, 9, 3, named("x y a c d e")), "y|a|v3");
}

#[test]
fn the_first_of_two_items_with_one_key_is_shown() {
    let skin = of_tasks("");
    let twice = tasks(&[("1", "", "a"), ("2", "", "b"), ("1", "", "c")]);
    let refresh = || skin.frame_on(&[(UNDER, 9, 4)], values(std::slice::from_ref(&twice)));
    refresh();
    let told = "under: list: two items of tasks.list have the key \"1\"";
    assert_eq!(
        (lines(&skin, 9, 4).as_str(), skin.error().as_str()),
        ("a|b", told)
    );
    refresh();
    assert_eq!(lines(&skin, 9, 4), "a|b");
}

#[test]
fn a_long_list_builds_only_what_is_near_its_window() {
    let skin = of_tasks("focus = 'last', more_above = '^{count}', scroll_step = 'page'");
    let start = calls(&skin, || {
        assert_eq!(
            show(&skin, 9, 5, numbered(10_000)),
            "^9996|9997|9998|9999|10000"
        );
    });
    assert!(start <= 1 + 6, "{start}");
    let page = calls(&skin, || {
        assert_eq!(click(&skin, (0, 0), 9, 5), "^9992|9993|9994|9995|9996");
    });
    assert!(page <= 5, "{page}");
    // One that left the window is still there when it comes back.
    let one_more = calls(&skin, || {
        show(&skin, 9, 5, numbered(10_001));
    });
    assert_eq!(one_more, 0);
}

#[test]
fn an_item_without_an_element_takes_no_room() {
    let skin = Skin::showing(
        "list { values = metrics.tasks.list, more_below = 'v{count}', more_above = '^{count}',
            item = function(task)
                if task.status.value == 'completed' then return nil end
                return text { value = task.title }
            end }",
    );
    let all = |done: &[usize]| {
        let status = |n| if done.contains(&n) { "completed" } else { "" };
        let names = ["1", "2", "3", "4", "5", "6", "7", "8"];
        let all = names.iter().enumerate();
        let all: Vec<_> = all.map(|(n, name)| (*name, status(n + 1), *name)).collect();
        tasks(&all)
    };
    assert_eq!(show(&skin, 9, 4, all(&[1, 3, 4])), "|2|5|v3");
    assert_eq!(click(&skin, (0, 3), 9, 4), "^1|5|6|v2");
    assert_eq!(click(&skin, (0, 0), 9, 4), "|2|5|v3");
    assert_eq!(show(&skin, 9, 4, all(&[1, 2, 3, 4, 5, 6, 7])), "8");
    assert_eq!(show(&skin, 9, 4, all(&[1, 2, 3, 4, 5, 6, 7, 8])), "");
    // One may get an element later.
    assert_eq!(show(&skin, 9, 4, all(&[1, 3, 4])), "|2|5|v3");
}

#[test]
fn children_are_items_as_they_are() {
    let skin = Skin::showing(
        "list { focus = 3, more_above = '^{count}', text { value = 'a' }, text { value = 'b' },
            grid { text { value = 'c' }, text { value = 'd' } }, text { value = 'e' } }",
    );
    skin.frame_on(&[(UNDER, 9, 3)], None);
    assert_eq!(lines(&skin, 9, 3), "^2|c|d");
    assert_eq!(skin.script.measured(UNDER).unwrap().ch_height, 5);

    // The number of children follows the list that the function read.
    let skin = Skin::new(
        "surfaces.under = function()
            local all = {}
            for i, task in metrics.tasks.list.value do all[i] = text { value = task.title } end
            return list(all)
        end",
    );
    assert_eq!(show(&skin, 9, 3, named("a b")), "a|b");
    assert_eq!(show(&skin, 9, 3, named("a b c")), "a|b|c");
}

#[test]
fn a_list_is_as_large_as_its_items() {
    let skin = of_tasks("max_ch_height = 3");
    show(&skin, 20, 5, named("a bbbb cc"));
    let measured = |skin: &Skin| {
        let m = skin.script.measured(UNDER).unwrap();
        (m.ch_width, m.ch_height, m.min_ch_width, m.min_ch_height)
    };
    assert_eq!(measured(&skin), (4, 3, 1, 1));
    show(&skin, 20, 5, named("a bbbb cc d e f g h"));
    assert_eq!(measured(&skin), (4, 3, 1, 1));
    show(&skin, 20, 5, named("a"));
    assert_eq!(measured(&skin), (1, 1, 1, 1));

    // Below it there is what the grid has there.
    let skin = Skin::showing(
        "grid { list { values = metrics.tasks.list, item = function(task)
            return text { value = task.title } end }, text { value = '--' } }",
    );
    assert_eq!(show(&skin, 9, 5, named("a b")), "a|b|--");
    assert_eq!(show(&skin, 9, 5, named("a b c")), "a|b|c|--");
    assert_eq!(show(&skin, 9, 3, named("a b c")), "a|b|--");

    // Every item has a row, an empty one too.
    let skin = Skin::showing(
        "grid { list { values = metrics.tasks.list, item = function() return grid {} end },
            text { value = '--' } }",
    );
    assert_eq!(show(&skin, 9, 5, named("a b")), "||--");
}

#[test]
fn a_list_may_be_in_a_function_and_in_an_item() {
    let skin = Skin::showing(
        "grid { column_defs = { '*' }, row_defs = { '*' }, function(cell)
            return list { values = metrics.tasks.list, focus = 'last', item = function(task)
                return grid { text { value = task.title }, list { values = metrics.agents.list,
                    item = function(agent) return text { value = agent.label } end } }
            end }
        end }",
    );
    let agent = Item {
        key: "1".into(),
        fields: vec![("label", MetricValue::text("x"))],
    };
    let agents = ("agents.list", MetricValue::Items(vec![agent]));
    let refresh = |names: &str| {
        skin.frame_on(&[(UNDER, 9, 4)], values(&[named(names), agents.clone()]));
        assert_eq!(skin.error(), "");
        lines(&skin, 9, 4)
    };
    assert_eq!(refresh("a b"), "a|x|b|x");
    assert_eq!(refresh("a b c"), "b|x|c|x");
}

#[test]
fn an_item_is_an_element_like_any_other() {
    let skin = Skin::new(
        "surfaces.under = function()
            return list { values = metrics.tasks.list, item = function(task)
                local el = text { value = task.key }
                animate(function() wait(2) el.value = 'moved' end)
                return el
            end }
        end",
    );
    assert_eq!(show(&skin, 9, 2, named("a b")), "a|b");
    skin.frame_on(&[(UNDER, 9, 2)], None);
    assert_eq!(lines(&skin, 9, 2), "a|b");
    skin.frame_on(&[(UNDER, 9, 2)], None);
    skin.frame_on(&[(UNDER, 9, 2)], None);
    assert_eq!(lines(&skin, 9, 2), "moved|moved");
}

#[test]
fn a_mistake_in_a_list_is_named() {
    let of = |tree: &str| {
        let skin = Skin::showing(tree);
        skin.refresh(&[named("a")]);
        skin.error()
    };
    let item = "item = function(task) return text { value = task.title } end";
    for (tree, want) in [
        (
            "list { values = metrics.tasks.list }",
            "values and item go together",
        ),
        (
            "list { values = metrics.system.cpu, item = print }",
            "system.cpu is not a list metric",
        ),
        ("list { focus = 0 }", "focus: 0 is not a number from 1"),
        ("list { scroll_step = 0 }", "scroll_step: 0 is not"),
        ("list { more_above = '{n}' }", "may hold {count}"),
        (
            "list { focus = { field = 'status', equals = 1 } }",
            "only a list with values has fields",
        ),
        (
            "list { function() end }",
            "list[1]: only a grid has functions in it",
        ),
    ] {
        assert!(of(tree).contains(want), "{tree}: {}", of(tree));
    }
    let own = |more: &str| {
        of(&format!(
            "list {{ values = metrics.tasks.list, {item}, {more} }}"
        ))
    };
    assert!(own("text { value = 1 }").contains("it has values or children, not both"));
    assert!(own("focus = { field = 'x', equals = 1 }").contains("have no field \"x\""));
    let bad = "list { values = metrics.tasks.list, item = function(task) return task.name end }";
    let error = of(bad);
    assert!(
        error.contains("skin.luau:1:")
            && error.contains("the items of tasks.list have no field name"),
        "{error}"
    );
    let bad = "list { values = metrics.tasks.list, item = function(task) return 1 end }";
    assert!(
        of(bad).contains("list[1] a number is not an element"),
        "{}",
        of(bad)
    );
}

#[test]
fn a_view_in_a_view_shows_what_both_do() {
    let view = |up, rows| View { up, rows };
    let outer = view(2, 1..5);
    for (inner, want) in [
        (view(0, 4..6), view(2, 2..4)),
        (view(3, 0..9), view(5, 1..5)),
        (view(1, 6..9), view(3, 4..5)),
        (view(1, 0..2), view(3, 1..1)),
        (view(1, 8..9), view(3, 6..6)),
    ] {
        assert_eq!(inner.inside(&outer), want);
    }
    assert_eq!(
        (outer.seen(2), outer.seen(3), outer.seen(6), outer.seen(7)),
        (None, Some(1), Some(4), None)
    );
}

#[test]
fn a_list_in_a_list_stays_in_the_rows_of_the_outer_one() {
    let skin = Skin::showing(
        "grid { list { ch_height = 2, scroll_step = 1, focus = 2, focus_align = 'end',
                text { value = 'x' },
                list { ch_height = 3, scroll_step = 1, focus = 2, focus_align = 'end',
                    text { value = 'aaa' }, text { value = 'bbb ccc ddd eee', ch_height = 4 } } },
            text { value = 'z' } }",
    );
    skin.frame_on(&[(Surface::Under, 3, 5)], None);
    let shown = skin.drawn(3, 4);
    // Three rows of the inner one are in the outer one, which has room for two of them.
    let of = |n: usize| shown.lines().nth(n).unwrap().to_owned();
    assert_eq!(of(2), "z", "{shown}");
    let inner = ["bbb", "ccc", "ddd", "eee"].windows(2);
    assert!(inner.clone().any(|w| w == [of(0), of(1)]), "{shown}");
}

#[test]
fn a_list_of_another_metric_starts_anew() {
    let skin = Skin::new(
        "local l = list { values = metrics.tasks.list,
            item = function(i) return text { value = i.key } end }
        surfaces.under = function() return l end
        animate(function() wait(1) l.values = metrics.agents.list end)",
    );
    skin.refresh(&[named("a b")]);
    assert_eq!(skin.drawn(3, 2), "a\nb\n");
    skin.frame(None);
    assert_eq!(
        (skin.error().as_str(), skin.drawn(3, 2).as_str()),
        ("", "\n\n")
    );
}

#[test]
fn a_sign_makes_room_for_a_title_that_moved() {
    let skin = Skin::new(
        "local g = grid { border = 'single', header = 'T', header_align = 'start', ch_width = 20,
            list { more_above = '{count}', focus = 'last', text { value = 'a' }, text { value = 'b' },
                text { value = 'c' }, text { value = 'd' } } }
        surfaces.under = function() return g end
        animate(function() wait(1) g.header_align = 'end' end)",
    );
    let top = || {
        skin.frame_on(&[(Surface::Under, 20, 4)], None);
        skin.drawn(20, 1)
    };
    let titled = |line: &str| line.contains(" T ") && line.contains('2');
    let (start, end) = (top(), top());
    assert!(
        titled(&start) && titled(&end) && start != end,
        "{start}{end}"
    );
}
