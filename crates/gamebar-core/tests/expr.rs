//! The expression language of skin parameters: parsed by its own parser, evaluated against a
//! scope, never run as code. Ported from test/layout/expr.test.mjs.

mod common;

use std::collections::HashSet;
use std::rc::Rc;

use common::obj;
use gamebar_core::js::{Obj, Value};
use gamebar_core::skin::expr::{
    CompileError, compile, evaluate, is_computed, meter_values, resolve_param, stack_refusals,
    values_built,
};
use gamebar_core::skin::vars::Scope;

fn game() -> Obj {
    obj(r##"{"good":"#60c868","warn":"#e0b040","bad":"#e05440","text":"#d0d0d0","race":"orc"}"##)
}

fn scope_with(values: &str) -> Rc<Scope> {
    Scope::new(Some(&game()), None, None, &obj(values), 0.0, 0.0)
}

fn val_in(src: &str, scope: &Scope) -> Value {
    let c = compile(src, false).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    evaluate(&c, scope).0
}

fn val(src: &str, values: &str) -> Value {
    val_in(src, &scope_with(values))
}

fn v0(src: &str) -> Value {
    val(src, "{}")
}

fn s(v: &str) -> Value {
    Value::str(v)
}

fn n(x: f64) -> Value {
    Value::Num(x)
}

#[test]
fn choice_text_and_comparison() {
    let colour =
        "= case when $context.hp > 80 then $bad when $context.hp > 50 then $warn else $good end";
    eqv!(
        val(colour, r#"{"context.hp":90}"#),
        s("#e05440"),
        "case picks the first branch at 90"
    );
    eqv!(
        val(colour, r#"{"context.hp":60}"#),
        s("#e0b040"),
        "case picks the second branch at 60"
    );
    eqv!(
        val(colour, r#"{"context.hp":10}"#),
        s("#60c868"),
        "case falls to else at 10"
    );
    eqv!(
        val(
            "= case when $context.hp > 80 then 1 end",
            r#"{"context.hp":10}"#
        ),
        Value::Null,
        "a case without a match and without else is null"
    );
    eqv!(
        val("= 'AGENTS (' || $act.agents || ')'", r#"{"act.agents":2}"#),
        s("AGENTS (2)"),
        "|| joins text and numbers"
    );
    eqv!(
        val("= $act.errors = 0", r#"{"act.errors":0}"#),
        Value::Bool(true)
    );
    eqv!(
        val("= $act.errors = 0", r#"{"act.errors":1}"#),
        Value::Bool(false)
    );
    eqv!(v0("= 'x' in ('a', 'x')"), Value::Bool(true), "in");
    eqv!(v0("= 3 not in (1, 2)"), Value::Bool(true), "not in");
    eqv!(v0("= 1 + 2 * 3"), n(7.0));
    eqv!(v0("= (1 + 2) * 3"), n(9.0));
    eqv!(v0("= -2 + 7 % 4"), n(1.0), "arithmetic precedence");
    eqv!(
        v0("= not 1 > 2 and 2 >= 2 or false"),
        Value::Bool(true),
        "logic precedence"
    );
    eqv!(v0("= 5 / 0"), Value::Null, "division by zero is null");
    // Not in the JavaScript's test: a division that is not by zero divides.
    eqv!(v0("= 7 / 2"), n(3.5), "7 / 2 is 3.5");
    eqv!(
        v0("= $ratelimit.5h + 1"),
        Value::Null,
        "arithmetic with an absent metric is null"
    );
    eqv!(v0("= 'it''s'"), s("it's"), "'' escapes a quote");
}

#[test]
fn functions() {
    eqv!(v0("= has($ratelimit.5h)"), Value::Bool(false));
    eqv!(
        val("= has($ratelimit.5h)", r#"{"ratelimit.5h":3}"#),
        Value::Bool(true),
        "has() is false when the session does not report the metric"
    );
    let xnull = Scope::new(
        Some(&obj(r#"{"x":null}"#)),
        None,
        None,
        &Obj::new(),
        0.0,
        0.0,
    );
    eqv!(
        val_in("= coalesce($x, 5)", &xnull),
        n(5.0),
        "coalesce($x, 5) gives 5 when $x is null"
    );
    eqv!(
        v0("= coalesce($git.behind, 5)"),
        n(5.0),
        "coalesce over an absent metric"
    );
    eqv!(v0("= clamp(140, 0, 100)"), n(100.0));
    eqv!(v0("= min(3, 1, 2)"), n(1.0));
    eqv!(v0("= max(3, 1, 2)"), n(3.0));
    eqv!(v0("= round(2.456, 1)"), n(2.5));
    eqv!(v0("= floor(2.9)"), n(2.0));
    eqv!(v0("= len('abc')"), n(3.0));
    eqv!(
        v0("= mix('#000000', '#ffffff', 0.5)"),
        s("#808080"),
        "mix blends two colours"
    );
    eqv!(
        val("= format($cost.total)", r#"{"cost.total":12.34}"#),
        s("$12.34"),
        "format uses the metric's own type"
    );
    eqv!(
        val(
            "= format($cost.total, 'compact')",
            r#"{"cost.total":12.34}"#
        ),
        s("$12")
    );
    let now = Scope::new(None, None, None, &Obj::new(), 7.5, 0.0);
    eqv!(
        val_in("= floor($now) % 2", &now),
        n(1.0),
        "$now is the time in seconds"
    );
}

#[test]
fn short_forms_and_interpolation() {
    assert!(is_computed(&s("$good")));
    assert!(is_computed(&s("= 1")));
    assert!(is_computed(&s("wc3:frames/${race}")));
    assert!(!is_computed(&s("plain")));
    assert!(!is_computed(&s("$5")));
    eqv!(v0("$good"), s("#60c868"), "\"$name\" alone is the variable");
    eqv!(
        v0("wc3:frames/${race}"),
        s("wc3:frames/orc"),
        "${{name}} interpolates inside text"
    );
}

#[test]
fn errors_and_unknown_names() {
    let bad = compile("= 1 +", false);
    match &bad {
        Err(gamebar_core::skin::expr::CompileError::Syntax(m)) => assert!(m.contains("end"), "{m}"),
        other => panic!("\"= 1 +\" must not parse: {other:?}"),
    }
    assert!(
        compile("= process.exit()", false).is_err(),
        "process.exit() is a parse error"
    );
    assert!(compile("= constructor.constructor('return process')()", false).is_err());
    assert!(
        compile("= unknownfn(1)", false).is_err(),
        "an unknown function is a parse error"
    );
    assert!(compile("= case end", false).is_err());
    assert!(compile("= 'open", false).is_err());
    assert!(
        compile("= 1 2", false).is_err(),
        "malformed text is a parse error"
    );

    let w = compile("= $width > 80", false).expect("compiles");
    assert_eq!(
        w.notes.len(),
        1,
        "$width outside a switch condition compiles with a note"
    );
    let wr = compile("= $width > 80", true).expect("compiles");
    assert_eq!(wr.notes.len(), 0, "$width in a switch condition is fine");
    let empty = Scope::new(None, None, None, &Obj::new(), 0.0, 0.0);
    let room = empty.with_room(Some(100.0), Some(3.0));
    eqv!(
        evaluate(&wr, &room).0,
        Value::Bool(true),
        "a switch condition reads its room"
    );
    let (_, unknown) = evaluate(&w, &*empty);
    assert!(
        unknown.iter().any(|u| u == "width"),
        "$width is unknown outside a switch condition"
    );

    let mut reported: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let unk = compile("= $nosuch + 1", false).expect("compiles");
    let sc = scope_with("{}");
    let a = resolve_param(&unk, &*sc, Some(&mut seen), &mut |n| {
        reported.push(n.into())
    });
    let b = resolve_param(&unk, &*sc, Some(&mut seen), &mut |n| {
        reported.push(n.into())
    });
    assert!(
        a.is_none() && b.is_none(),
        "an unknown name keeps the parameter's default"
    );
    assert_eq!(
        reported,
        vec!["nosuch".to_string()],
        "an unknown name is reported once"
    );
    let nul = compile("= case when false then 1 end", false).expect("compiles");
    assert!(
        resolve_param(&nul, &*sc, None, &mut |_| {}).is_none(),
        "a null value keeps the default"
    );
    let refs = compile("= $a.b + coalesce($c, 1)", false)
        .expect("compiles")
        .refs;
    assert_eq!(
        refs,
        vec!["a.b".to_string(), "c".to_string()],
        "refs lists what an expression reads"
    );
}

/// Whether `src` is refused as 3.x refused an expression that ran it out of stack: a fatal error
/// with the RangeError's message, never a crash.
fn too_deep(src: &str) -> bool {
    matches!(
        compile(src, false),
        Err(CompileError::Fatal(m)) if m == "Maximum call stack size exceeded"
    )
}

#[test]
fn an_expression_past_the_stack_limits_is_refused_not_a_crash() {
    // On the guard stack (tests/common): the costliest expressions at both limits.
    common::on_guard_stack(|| {
        let chain = |terms: usize| format!("={}1", "1+".repeat(terms - 1));
        assert!(too_deep(&chain(20_000)), "a 20000-term chain");
        // Up to 1000 operators on the longest path, however they are written.
        eqv!(v0(&chain(1001)), n(1001.0), "1000 additions");
        assert!(too_deep(&chain(1002)), "1001 additions");
        eqv!(
            v0(&format!("={}1", "-".repeat(1000))),
            n(1.0),
            "1000 unary minus"
        );
        assert!(too_deep(&format!("={}1", "-".repeat(1001))));
        eqv!(
            v0(&format!("={}true", "not ".repeat(1000))),
            Value::Bool(true),
            "1000 nots"
        );
        assert!(too_deep(&format!("={}true", "not ".repeat(1001))));
        eqv!(
            v0(&format!("={}2", "+".repeat(100_000))),
            n(2.0),
            "a unary plus builds nothing"
        );
        // Up to 64 levels of parentheses, case, function call and "in (...)".
        let nest = |open: &str, inner: &str, close: &str, levels: usize| {
            format!("={}{inner}{}", open.repeat(levels), close.repeat(levels))
        };
        for (open, close) in [
            ("(", ")"),
            ("min(", ")"),
            ("case when true then ", " end"),
            ("1 in (", ")"),
        ] {
            assert!(
                compile(&nest(open, "1", close, 64), false).is_ok(),
                "64 levels of {open}"
            );
            assert!(too_deep(&nest(open, "1", close, 65)), "65 levels of {open}");
        }
        assert!(too_deep(&nest("(", "1", ")", 100_000)));
        eqv!(v0(&nest("min(", "1", ")", 64)), n(1.0), "64 nested calls");
        // Both at once: 64 calls around 936 additions are 1000 operators deep.
        eqv!(
            v0(&nest("min(", &chain(937)[1..], ")", 64)),
            n(937.0),
            "both limits at once"
        );
        assert!(too_deep(&nest("min(", &chain(938)[1..], ")", 64)));
    });
}

/// A scope whose game variables v0, v1, ... each read the next through `body(next)`, the last
/// being 1.
fn chain(levels: usize, body: impl Fn(&str) -> String) -> Rc<Scope> {
    let mut vars = Obj::new();
    for i in 0..levels {
        vars.set(format!("v{i}"), Value::Str(body(&format!("$v{}", i + 1))));
    }
    vars.set(format!("v{levels}"), n(1.0));
    Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0)
}

#[test]
fn a_chain_of_variables_too_deep_for_the_stack_reads_as_null() {
    // Each variable is evaluated inside the one that reads it. 136 plain links still read
    // through, one more is past the stack the expressions may hold, and a far longer chain is
    // null rather than a crash. On the guard stack (tests/common).
    common::on_guard_stack(|| {
        let plain = |next: &str| format!("= {next}");
        eqv!(val_in("= $v0", &chain(136, plain)), n(1.0), "136 links");
        eqv!(
            val_in("= $v0", &chain(137, plain)),
            Value::Null,
            "137 links"
        );
        eqv!(val_in("= $v0", &chain(20_000, plain)), Value::Null);
        // Tall variables reach the limit in fewer links: each holds its height while the next is
        // read, so only one 1000-high variable fits.
        let tall = |next: &str| format!("= {next}{}", "+1".repeat(999));
        eqv!(val_in("= $v0", &chain(1, tall)), n(1000.0));
        eqv!(val_in("= $v0", &chain(3, tall)), Value::Null);
        let nested = |next: &str| format!("= {}{next}{}", "min(".repeat(64), ")".repeat(64));
        eqv!(val_in("= $v0", &chain(1, nested)), n(1.0));
        eqv!(val_in("= $v0", &chain(1000, nested)), Value::Null);
    });
}

#[test]
fn a_null_from_the_stack_limit_is_not_kept_for_a_shallower_read() {
    // Reading v0 first goes 200 links deep and is refused somewhere along the way; v100 read on
    // its own is only 100 links deep and still reads through, whichever was read first.
    let scope = chain(200, |next: &str| format!("= {next}"));
    eqv!(val_in("= $v0", &scope), Value::Null, "200 links");
    eqv!(
        val_in("= $v100", &scope),
        n(1.0),
        "100 links after a refused read"
    );
}

#[test]
fn a_refused_read_reads_through_once_what_it_reads_is_kept() {
    // v0 is refused 200 links deep; once v100 is kept, v0 is only 100 links from a kept value
    // and reads through like a first read would.
    let scope = chain(200, |next: &str| format!("= {next}"));
    eqv!(val_in("= $v0", &scope), Value::Null, "200 links");
    eqv!(val_in("= $v100", &scope), n(1.0), "v100 kept");
    eqv!(
        val_in("= $v0", &scope),
        n(1.0),
        "v0 again, 100 links from v100"
    );
}

/// Each link reads the next twice.
fn doubling(next: &str) -> String {
    format!("= {next} + {next}")
}

#[test]
fn a_chain_that_reads_each_link_twice_reads_the_same_within_the_stack() {
    common::on_guard_stack(|| {
        eqv!(val_in("= $v0", &chain(22, doubling)), n(4194304.0));
        eqv!(val_in("= $v0", &chain(100, doubling)), n(2f64.powi(100)));
    });
}

#[test]
fn a_chain_past_the_stack_that_reads_each_link_twice_is_refused_once_per_depth() {
    // Past the stack budget a link is cut short wherever it is read, and so is never kept; read
    // twice per link, every second read would run the refused links again, 2^n times. A link
    // cut short is read again from the same depth only once.
    common::on_guard_stack(|| {
        let scope = chain(135, doubling);
        let before = stack_refusals();
        eqv!(val_in("= $v0", &scope), Value::Null);
        let refusals = stack_refusals() - before;
        assert!(refusals <= 4 * 135, "{refusals} refusals for 135 links");
    });
}

#[test]
fn a_long_chain_that_reads_each_link_twice_finishes() {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        common::on_guard_stack(|| {
            eqv!(val_in("= $v0", &chain(160, doubling)), Value::Null);
        });
        let _ = done.send(());
    });
    finished
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("160 links read in time");
}

#[test]
fn a_long_chain_that_keeps_a_value_between_its_two_reads_finishes() {
    // Each link reads a constant of its own between its two reads of the next link, so the cache
    // takes a value between them every time.
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        common::on_guard_stack(|| {
            let links = 160;
            let mut vars = Obj::new();
            for i in 0..links {
                let next = format!("$v{}", i + 1);
                vars.set(
                    format!("v{i}"),
                    Value::Str(format!("= {next} + $c{i} + {next}")),
                );
                vars.set(format!("c{i}"), n(1.0));
            }
            vars.set(format!("v{links}"), n(1.0));
            let scope = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
            eqv!(val_in("= $v0", &scope), Value::Null);
        });
        let _ = done.send(());
    });
    finished
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("160 links read in time");
}

#[test]
fn a_concatenation_is_charged_for_the_text_it_adds() {
    let _meter = meter_values();
    eqv!(v0("= 'abc' || 'de'"), s("abcde"));
    assert_eq!(values_built(), 2);
}

#[test]
fn nothing_is_charged_outside_a_meter_and_an_inner_meter_counts_apart() {
    eqv!(v0("= 'abc' || 'de'"), s("abcde"));
    assert_eq!(values_built(), 0, "outside a meter");
    let _outer = meter_values();
    eqv!(v0("= 'abc' || 'de'"), s("abcde"));
    {
        let _inner = meter_values();
        eqv!(v0("= 'a' || 'b'"), s("ab"));
        assert_eq!(values_built(), 1, "the inner meter");
    }
    assert_eq!(values_built(), 2, "the outer meter goes on where it was");
}

#[test]
fn a_variable_is_charged_where_it_is_kept_and_each_time_a_copy_is_read() {
    // A list of two numbers: three values of 32 bytes.
    let _meter = meter_values();
    let scope = Scope::new(
        Some(&obj(r#"{"v":[1,2]}"#)),
        None,
        None,
        &Obj::new(),
        0.0,
        0.0,
    );
    eqv!(val_in("= len($v)", &scope), n(2.0));
    assert_eq!(values_built(), 96, "kept");
    eqv!(val_in("= len($v)", &scope), n(2.0));
    assert_eq!(values_built(), 192, "read again");
}

#[test]
fn a_field_is_charged_for_its_copy() {
    // The table: 32 bytes and its key; the text: 32 bytes and its 3.
    let _meter = meter_values();
    let scope = Scope::new(
        Some(&obj(r#"{"t":{"a":"xyz"}}"#)),
        None,
        None,
        &Obj::new(),
        0.0,
        0.0,
    );
    eqv!(val_in("= $t.a", &scope), s("xyz"));
    assert_eq!(values_built(), 68 + 35);
}

/// A table nested `levels` deep under the key "t", with `leaf` innermost.
fn nested_table(levels: usize, leaf: Value) -> Value {
    let mut v = leaf;
    for _ in 0..levels {
        let mut o = Obj::new();
        o.set("t".to_string(), v);
        v = Value::Obj(o);
    }
    v
}

#[test]
fn a_variable_nested_too_deep_for_the_stack_reads_as_null() {
    // Each level of a list or table in a variable's value is evaluated inside the expression that
    // reads it, so it draws on the same stack budget: 300 levels read through, 380 are null. On
    // the guard stack (tests/common).
    common::on_guard_stack(|| {
        let read = |levels: usize| {
            let mut vars = Obj::new();
            vars.set("v".to_string(), nested_table(levels, n(1.0)));
            let scope = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
            val_in(&format!("= $v{}", ".t".repeat(levels)), &scope)
        };
        eqv!(read(300), n(1.0), "300 levels");
        eqv!(read(380), Value::Null, "380 levels");
    });
}

#[test]
fn a_chain_of_deeply_nested_variables_reads_as_null() {
    // A chain of variables whose values are tables 74 levels deep, each with the next link at its
    // leaf, nests 74 levels per link: null rather than a crash. On the guard stack (tests/common).
    common::on_guard_stack(|| {
        let path = ".t".repeat(74);
        let mut vars = Obj::new();
        for i in 0..140 {
            let next = Value::Str(format!("= $v{}{path}", i + 1));
            vars.set(format!("v{i}"), nested_table(74, next));
        }
        vars.set("v140".to_string(), nested_table(74, n(1.0)));
        let scope = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
        eqv!(val_in(&format!("= $v0{path}"), &scope), Value::Null);
        eqv!(
            val_in(&format!("= $v137{path}"), &scope),
            n(1.0),
            "four links read through"
        );
    });
}

/// A list nested `levels` deep, with `leaf` innermost.
fn nested_list(levels: usize, leaf: Value) -> Value {
    let mut v = leaf;
    for _ in 0..levels {
        v = Value::Arr(vec![v]);
    }
    v
}

/// How many lists a value made by `nested_list` nests, and what it holds innermost. Walked in a
/// loop, so it measures a value of any depth.
fn levels_and_leaf(v: &Value) -> (usize, Value) {
    let mut levels = 0;
    let mut v = v;
    while let Value::Arr(a) = v {
        levels += 1;
        match a.first() {
            Some(x) => v = x,
            None => return (levels, Value::Undefined),
        }
    }
    (levels, v.clone())
}

/// The deepest value a variable can give: what the stack budget (1100 units) leaves after the
/// evaluation of "= $v" that reads it (8 units), at 3 units a level.
const DEEPEST_VALUE: usize = 364;

#[test]
fn a_variable_nested_one_level_past_the_budget_is_null_there() {
    // A list nests like a table: 364 levels read through, the 365th level is null. Read as a
    // whole, so the value itself is checked, not one field of it.
    let read = |levels: usize| {
        let mut vars = Obj::new();
        vars.set("v".to_string(), nested_list(levels, n(1.0)));
        let scope = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
        levels_and_leaf(&val_in("= $v", &scope))
    };
    let (levels, leaf) = read(DEEPEST_VALUE);
    assert_eq!(levels, DEEPEST_VALUE);
    eqv!(leaf, n(1.0), "364 levels read through");
    let (levels, leaf) = read(DEEPEST_VALUE + 1);
    assert_eq!(levels, DEEPEST_VALUE);
    eqv!(leaf, Value::Null, "the 365th level is null");
    // Read field by field, as a skin reads a table.
    let mut vars = Obj::new();
    vars.set("v".to_string(), nested_list(380, n(1.0)));
    let scope = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
    eqv!(
        val_in(&format!("= $v{}", ".0".repeat(380)), &scope),
        Value::Null,
        "380 levels of lists"
    );
}

#[test]
fn a_null_from_the_nesting_limit_is_not_kept_for_a_shallower_read() {
    // Read at the end of 50 links, a list 300 levels deep runs out of budget at a level of its
    // own; read on its own afterwards it still reads through.
    let mut vars = Obj::new();
    for i in 0..50 {
        vars.set(format!("c{i}"), Value::Str(format!("= $c{}", i + 1)));
    }
    vars.set("c50".to_string(), Value::str("= $v"));
    vars.set("v".to_string(), nested_list(300, n(1.0)));
    let scope = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
    let (levels, leaf) = levels_and_leaf(&val_in("= $c0", &scope));
    assert!(levels < 300, "{levels} levels at the end of the chain");
    eqv!(leaf, Value::Null);
    let (levels, leaf) = levels_and_leaf(&val_in("= $v", &scope));
    assert_eq!(levels, 300, "read on its own");
    eqv!(leaf, n(1.0));
}

#[test]
fn a_cached_variable_that_no_longer_fits_reads_as_evaluated_again() {
    // Read by "= $v", a list 364 levels deep reads whole and is kept. A taller expression holds
    // more of the budget: there the kept value no longer fits, and it reads as evaluating it from
    // there does, whichever of the two reads came first.
    let mut vars = Obj::new();
    vars.set("v".to_string(), nested_list(DEEPEST_VALUE, n(1.0)));
    let tall = "= coalesce($v, 0)";
    let fresh = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
    let (levels, leaf) = levels_and_leaf(&val_in(tall, &fresh));
    assert_eq!(levels, DEEPEST_VALUE - 1, "evaluated");
    eqv!(leaf, Value::Null, "evaluated");
    let kept = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
    assert_eq!(levels_and_leaf(&val_in("= $v", &kept)).0, DEEPEST_VALUE);
    let (levels, leaf) = levels_and_leaf(&val_in(tall, &kept));
    assert_eq!(levels, DEEPEST_VALUE - 1, "kept");
    eqv!(leaf, Value::Null, "kept");
}

#[test]
fn a_metric_placed_in_a_variable_counts_its_own_levels() {
    // A metric's value arrives whole, as a cached variable does: placed 300 levels deep in a
    // variable, a value 200 levels deep is charged for them, and the level past the budget is
    // null.
    let mut values = Obj::new();
    values.set("m".to_string(), nested_list(200, n(1.0)));
    let mut vars = Obj::new();
    vars.set("v".to_string(), nested_list(300, Value::str("= $m")));
    let scope = Scope::new(Some(&vars), None, None, &values, 0.0, 0.0);
    let (levels, leaf) = levels_and_leaf(&val_in("= $v", &scope));
    assert!(levels <= DEEPEST_VALUE, "{levels} levels");
    eqv!(leaf, Value::Null);
}

#[test]
fn cached_variables_never_nest_past_the_budget() {
    // y0 is a list 78 levels deep, and every y<i> a list 78 levels deep around "= $y<i-1>". Read
    // in order in one scope, each read finds the one before it in the cache, where it costs no
    // evaluation; it is charged for its depth all the same, so no value read nests deeper than an
    // evaluated one could, and what lies past the budget is null. The first four read whole (312
    // levels); from y4 on, a level past the budget is null. Run on the guard stack, with the walks
    // a skin makes over a value (text, JSON, clone, drop), so a value nested past the budget
    // overflows it.
    common::on_guard_stack(|| {
        let mut vars = Obj::new();
        vars.set("y0".to_string(), nested_list(78, n(1.0)));
        for i in 1..100 {
            let below = Value::Str(format!("= $y{}", i - 1));
            vars.set(format!("y{i}"), nested_list(78, below));
        }
        let scope = Scope::new(Some(&vars), None, None, &Obj::new(), 0.0, 0.0);
        for i in 0..100 {
            let v = val_in(&format!("= $y{i}"), &scope);
            let (levels, leaf) = levels_and_leaf(&v);
            assert!(levels <= DEEPEST_VALUE, "y{i} nests {levels} levels");
            if i < 4 {
                assert_eq!(levels, 78 * (i + 1), "y{i}");
                eqv!(leaf, n(1.0), "y{i}");
            } else {
                eqv!(leaf, Value::Null, "y{i}");
            }
            assert!(v.to_js_string().is_empty() == (i >= 4), "y{i}");
            assert!(gamebar_core::js::json_stringify(&v, "").is_some());
            drop(v.clone());
        }
    });
}
