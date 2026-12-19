//! The skin loader: one file, named skin entries, inline nodes, shared ids with their own placement
//! paths, references with variables, repeat, and reports that never stop the rest of the skin from
//! loading. Ported from test/layout/load.test.mjs. The JavaScript's frozen-result check has no
//! counterpart: a loaded file is shared behind `Rc` and cannot be changed.

mod common;

use std::rc::Rc;
use std::time::Instant;

use common::{Opts, TestHost, build, draw};
use gamebar_core::js::{Value, json_parse};
use gamebar_core::nodes::{Holds, KINDS, Kind, kind_of};
use gamebar_core::skin::load::{
    MAX_BUILT, MAX_DEPTH, MAX_DRAWN, Node, ParamDef, SkinCache, SkinFile, build_skin_file,
    game_style,
};
use gamebar_core::skin::toml_doc::parse_toml;

fn causes(f: &SkinFile) -> Vec<String> {
    f.warnings.iter().map(|w| w.cause.clone()).collect()
}

fn has(f: &SkinFile, cause: &str) -> bool {
    f.warnings.iter().any(|w| w.cause == cause)
}

fn lit<'a>(n: &'a Node, name: &str) -> &'a Value {
    match n.param(name) {
        Some(ParamDef::Lit(v)) => v,
        other => panic!("{} has no literal {name}: {other:?}", n.id),
    }
}

fn lit_str<'a>(n: &'a Node, name: &str) -> &'a str {
    lit(n, name).as_str().unwrap_or("")
}

fn place<'a>(n: &'a Node, name: &str) -> &'a Node {
    &n.places
        .iter()
        .find(|(k, _)| k == name)
        .expect("the place")
        .1
}

fn fixture(host: &TestHost) -> String {
    let root = host.paths.cwd.clone();
    host.paths.join(&[
        &root,
        "crates",
        "gamebar-core",
        "tests",
        "fixtures",
        "skins-v2",
        "basic.toml",
    ])
}

