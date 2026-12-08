//! The variable dictionary: the layers, metric ids as a tree, node scopes, and the loader's checks
//! of a [vars] table. Ported from test/layout/vars.test.mjs.

mod common;

use common::obj;
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::skin::expr::{Lookup, compile, evaluate};
use gamebar_core::skin::vars::{Scope, check_vars};

fn get(scope: &Scope, path: &str) -> (bool, Value) {
    let p: Vec<String> = path.split('.').map(String::from).collect();
    scope.lookup(&p)
}

fn gv(scope: &Scope, path: &str) -> Value {
    get(scope, path).1
}

fn s(v: &str) -> Value {
    Value::str(v)
}

fn game() -> Obj {
    obj(
        r##"{"panel":"#1c2036","accent":"#deca80","border":"$accent","threshold":["$good","$bad"],"good":"#0f0","bad":"#f00"}"##,
    )
}

#[test]
fn the_layers_override_in_order() {
    let skin = obj(r##"{"panel":"#000000"}"##);
    let s0 = Scope::new(Some(&game()), Some(&skin), None, &Obj::new(), 0.0, 0.0);
    eqv!(
        gv(&s0, "panel"),
        s("#000000"),
        "the skin entry overrides the game"
    );
    eqv!(
        gv(&s0, "accent"),
        s("#deca80"),
        "a game variable the skin does not set stays"
    );
    eqv!(
        gv(&s0, "threshold"),
        json_parse(r##"["#0f0","#f00"]"##).unwrap(),
        "a list of expressions is evaluated element by element"
    );
}

#[test]
fn node_vars_apply_to_their_subtree() {
    let skin = obj(r##"{"panel":"#000000"}"##);
    let s0 = Scope::new(Some(&game()), Some(&skin), None, &Obj::new(), 0.0, 0.0);
    let node = s0.child(Some(&obj(r##"{"accent":"#b03020"}"##)));
    eqv!(gv(&node, "accent"), s("#b03020"));
    eqv!(
        gv(&s0, "accent"),
        s("#deca80"),
        "a node's vars do not leak out of its subtree"
    );
    eqv!(
        gv(&node, "border"),
        s("#b03020"),
        "a game variable built from $accent sees the node's accent"
    );
    let darker = node.child(Some(&obj(
        r##"{"accent":"= mix($accent, '#000000', 0.5)"}"##,
    )));
    eqv!(
        gv(&darker, "accent"),
        s("#581810"),
        "a name inside its own definition means the layer beneath"
    );
    let lp = Scope::new(
        Some(&obj(r#"{"a":"$b","b":"$a"}"#)),
        None,
        None,
        &Obj::new(),
        0.0,
        0.0,
    );
    eqv!(
        gv(&lp, "a"),
        Value::Null,
        "a cycle between variables gives null, not a hang"
    );
}

#[test]
fn metric_values_as_a_tree() {
    let values = obj(
        r#"{"save.leanctx":8300,"save.leanctx.share":63,"context.hp":42,
            "act.subagents":[{"name":"hook events","time":133}],"git.branch":{"text":"main","url":null}}"#,
    );
    let m = Scope::new(Some(&game()), None, None, &values, 0.0, 0.0);
    eqv!(
        gv(&m, "save.leanctx"),
        Value::Num(8300.0),
        "$save.leanctx is the count"
    );
    eqv!(
        gv(&m, "save.leanctx.share"),
        Value::Num(63.0),
        "$save.leanctx.share is the percent"
    );
    eqv!(
        gv(&m, "act.subagents.0.time"),
        Value::Num(133.0),
        "fields and list indexes read into a value"
    );
    eqv!(
        gv(&m, "git.branch.text"),
        s("main"),
        "a field of a linked text"
    );
    let (found, v) = get(&m, "ratelimit.5h");
    assert!(
        found && matches!(v, Value::Null),
        "an absent metric is known but null"
    );
    assert!(!get(&m, "nosuch").0, "an unknown name is not found");
    assert_eq!(m.type_of(&["save.leanctx.share".into()]), Some("percent"));
    assert_eq!(m.type_of(&["save.leanctx".into()]), Some("count"));
    assert_eq!(
        m.type_of(&["git.branch".into(), "text".into()]),
        None,
        "typeOf names a whole metric's semantic type"
    );
    let item = Scope::new(
        Some(&obj(r#"{"item":null}"#)),
        None,
        None,
        &Obj::new(),
        0.0,
        0.0,
    )
    .child(Some(&obj(r#"{"it":{"time":12}}"#)));
    eqv!(
        gv(&item, "it.time"),
        Value::Num(12.0),
        "a table variable's fields are read the same way"
    );
    let health = Scope::new(
        Some(&obj(r#"{"health":"= 100 - $context.hp"}"#)),
        None,
        None,
        &values,
        0.0,
        0.0,
    );
    let e = compile("$health", false).unwrap();
    eqv!(
        evaluate(&e, &*health).0,
        Value::Num(58.0),
        "a variable built from a metric"
    );
    let t = Scope::new(None, None, None, &Obj::new(), 12.5, 4.0);
    eqv!(gv(&t, "now"), Value::Num(12.5));
    eqv!(gv(&t, "tick"), Value::Num(4.0), "$now and $tick");
}

#[test]
fn the_loaders_checks() {
    let table = json_parse(
        r##"{"context":"#fff","ok_name":"= 1 +","now":3,"bad-name":1,"fine":"$good","width_ref":"= $width"}"##,
    )
    .unwrap();
    let probs = check_vars(&table, "the game").unwrap();
    let names: Vec<String> = probs.iter().filter_map(|p| p.name.clone()).collect();
    let has = |n: &str| names.iter().any(|x| x == n);
    assert!(
        has("context"),
        "a variable named like a catalogue id's group is reported"
    );
    assert!(
        has("ok_name"),
        "a variable whose expression does not parse is reported"
    );
    assert!(has("now"), "a built-in name is reported");
    assert!(
        has("bad-name"),
        "a name that is not a variable name is reported"
    );
    assert!(has("width_ref"), "$width in a variable is reported");
    assert!(!has("fine"), "a valid variable is not reported");
    assert_eq!(
        check_vars(&Value::Null, "skin doom").unwrap().len(),
        0,
        "a missing table is fine"
    );
    assert_eq!(
        check_vars(&json_parse("[1]").unwrap(), "skin doom")
            .unwrap()
            .len(),
        1,
        "a list is not"
    );
}