fn entry_names(f: &SkinFile) -> String {
    f.entries
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn a_file_with_several_skin_entries() {
    let mut host = TestHost::new();
    let mut cache = SkinCache::new();
    let file = fixture(&host);
    let f = cache.load(&mut host, &file);
    let msgs: Vec<&str> = f.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(
        msgs.is_empty(),
        "the fixture loads without warnings: {msgs:?}"
    );
    assert_eq!(
        entry_names(&f),
        "wide,narrow,slots",
        "every [skin.<name>] is an entry"
    );
    assert_eq!(f.entry("wide").unwrap().root.id, "bar");
    assert_eq!(
        f.entry("narrow").unwrap().root.id,
        "line",
        "each entry has its root"
    );
    let nv = f.entry("narrow").unwrap().vars.as_ref().unwrap();
    assert_eq!(
        nv.at("accent").as_str(),
        Some("#00ff00"),
        "an entry keeps its own vars"
    );
    assert!(
        Rc::ptr_eq(&cache.load(&mut host, &file), &f),
        "a file is loaded once and cached"
    );
}

#[test]
fn an_edited_file_is_read_again() {
    let mut host = TestHost::new();
    let mut cache = SkinCache::new();
    let file = host.at(&["edited.toml"]);
    host.put(
        &file,
        "version = 2\n[skin.first]\nroot = \"a\"\n[element.a]\nkind = \"label\"\ntext = \"one\"\n",
    );
    let before = cache.load(&mut host, &file);
    // The same size, so only the time tells the edit apart.
    host.put(
        &file,
        "version = 2\n[skin.other]\nroot = \"a\"\n[element.a]\nkind = \"label\"\ntext = \"two\"\n",
    );
    let after = cache.load(&mut host, &file);
    assert!(!Rc::ptr_eq(&before, &after));
    assert_eq!(
        entry_names(&after),
        "other",
        "the next load after an edit returns the new tree"
    );
    assert_eq!(lit_str(&after.entry("other").unwrap().root, "text"), "two");
    assert!(
        Rc::ptr_eq(&cache.load(&mut host, &file), &after),
        "and caches it in turn"
    );
}

#[test]
fn inline_nodes_references_and_shared_ids() {
    let mut host = TestHost::new();
    let mut cache = SkinCache::new();
    let file = fixture(&host);
    let f = cache.load(&mut host, &file);
    let wide = &f.entry("wide").unwrap().root;
    let tall = &wide.cases[0].node;
    assert_eq!(tall.kind.name, "anchor");
    let center = place(tall, "center");
    assert_eq!(center.id, "tall.1");
    assert_eq!(
        lit_str(center, "text"),
        "@@",
        "an inline child gets the id parent.1 and validates"
    );
    let right = place(tall, "right");
    assert_eq!(right.id, "panel");
    assert_eq!(
        right.vars.as_ref().unwrap().at("accent").as_str(),
        Some("#b03020"),
        "{{ ref, vars }} places an element with its variables"
    );
    match right.param("fill") {
        Some(ParamDef::Expr(e)) => {
            assert_eq!(e.source, "$panel", "a \"$name\" parameter is compiled")
        }
        other => panic!("fill is not an expression: {other:?}"),
    }
    let side_panel = &place(tall, "left").children[1];
    assert_eq!(side_panel.id, "panel");
    assert!(
        side_panel.vars.is_none(),
        "the same element placed elsewhere has no reference variables"
    );
    assert_eq!(side_panel.path, "bar/tall/side/panel");
    assert_eq!(
        right.path, "bar/tall/panel",
        "each placement has its own path"
    );
    let line_case = &wide.cases[1].node;
    let line_in_panel = &side_panel.children[0];
    assert_eq!(line_case.path, "bar/line");
    assert_eq!(
        line_in_panel.path, "bar/tall/side/panel/line",
        "a shared element appears in both"
    );
    assert!(
        wide.cases[0].when.is_some() && wide.cases[1].when.is_none(),
        "a case without when is the else"
    );
    assert_eq!(
        lit_str(&line_case.children[0], "text"),
        "multi-line inline table",
        "a multi-line inline table parses (TOML 1.1)"
    );
}

#[test]
fn repeat() {
    let mut host = TestHost::new();
    let mut cache = SkinCache::new();
    let file = fixture(&host);
    let f = cache.load(&mut host, &file);
    let slots = &f.entry("slots").unwrap().root.children;
    let ids: Vec<&str> = slots.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        ["slot-a", "slot-b", "slot-c"],
        "a repeat of three items yields three nodes"
    );
    let texts: String = slots
        .iter()
        .map(|s| lit_str(&s.children[0], "text"))
        .collect();
    assert_eq!(texts, "ABC", "each copy fills its {{placeholders}}");
    assert_eq!(lit(&slots[1], "priority").as_num(), Some(2.0));
    assert_eq!(
        slots[1].path, "hotbar/slot-b",
        "each copy keeps the template's settings and has its own path"
    );
}

#[test]
fn reports() {
    let mut host = TestHost::new();
    let missing = build(
        &host,
        "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"list\"\nchildren = [\"ghost\", { kind = \"label\", text = \"x\" }]",
    );
    assert!(has(&missing, "missing-child"));
    assert_eq!(
        missing.entry("s").unwrap().root.children.len(),
        1,
        "a missing id is reported and skipped"
    );
    let each = build(
        &host,
        "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"list\"\nchildren = [{ kind = \"each\", metric = \"act.subagents\" }]",
    );
    assert!(
        has(&each, "unavailable") && !has(&each, "unknown-kind"),
        "kind each is not available"
    );
    let unknown_kind = build(
        &host,
        "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"list\"\nchildren = [{ kind = \"frobnicate\" }]",
    );
    assert!(
        has(&unknown_kind, "unknown-kind"),
        "an unknown kind is reported"
    );
    let old_data = parse_toml("root = \"a\"\n[element.a]\nkind = \"row\"").unwrap();
    let old = build_skin_file(&host, &old_data, Some("old.toml")).unwrap();
    assert!(
        has(&old, "old-format") && old.entries.is_empty(),
        "a file without version = 2 is not loaded"
    );
    let cyc = build(
        &host,
        "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"list\"\nchildren = [\"b\"]\n[element.b]\nkind = \"list\"\nchildren = [\"a\"]",
    );
    assert!(has(&cyc, "cycle"), "a cycle is reported and cut");
    let params = build(
        &host,
        "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"list\"\nfrobs = 1\ngap = \"wide\"\njoined = true\nalign = \"= 1 +\"\nwidth = \"= $context.hp\"\nmin_width = \"= $width\"",
    );
    assert!(has(&params, "unknown-param") && has(&params, "invalid-param"));
    let w = |f: &SkinFile, cause: &str, subject: &str| {
        f.warnings
            .iter()
            .any(|x| x.cause == cause && x.subject.as_deref() == Some(subject))
    };
    assert!(
        w(&params, "unavailable", "joined"),
        "a reserved parameter is not available"
    );
    let block = build(
        &host,
        "[skin.s]\nroot = \"r\"\n[element.r]\nkind = \"list\"\nchildren = [\"a\", \"g\"]\n[element.a]\nkind = \"box\"\nborder = \"block\"\n[element.g]\nkind = \"grid\"\nlines = \"block\"",
    );
    assert!(
        w(&block, "unavailable", "border") && w(&block, "unavailable", "lines"),
        "line set block is reserved"
    );
    let light = build(
        &host,
        "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"box\"\nborder = \"light\"",
    );
    assert!(
        !has(&light, "unavailable"),
        "a line set it draws is not reported"
    );
    assert!(
        params.warnings.iter().any(|x| x.cause == "bad-expression"
            && x.element.as_deref() == Some("a")
            && x.subject.as_deref() == Some("align")),
        "an expression that does not parse names the element and the parameter"
    );
    assert!(
        w(&params, "jumping-param", "width"),
        "a size read from a metric is reported"
    );
    assert!(
        w(&params, "room-outside-switch", "min_width"),
        "$width outside a switch condition"
    );
    assert_eq!(
        lit(&params.entry("s").unwrap().root, "gap").as_num(),
        Some(0.0),
        "an invalid param keeps its default"
    );
    let metric = build(
        &host,
        "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"label\"\nmetric = \"no.such\"",
    );
    assert!(has(&metric, "unknown-metric") || has(&metric, "unknown-param"));
    let vars = build(
        &host,
        "[skin.s]\nroot = \"a\"\nvars = { context = \"#fff\" }\n[element.a]\nkind = \"list\"",
    );
    assert!(
        has(&vars, "bad-vars"),
        "a skin variable named like a metric is reported"
    );
    let before = build(
        &host,
        "[skin.s]\nroot = \"a\"\nbefore = \"g:x.js\"\n[element.a]\nkind = \"list\"",
    );
    assert!(
        has(&before, "unavailable"),
        "a before script is not available"
    );
    let empty =
        build_skin_file(&host, &parse_toml("version = 2").unwrap(), Some("e.toml")).unwrap();
    assert!(has(&empty, "no-skin"), "a file without skins is reported");
    let mut cache = SkinCache::new();
    let gone = host.at(&["no-such-file.toml"]);
    let unreadable = cache.load(&mut host, &gone);
    assert!(
        has(&unreadable, "unreadable"),
        "a missing file is reported: {:?}",
        causes(&unreadable)
    );
}

/// Each level places the next one three times: 3^depth nodes at the bottom level.
fn fan(host: &TestHost, depth: usize) -> SkinFile {
    let mut t = String::from(
        "[skin.s]\nroot = \"l0\"\n[skin.small]\nroot = \"x\"\n[element.x]\nkind = \"label\"\ntext = \"ok\"\n",
    );
    for i in 0..depth {
        let n = i + 1;
        t += &format!(
            "[element.l{i}]\nkind = \"list\"\nchildren = [\"l{n}\", \"l{n}\", \"l{n}\"]\n"
        );
    }
    t += &format!("[element.l{depth}]\nkind = \"label\"\ntext = \"x\"\n");
    build(host, &t)
}

fn count(n: &Node) -> usize {
    1 + n.children.iter().map(count).sum::<usize>()
}

#[test]
fn a_fan_out_of_references() {
    let host = TestHost::new();
    let fits = fan(&host, 5);
    let s = fits.entry("s").expect("the entry");
    assert_eq!(
        count(&s.root),
        364,
        "a fan-out under the cap ({MAX_BUILT}) builds every placement"
    );
    assert!(!has(&fits, "too-many-nodes"));
    assert_eq!(
        (s.built, s.drawn),
        (364, 364),
        "an entry carries its counts"
    );
    let t = Instant::now();
    let huge = fan(&host, 14);
    let took = t.elapsed().as_millis();
    assert!(huge.entry("s").is_none());
    assert_eq!(
        causes(&huge)
            .iter()
            .filter(|c| *c == "too-many-nodes")
            .count(),
        1,
        "{:?}",
        causes(&huge)
    );
    assert!(
        !has(&huge, "no-root"),
        "and is not also reported as a lost root"
    );
    // 3^14 nodes would take minutes; the bound is looser than the JavaScript's 1000 ms because a
    // debug build is unoptimized and shares the machine with the other tests.
    assert!(
        took < 5000,
        "and stops at the cap instead of building it ({took} ms)"
    );
    assert_eq!(
        huge.entry("small").unwrap().root.id,
        "x",
        "the file's other entries still load"
    );
}

/// A file with an entry before and after `middle`'s entry: `[skin.first]`, `[skin.middle]`,
/// `[skin.last]`, and `elements` besides the small one the outer entries draw.
fn around(host: &TestHost, middle_root: &str, elements: &str) -> SkinFile {
    let t = format!(
        "[skin.first]\nroot = \"x\"\n[skin.middle]\nroot = \"{middle_root}\"\n\
         [skin.last]\nroot = \"x\"\n[element.x]\nkind = \"label\"\ntext = \"ok\"\n{elements}"
    );
    build(host, &t)
}

fn bytes_tripped(f: &SkinFile) -> Vec<String> {
    f.warnings
        .iter()
        .filter(|w| w.cause == "too-many-nodes")
        .map(|w| w.message.clone())
        .collect()
}

/// A list placing `big` `n` times, `big` a label whose text is `size` bytes long.
fn placed(n: usize, size: usize) -> String {
    let refs = vec!["\"big\""; n].join(", ");
    format!(
        "[element.wide]\nkind = \"list\"\nchildren = [{refs}]\n\
         [element.big]\nkind = \"label\"\ntext = \"{}\"\n",
        "x".repeat(size)
    )
}

#[test]
fn what_a_file_copies_while_it_builds_is_bounded() {
    let host = TestHost::new();
    let skipped = |f: &SkinFile, what: &str| {
        assert!(
            f.entry("first").is_some(),
            "{what}: an entry built before still loads"
        );
        assert!(f.entry("middle").is_none(), "{what}: the entry is skipped");
        assert!(
            f.entry("last").is_none(),
            "{what}: and so is every later entry"
        );
        assert_eq!(
            bytes_tripped(f),
            [
                "skin \"t.toml\" skin \"middle\" builds more than 16 MiB of nodes; skipped",
                "skin \"t.toml\" skin \"last\" builds more than 16 MiB of nodes; skipped",
            ],
            "{what}"
        );
    };

    // References that fan out three ways, eight levels deep, under ids 2,000 bytes long: 9,841
    // nodes, under the node cap, whose paths alone would take about 120 MB.
    let id = |i: usize| format!("l{i}{}", "x".repeat(2000));
    let mut fan = String::new();
    for i in 0..8 {
        let n = id(i + 1);
        fan += &format!(
            "[element.{}]\nkind = \"list\"\nchildren = [\"{n}\", \"{n}\", \"{n}\"]\n",
            id(i)
        );
    }
    fan += &format!("[element.{}]\nkind = \"label\"\ntext = \"x\"\n", id(8));
    let t = Instant::now();
    let f = around(&host, &id(0), &fan);
    skipped(&f, "long ids");
    let took = t.elapsed().as_millis();
    assert!(took < 5000, "and the build stops at the meter ({took} ms)");

    // A 16 KiB text placed 1,100 times.
    skipped(
        &around(&host, "wide", &placed(1100, 16 << 10)),
        "a large literal",
    );

    // A repeat of 300 copies of a template holding a 64 KiB text.
    let items = (0..300).map(|_| "{}").collect::<Vec<_>>().join(", ");
    let repeat = format!(
        "[element.wide]\nkind = \"list\"\n\
         children = [{{ kind = \"repeat\", template = \"big\", items = [{items}] }}]\n\
         [element.big]\nkind = \"label\"\ntext = \"{}\"\n",
        "x".repeat(64 << 10)
    );
    skipped(&around(&host, "wide", &repeat), "a wide repeat");
}

#[test]
fn a_file_just_under_the_byte_meter_loads() {
    let host = TestHost::new();
    // 900 placements of a 16 KiB text: about 15 MiB.
    let f = around(&host, "wide", &placed(900, 16 << 10));
    assert!(bytes_tripped(&f).is_empty(), "{:?}", bytes_tripped(&f));
    assert_eq!(
        f.entry("middle").expect("the entry").root.children.len(),
        900
    );
    assert!(f.entry("last").is_some());
}

#[test]
fn a_repeat_copy_is_charged_as_filled_before_it_is_filled() {
    let host = TestHost::new();
    // A 900 KB template of 300,000 placeholders and an item 4 KiB long would fill to 1.2 GB.
    let repeat = format!(
        "[element.wide]\nkind = \"list\"\n\
         children = [{{ kind = \"repeat\", template = \"big\", items = [{{ x = \"{}\" }}] }}]\n\
         [element.big]\nkind = \"label\"\ntext = \"{}\"\n",
        "y".repeat(4 << 10),
        "{x}".repeat(300_000)
    );
    let t = Instant::now();
    let f = around(&host, "wide", &repeat);
    let took = t.elapsed().as_millis();
    assert!(f.entry("middle").is_none());
    assert_eq!(bytes_tripped(&f).len(), 2, "{:?}", bytes_tripped(&f));
    assert!(took < 2000, "and the copy is never made ({took} ms)");
}

#[test]
fn an_entry_past_both_caps_keeps_the_node_cap_warning() {
    let host = TestHost::new();
    // 45,000 copies of a 200-byte text: past the node cap at about 12 MB, then the meter.
    let items = vec!["{}"; 45_000].join(", ");
    let repeat = format!(
        "[element.wide]\nkind = \"list\"\n\
         children = [{{ kind = \"repeat\", template = \"big\", items = [{items}] }}]\n\
         [element.big]\nkind = \"label\"\ntext = \"{}\"\n",
        "x".repeat(200)
    );
    let f = around(&host, "wide", &repeat);
    assert_eq!(
        bytes_tripped(&f),
        [
            "skin \"t.toml\" skin \"middle\" places its elements more than 20000 times; skipped",
            "skin \"t.toml\" skin \"last\" builds more than 16 MiB of nodes; skipped",
        ]
    );
}

#[test]
fn what_a_render_can_draw() {
    let mut host = TestHost::new();
    // A row of 699 labels: 700 nodes. A switch of four such rows builds 2801 nodes and draws 701.
    let leaves = vec!["\"leaf\""; 699].join(", ");
    let row = format!(
        "[element.row]\nkind = \"list\"\nchildren = [{leaves}]\n[element.leaf]\nkind = \"label\"\ntext = \"x\"\n"
    );
    let alts = build(
        &host,
        &format!(
            "[skin.s]\nroot = \"sw\"\n[element.sw]\nkind = \"switch\"\nchildren = [\"row\", \"row\", \"row\", \"row\"]\n{row}"
        ),
    );
    let s = alts.entry("s").expect("the switch loads");
    assert_eq!((s.built, s.drawn), (2801, 701));
    assert!(alts.warnings.is_empty());
    let wide = build(
        &host,
        &format!(
            "[skin.s]\nroot = \"all\"\n[element.all]\nkind = \"list\"\nchildren = [\"row\", \"row\", \"row\"]\n{row}"
        ),
    );
    assert!(wide.entry("s").is_none());
    assert_eq!(causes(&wide), ["too-large"]);
    let m = &wide.warnings[0].message;
    assert!(
        m.contains("2101") && m.contains(&MAX_DRAWN.to_string()),
        "{m}"
    );
    let root = host.paths.cwd.clone();
    let doom_file = host.paths.join(&[&root, "games", "doom", "doom.toml"]);
    let doom = SkinCache::new().load(&mut host, &doom_file);
    let d = doom.entry("doom").expect("the doom entry");
    assert_eq!(d.built, 145, "DOOM's tall bar builds 145 nodes");
    assert!(
        d.drawn < 145,
        "and draws fewer, one size at a time ({})",
        d.drawn
    );
}

#[test]
fn the_games_style() {
    let host = TestHost::new();
    let vars = json_parse(r##"{"panel":"#1c2036","context":1}"##).unwrap();
    let lines = json_parse(r#"{"stone":"ABCDEFGHIJK","bad":"xy"}"#).unwrap();
    let style = game_style(&host, &vars, &lines, Some("game.toml")).unwrap();
    assert_eq!(style.vars.at("panel").as_str(), Some("#1c2036"));
    assert_eq!(style.lines.at("stone").as_str(), Some("ABCDEFGHIJK"));
    assert!(
        !style.lines.has("bad"),
        "vars and 11-character line sets are read"
    );
    let n = style
        .warnings
        .iter()
        .filter(|w| w.cause == "bad-vars" || w.cause == "invalid-key")
        .count();
    assert_eq!(n, 2, "a bad variable and a bad line set are reported");
}

// ---- how deep a tree may nest -------------------------------------------------------------------

/// 64 calls around 936 additions: the costliest expression the parser accepts (it gives "937").
fn costliest() -> String {
    format!(
        "=format({}{}1{}",
        "min(".repeat(63),
        "1+".repeat(936),
        ")".repeat(64)
    )
}

/// A container of `kind` holding `child` (an element id in quotes, or an inline table), the way
/// the registry says the kind holds its nodes. A kind that holds them some new way does not
/// compile here until it is added.
fn holder(kind: &Kind, child: &str) -> String {
    let name = kind.name;
    match kind.holds {
        Holds::Children => format!("kind = \"{name}\"\nchildren = [{child}]"),
        Holds::Places => {
            // The centre where there is one: an anchor measures what its side places hold more
            // than once, so a chain through them takes time exponential in its depth.
            let places: Vec<&str> = kind
                .params
                .iter()
                .filter(|(_, p)| p.ty == "node")
                .map(|(k, _)| *k)
                .collect();
            let place = places
                .iter()
                .find(|p| **p == "center")
                .or(places.first())
                .unwrap_or_else(|| panic!("{name} has no place"));
            format!("kind = \"{name}\"\n{place} = {child}")
        }
        Holds::Cases => format!("kind = \"{name}\"\ncases = [{{ node = {child} }}]"),
        Holds::Nothing => panic!("{name} holds nothing"),
    }
}

/// Skin `s`: a chain of `containers` containers of `kind`, each holding the next by reference,
/// around a label showing `text`, so `containers + 1` nodes deep.
fn chain(kind: &str, containers: usize, text: &str) -> String {
    chain_to(
        kind_of(kind).expect("a kind"),
        containers,
        &format!("text = \"{text}\"\n"),
    )
}

/// Skin `s`: a chain of `containers` containers of `kind` around a label given by `label` (its
/// parameters and anything after them in the file).
fn chain_to(kind: &Kind, containers: usize, label: &str) -> String {
    let mut t = String::from("[skin.s]\nroot = \"e0\"\n");
    for i in 0..containers {
        let child = format!("\"e{}\"", i + 1);
        t.push_str(&format!("[element.e{i}]\n{}\n", holder(kind, &child)));
    }
    t.push_str(&format!(
        "[element.e{containers}]\nkind = \"label\"\n{label}"
    ));
    t
}

/// A label's vars: v0 = "= $v1" through v135 = "= $v136" and v136 = 1, the longest chain the
/// stack budget reads through.
fn longest_chain() -> String {
    let mut t = String::from("[element.LABEL.vars]\n");
    for i in 0..136 {
        t.push_str(&format!("v{i} = \"= $v{}\"\n", i + 1));
    }
    t.push_str("v136 = 1\n");
    t
}

/// A label's vars: y0 a list 78 levels deep around 1, and y1 to y4 each a list 78 levels deep
/// around the one before. Read whole, y4 nests nearly as deep as the stack budget lets a value
/// nest (a level past it is null), and checking the vars walks lists nearly as deep as TOML
/// reads.
fn deepest_values() -> String {
    let list = |leaf: &str| format!("{}{leaf}{}", "[".repeat(78), "]".repeat(78));
    let mut t = format!("[element.LABEL.vars]\ny0 = {}\n", list("1"));
    for i in 1..5 {
        t.push_str(&format!("y{i} = {}\n", list(&format!("\"= $y{}\"", i - 1))));
    }
    t
}

/// `levels` anchors nested inline around `inner`.
fn anchors(levels: usize, inner: &str) -> String {
    let mut n = inner.to_string();
    for _ in 0..levels {
        n = format!("{{ kind = \"anchor\", center = {n} }}");
    }
    n
}

/// Whether a skin file fails as 3.x failed one that ran its stack out: the whole file, with the
/// RangeError's message, never a crash.
fn too_deep(host: &TestHost, toml: &str) -> bool {
    let data = parse_toml(&format!("version = 2\n{toml}")).expect("valid TOML");
    matches!(
        build_skin_file(host, &data, Some("t.toml")),
        Err(e) if e == "Maximum call stack size exceeded"
    )
}

#[test]
fn a_tree_nests_up_to_the_depth_limit_and_no_further() {
    // MAX_DEPTH nodes on the path load, and the whole pipeline (build, resolve, fit, draw, drop)
    // takes them with the costliest the deepest node can be: the costliest expression, the
    // longest variable chain, and a variable's value nested as deep as the budget lets it, walked
    // as text and as the JSON of a report. For every container kind, on the guard stack, so a
    // change that eats the stack's margin fails here.
    common::on_guard_stack(|| {
        let mut host = TestHost::new();
        let label = |text: &str, vars: &str| format!("text = \"{text}\"\n{vars}");
        let cases = [
            (label(&costliest(), ""), Some("937")),
            (label("= $v0 || ''", &longest_chain()), Some("1")),
            (label("= $y4 || 'x'", &deepest_values()), Some("x")),
            (label("= $y4", &deepest_values()), None),
        ];
        for kind in KINDS.iter().filter(|k| k.container) {
            let name = kind.name;
            for (leaf, shows) in &cases {
                let leaf = leaf.replace("LABEL", &format!("e{}", MAX_DEPTH - 1));
                let f = build(&host, &chain_to(kind, MAX_DEPTH - 1, &leaf));
                let d = draw(&mut host, &f, "s", Opts::default());
                assert!(f.warnings.is_empty(), "{name}: {:?}", causes(&f));
                let reported: Vec<&str> = d.reports.iter().map(|r| r.cause.as_str()).collect();
                match shows {
                    Some(text) => {
                        assert!(reported.is_empty(), "{name}: {reported:?}");
                        assert!(
                            d.text.iter().any(|l| l.contains(text)),
                            "{name}: {:?}",
                            d.text
                        );
                    }
                    // A list is no text: the label keeps its default, and the report shows the
                    // value as JSON, 353 lists deep with null innermost (DEEPEST_VALUE, 364,
                    // less the evaluations of the four links that hold the budget meanwhile).
                    None => {
                        assert_eq!(reported, ["invalid-param"], "{name}");
                        let json = &d.reports[0].message;
                        let at = json.find('[').expect("a list");
                        let levels = json[at..].bytes().take_while(|&b| b == b'[').count();
                        assert_eq!(levels, 353, "{name}");
                        assert!(json[at + levels..].starts_with("null]"), "{name}");
                    }
                }
                drop(d);
                drop(f);
            }
            assert!(
                too_deep(&host, &chain(name, MAX_DEPTH, "x")),
                "{name}: one node past the limit"
            );
        }
    });
}

#[test]
fn a_chain_of_100000_references_fails_its_file_not_the_process() {
    let host = TestHost::new();
    assert!(too_deep(&host, &chain("list", 100_000, "x")));
}

#[test]
fn every_way_of_placing_a_node_counts_toward_the_depth_limit() {
    let host = TestHost::new();
    let label = "{ kind = \"label\", text = \"x\" }";
    // Inline nodes.
    let inline = |levels: usize| format!("[skin.s]\nroot = {}\n", anchors(levels, label));
    assert!(build(&host, &inline(MAX_DEPTH - 1)).entry("s").is_some());
    assert!(too_deep(&host, &inline(MAX_DEPTH)));
    // Inline nodes inside referenced elements add up with the references around them.
    let half = MAX_DEPTH / 2;
    let split = |inner: usize| {
        format!(
            "[skin.s]\nroot = \"a\"\n[element.a]\nkind = \"anchor\"\ncenter = {}\n\
             [element.b]\nkind = \"anchor\"\ncenter = {}\n",
            anchors(half - 1, "\"b\""),
            anchors(inner, label)
        )
    };
    assert!(build(&host, &split(half - 2)).entry("s").is_some());
    assert!(too_deep(&host, &split(half - 1)));
    // Copies of a repeat.
    let repeats = |containers: usize| {
        let mut t = String::from("[skin.s]\nroot = \"e0\"\n");
        for i in 0..containers {
            t.push_str(&format!(
                "[element.e{i}]\nkind = \"list\"\nchildren = [{{ kind = \"repeat\", template = \"e{}\", items = [{{}}] }}]\n",
                i + 1
            ));
        }
        t.push_str(&format!(
            "[element.e{containers}]\nkind = \"label\"\ntext = \"x\"\n"
        ));
        t
    };
    let f = build(&host, &repeats(MAX_DEPTH - 1));
    assert!(f.entry("s").is_some(), "{:?}", causes(&f));
    assert!(too_deep(&host, &repeats(MAX_DEPTH)));
}

#[test]
fn a_tree_too_deep_fails_its_whole_file_as_3x_did() {
    let mut host = TestHost::new();
    let file = host.at(&["deep.toml"]);
    let shallow = "[skin.ok]\nroot = { kind = \"label\", text = \"x\" }\n";
    host.put(
        &file,
        &format!("version = 2\n{shallow}{}", chain("list", MAX_DEPTH, "x")),
    );
    let f = SkinCache::new().load(&mut host, &file);
    assert!(
        f.entries.is_empty(),
        "no entry, not even the shallow one: the default skin is drawn"
    );
    assert_eq!(causes(&f), ["parse-error"]);
    assert_eq!(
        f.warnings[0].message,
        "skin \"deep.toml\" does not parse: Maximum call stack size exceeded"
    );
    assert_eq!(f.warnings[0].key, format!("{file}||parse-error|"));
    // A variable's lists and tables nest no deeper than the TOML parser reads.
    let vars = format!(
        "version = 2\n[skin.s]\nroot = \"l\"\nvars = {{ v = {}1{} }}\n",
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    assert!(parse_toml(&vars).is_err());
}
