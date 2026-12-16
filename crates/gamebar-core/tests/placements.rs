//! The placements table of a skin entry: which surface each part of a skin is drawn on, what a skin
//! without one resolves to, and how a table that does not hold is reported and falls back.

mod common;

use common::{TestHost, build, load, strip};
use gamebar_core::dirs::user_dir;
use gamebar_core::games::Registry;
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::render::{RenderOptions, Scripts, WarningStore, render_session};
use gamebar_core::select::{find_skin, placements_of, select_placements};
use gamebar_core::skin::load::{Node, SkinCache, SkinFile};
use gamebar_core::skin::placements::{MAX_FPS, Placement, Placements, Surface};
use gamebar_core::skin::toml_doc::parse_toml;
use gamebar_core::skin_assets::entry_of;

/// A small tree: `bar` switches between a six-row `tall` (with `portrait` in it) and a one-row
/// `line`; `spare` is an element of the file that no entry places.
const TREE: &str = r#"
[element.bar]
kind = "switch"
children = ["tall", "line"]

[element.tall]
kind = "list"
direction = "vertical"
children = ["portrait", "r2", "r3", "r4", "r5", "r6"]

[element.portrait]
kind = "label"
text = "face"

[element.r2]
kind = "label"
text = "2"

[element.r3]
kind = "label"
text = "3"

[element.r4]
kind = "label"
text = "4"

[element.r5]
kind = "label"
text = "5"

[element.r6]
kind = "label"
text = "6"

[element.line]
kind = "label"
text = "line"

[element.spare]
kind = "label"
text = "spare"
"#;

/// A file with the entry `s` rooted at `bar` and `placements` (TOML for the table's body, empty
/// for none), over TREE.
fn skin(placements: &str) -> String {
    let table = if placements.is_empty() {
        String::new()
    } else {
        format!("\n[skin.s.placements]\n{placements}\n")
    };
    format!("[skin.s]\nroot = \"bar\"\n{table}{TREE}")
}

fn causes(f: &SkinFile) -> Vec<String> {
    f.warnings.iter().map(|w| w.cause.clone()).collect()
}

fn placements(f: &SkinFile, name: &str) -> Placements {
    f.entry(name).expect("the entry").placements.clone()
}

fn surfaces(p: &Placements) -> Vec<Surface> {
    p.all().iter().map(|p| p.surface).collect()
}

/// The entry `s` was rejected for its placements with exactly `cause` (one warning or more of it,
/// nothing else), and a skin drawing it draws nothing of it.
fn rejected(f: &SkinFile, cause: &str) {
    assert!(f.entry("s").is_none(), "the entry is skipped");
    assert_eq!(f.rejected, vec![("s".to_string(), 0)]);
    assert!(f.choose(&["s"]).is_none(), "no entry is drawn for it");
    let cs = causes(f);
    assert!(!cs.is_empty() && cs.iter().all(|c| c == cause), "{cs:?}");
    for w in &f.warnings {
        assert!(w.message.ends_with("; skipped"), "{}", w.message);
        assert!(
            w.subject
                .as_deref()
                .unwrap_or("")
                .starts_with("skin.s.placements"),
            "{:?}",
            w.subject
        );
    }
}

/// `p` is the default: the whole tree of `root` under the prompt through the mod, uncapped.
fn assert_whole_tree(p: &Placements, root: &Node) {
    assert_eq!(
        p.all(),
        &[Placement {
            surface: Surface::UnderPromptMod,
            node: root.id.clone(),
            path: root.path.clone(),
            max_fps: None,
        }],
        "{}",
        root.id
    );
}

// ---- a skin without placements ------------------------------------------------------------------

#[test]
fn a_skin_without_placements_draws_its_whole_tree_under_the_prompt_through_the_mod() {
    let host = TestHost::new();
    let f = load(&host, &skin(""));
    let root = &f.entry("s").unwrap().root;
    let p = placements(&f, "s");
    assert_eq!(
        p.all(),
        &[Placement {
            surface: Surface::UnderPromptMod,
            node: "bar".into(),
            path: root.path.clone(),
            max_fps: None,
        }]
    );
    assert_eq!(p, Placements::whole_tree(root));
    assert_eq!(p.under_prompt(), p.get(Surface::UnderPromptMod));
    assert!(!p.uses_command());
}

#[test]
fn an_inline_root_and_an_empty_table_resolve_the_same_way() {
    let host = TestHost::new();
    let f = load(
        &host,
        "[skin.inline]\nroot = { kind = \"label\", text = \"x\" }\n\n\
         [skin.empty]\nroot = \"line\"\nplacements = {}\n\n\
         [element.line]\nkind = \"label\"\ntext = \"line\"\n",
    );
    let inline = placements(&f, "inline");
    assert_eq!(inline.all().len(), 1);
    assert_eq!(inline.all()[0].surface, Surface::UnderPromptMod);
    assert_eq!(inline.all()[0].node, "inline.root");
    let empty = placements(&f, "empty");
    assert_whole_tree(&empty, &f.entry("empty").unwrap().root);
    assert_eq!(empty.all()[0].node, "line");
}

#[test]
fn every_bundled_skin_resolves_to_its_whole_tree_under_the_prompt_through_the_mod() {
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).unwrap();
    let mut cache = SkinCache::new();
    let mut seen = 0;
    for b in reg.bundled_skins() {
        let skin = find_skin(&mut host, &reg, &b.skin.name).expect("the bundled skin");
        let Some(entry) = entry_of(&mut host, &mut cache, &skin) else {
            continue;
        };
        assert_whole_tree(&entry.placements, &entry.root);
        seen += 1;
    }
    assert!(seen >= 5, "the bundled skins were found ({seen})");
}

#[test]
fn no_bundled_skin_file_has_placement_keys_before_cutover() {
    // The 3.x loader reads these files until cutover and warns in its bar on an unknown key.
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).unwrap();
    let mut files: Vec<String> = reg
        .bundled_skins()
        .into_iter()
        .filter_map(|b| b.skin.file)
        .collect();
    files.sort();
    files.dedup();
    assert!(!files.is_empty());
    for file in files {
        let text = host.get(&file).expect("the bundled skin file reads");
        assert!(!text.contains("placements"), "{file}");
        let data = parse_toml(&text).expect("the bundled skin file parses");
        let Value::Obj(skins) = data.get("skin") else {
            panic!("{file} names no skin");
        };
        for (name, e) in skins.entries() {
            assert!(!e.get("placements").is_plain_object(), "{file}: {name}");
            assert!(e.get("placements").is_undefined(), "{file}: {name}");
        }
    }
}

// ---- a skin with placements ---------------------------------------------------------------------

#[test]
fn a_six_row_tree_on_the_command_and_a_part_in_the_band_resolve_to_those_two() {
    let host = TestHost::new();
    let f = load(
        &host,
        &skin(
            "under_prompt_command = \"bar\"\nabove_prompt = { node = \"portrait\", max_fps = 30 }",
        ),
    );
    let p = placements(&f, "s");
    assert_eq!(
        surfaces(&p),
        vec![Surface::UnderPromptCommand, Surface::AbovePrompt]
    );
    let command = p.get(Surface::UnderPromptCommand).unwrap();
    assert_eq!(command.node, "bar");
    assert_eq!(command.max_fps, None);
    assert_eq!(command.path, f.entry("s").unwrap().root.path);
    let band = p.get(Surface::AbovePrompt).unwrap();
    assert_eq!(band.node, "portrait");
    assert_eq!(band.max_fps, Some(30));
    assert!(band.path.ends_with("tall/portrait"), "{}", band.path);
    assert!(p.uses_command());
    assert_eq!(p.under_prompt(), Some(command));
    assert_eq!(p.get(Surface::UnderPromptMod), None);
}

#[test]
fn every_surface_resolves_in_one_order_whatever_the_table_order() {
    let host = TestHost::new();
    let f = load(
        &host,
        &skin(
            "underlay = \"r6\"\npane = { node = \"r5\" }\nabove_prompt = \"portrait\"\n\
             under_prompt_mod = \"line\"",
        ),
    );
    let p = placements(&f, "s");
    assert_eq!(
        surfaces(&p),
        vec![
            Surface::UnderPromptMod,
            Surface::AbovePrompt,
            Surface::Pane,
            Surface::Underlay
        ]
    );
    assert!(p.all().iter().all(|p| p.max_fps.is_none()));
    assert!(!p.uses_command());
    for s in Surface::ALL {
        assert_eq!(Surface::from_key(s.key()), Some(s));
    }
}

#[test]
fn each_under_prompt_surface_alone_is_accepted() {
    let host = TestHost::new();
    for s in [Surface::UnderPromptMod, Surface::UnderPromptCommand] {
        let f = load(&host, &skin(&format!("{} = \"bar\"", s.key())));
        assert_eq!(surfaces(&placements(&f, "s")), vec![s]);
    }
}

#[test]
fn a_skin_may_draw_nothing_under_the_prompt() {
    let host = TestHost::new();
    let f = load(&host, &skin("pane = \"bar\""));
    let p = placements(&f, "s");
    assert_eq!(surfaces(&p), vec![Surface::Pane]);
    assert_eq!(p.under_prompt(), None);
}

#[test]
fn the_root_itself_and_a_node_inside_a_switch_case_can_be_placed() {
    let host = TestHost::new();
    let f = load(
        &host,
        &skin("under_prompt_mod = \"bar\"\nunderlay = \"line\""),
    );
    let p = placements(&f, "s");
    let root = &f.entry("s").unwrap().root;
    assert_eq!(p.get(Surface::UnderPromptMod).unwrap().path, root.path);
    assert!(p.get(Surface::Underlay).unwrap().path.ends_with("/line"));
}

#[test]
fn a_cap_of_60_is_accepted_on_each_surface_that_takes_one() {
    let host = TestHost::new();
    assert_eq!(MAX_FPS, 60);
    for s in [Surface::AbovePrompt, Surface::Pane, Surface::Underlay] {
        let f = load(
            &host,
            &skin(&format!(
                "{} = {{ node = \"portrait\", max_fps = 60 }}",
                s.key()
            )),
        );
        assert_eq!(placements(&f, "s").get(s).unwrap().max_fps, Some(60));
        let f = load(
            &host,
            &skin(&format!(
                "{} = {{ node = \"portrait\", max_fps = 1 }}",
                s.key()
            )),
        );
        assert_eq!(placements(&f, "s").get(s).unwrap().max_fps, Some(1));
    }
}

// ---- which node an id names ----------------------------------------------------------------------

#[test]
fn a_node_only_in_an_anchor_place_can_be_placed() {
    let host = TestHost::new();
    let f = load(
        &host,
        "[skin.s]\nroot = \"a\"\nplacements = { pane = \"c\" }\n\n\
         [element.a]\nkind = \"anchor\"\nleft = \"l\"\ncenter = \"c\"\n\n\
         [element.l]\nkind = \"label\"\ntext = \"l\"\n\n\
         [element.c]\nkind = \"label\"\ntext = \"c\"\n",
    );
    let root = &f.entry("s").unwrap().root;
    let (_, c) = root
        .places
        .iter()
        .find(|(_, n)| n.id == "c")
        .expect("the place");
    let pane = placements(&f, "s").get(Surface::Pane).cloned().unwrap();
    assert_eq!(pane.node, "c");
    assert_eq!(pane.path, c.path);
}

#[test]
fn an_inline_node_is_placed_by_its_generated_id() {
    let host = TestHost::new();
    let f = load(
        &host,
        "[skin.s]\nroot = \"l\"\nplacements = { underlay = \"l.2\" }\n\n\
         [element.l]\nkind = \"list\"\ndirection = \"vertical\"\n\
         children = [{ kind = \"label\", text = \"one\" }, { kind = \"label\", text = \"two\" }]\n",
    );
    let second = &f.entry("s").unwrap().root.children[1];
    assert_eq!(second.id, "l.2");
    let underlay = placements(&f, "s").get(Surface::Underlay).cloned().unwrap();
    assert_eq!(underlay.node, "l.2");
    assert_eq!(underlay.path, second.path);
}

#[test]
fn an_element_placed_twice_resolves_to_its_first_place_depth_first() {
    // `x` is in the switch's first case and again after the switch (`list`), and in the anchor's
    // first place and again in the switch of its second (`anchor`).
    let host = TestHost::new();
    let f = load(
        &host,
        "[skin.list]\nroot = \"l\"\nplacements = { pane = \"x\" }\n\n\
         [skin.anchor]\nroot = \"a\"\nplacements = { pane = \"x\" }\n\n\
         [element.l]\nkind = \"list\"\ndirection = \"vertical\"\nchildren = [\"sw\", \"x\"]\n\n\
         [element.a]\nkind = \"anchor\"\nleft = \"x\"\ncenter = \"sw\"\n\n\
         [element.sw]\nkind = \"switch\"\nchildren = [\"x\", \"y\"]\n\n\
         [element.x]\nkind = \"label\"\ntext = \"x\"\n\n\
         [element.y]\nkind = \"label\"\ntext = \"y\"\n",
    );
    let list = &f.entry("list").unwrap().root;
    let in_case = &list.children[0].cases[0].node;
    assert_eq!(in_case.id, "x");
    assert_ne!(in_case.path, list.children[1].path);
    let pane = placements(&f, "list").get(Surface::Pane).cloned().unwrap();
    assert_eq!(pane.path, in_case.path);

    let anchor = &f.entry("anchor").unwrap().root;
    let (_, left) = anchor
        .places
        .iter()
        .find(|(k, _)| k == "left")
        .expect("the left place");
    assert_eq!(left.id, "x");
    let pane = placements(&f, "anchor")
        .get(Surface::Pane)
        .cloned()
        .unwrap();
    assert_eq!(pane.path, left.path);
}

// ---- a table that does not hold ----------------------------------------------------------------

#[test]
fn both_under_prompt_surfaces_are_rejected() {
    let host = TestHost::new();
    let f = build(
        &host,
        &skin("under_prompt_mod = \"line\"\nunder_prompt_command = \"tall\""),
    );
    rejected(&f, "two-under-prompt");
    assert_eq!(f.warnings.len(), 1);
    assert!(
        f.warnings[0]
            .message
            .contains("both through the mod and through the command"),
        "{}",
        f.warnings[0].message
    );
}

#[test]
fn a_node_the_tree_lacks_is_rejected() {
    let host = TestHost::new();
    for node in ["nowhere", "spare"] {
        // `spare` is an element of the file, but not of this skin's tree.
        let f = build(&host, &skin(&format!("above_prompt = \"{node}\"")));
        rejected(&f, "missing-node");
        assert!(
            f.warnings[0].message.contains(&format!("\"{node}\"")),
            "{}",
            f.warnings[0].message
        );
    }
}

#[test]
fn an_unknown_placement_is_rejected() {
    let host = TestHost::new();
    for key in ["band", "statusline", "under_prompt"] {
        let f = build(&host, &skin(&format!("{key} = \"bar\"")));
        rejected(&f, "unknown-placement");
        assert_eq!(
            f.warnings[0].subject.as_deref(),
            Some(format!("skin.s.placements.{key}").as_str())
        );
    }
}

#[test]
fn a_cap_above_60_is_rejected() {
    let host = TestHost::new();
    for cap in ["61", "60.5", "1000"] {
        let f = build(
            &host,
            &skin(&format!(
                "pane = {{ node = \"portrait\", max_fps = {cap} }}"
            )),
        );
        rejected(&f, "bad-frame-cap");
        assert!(f.warnings[0].message.contains("above 60"), "{cap}");
    }
}

#[test]
fn a_cap_that_is_not_a_whole_number_from_1_or_sits_under_the_prompt_is_rejected() {
    let host = TestHost::new();
    for cap in ["0", "-5", "12.5", "\"30\"", "true"] {
        let f = build(
            &host,
            &skin(&format!(
                "underlay = {{ node = \"portrait\", max_fps = {cap} }}"
            )),
        );
        rejected(&f, "bad-frame-cap");
    }
    for s in [Surface::UnderPromptMod, Surface::UnderPromptCommand] {
        let f = build(
            &host,
            &skin(&format!("{} = {{ node = \"bar\", max_fps = 30 }}", s.key())),
        );
        rejected(&f, "bad-frame-cap");
    }
}

#[test]
fn a_table_of_the_wrong_shape_is_rejected() {
    let host = TestHost::new();
    for body in [
        "pane = 3",
        "pane = { max_fps = 30 }",
        "pane = { node = 3 }",
        "pane = { node = \"bar\", fps = 30 }",
    ] {
        let f = build(&host, &skin(body));
        rejected(&f, "invalid-placement");
    }
    let f = build(
        &host,
        &format!("[skin.s]\nroot = \"bar\"\nplacements = \"pane\"\n{TREE}"),
    );
    rejected(&f, "invalid-placement");
}

#[test]
fn every_fault_of_a_table_is_reported() {
    let host = TestHost::new();
    let f = build(
        &host,
        &skin(
            "under_prompt_mod = \"nowhere\"\nunder_prompt_command = \"bar\"\nband = \"line\"\n\
             pane = { node = \"line\", max_fps = 90 }",
        ),
    );
    assert!(f.entry("s").is_none());
    let mut cs = causes(&f);
    cs.sort();
    assert_eq!(
        cs,
        vec![
            "bad-frame-cap",
            "missing-node",
            "two-under-prompt",
            "unknown-placement"
        ]
    );
}

// ---- the fallback -------------------------------------------------------------------------------

#[test]
fn a_rejected_entry_leaves_the_other_entries_of_its_file() {
    let host = TestHost::new();
    let text = format!(
        "[skin.first]\nroot = \"line\"\n\n[skin.s]\nroot = \"bar\"\n\
         [skin.s.placements]\npane = \"nowhere\"\n{TREE}"
    );
    let f = build(&host, &text);
    assert!(f.choose(&["first"]).is_some());
    assert!(
        f.choose(&["s"]).is_none(),
        "a rejected entry is never drawn"
    );
    assert!(f.choose(&["s", "first"]).is_none());
    assert!(
        f.choose(&["unnamed"]).is_some(),
        "the file's first entry was kept"
    );
    assert_eq!(f.rejected, vec![("s".to_string(), 1)]);

    // When the file's first entry is the rejected one, a skin drawing "its first" draws none.
    let text = format!(
        "[skin.s]\nroot = \"bar\"\nplacements = {{ pane = \"nowhere\" }}\n\n\
         [skin.second]\nroot = \"line\"\n{TREE}"
    );
    let f = build(&host, &text);
    assert!(f.choose(&["second"]).is_some());
    assert!(f.choose(&["unnamed"]).is_none());
}

fn user_skin(host: &mut TestHost, name: &str, text: &str) {
    let dir = user_dir(host);
    let file = host
        .paths
        .join(&[&dir, "skins", name, &format!("{name}.toml")]);
    host.put(&file, text);
}

fn render(host: &mut TestHost) -> Vec<String> {
    let mut memory = Obj::new();
    let session = json_parse(
        r#"{"values": {"model.name": "Opus", "context.hp": 40, "ratelimit.5h": 70}, "reaction": {}}"#,
    )
    .unwrap();
    render_session(
        host,
        RenderOptions {
            data: Value::Undefined,
            now: 1793500000.0,
            blank: false,
            session: Some(session),
            warning_store: WarningStore::Memory(&mut memory),
            scripts: Scripts::Off,
        },
    )
    .expect("a skin is drawn")
    .iter()
    .map(|l| strip(l))
    .collect()
}

#[test]
fn a_rejected_skin_falls_back_to_the_default_skin_with_its_warning() {
    let mut host = TestHost::new();
    host.set_env("COLUMNS", "300");
    let reg = Registry::load(&mut host).unwrap();
    user_skin(
        &mut host,
        "zz-placed",
        "version = 2\n\n[skin.zz-placed]\nroot = \"top\"\n\
         placements = { under_prompt_mod = \"top\", under_prompt_command = \"top\" }\n\n\
         [element.top]\nkind = \"label\"\ntext = \"PLACED\"\n",
    );

    host.set_env("GAMEBAR_SKIN", "default");
    let default_lines = render(&mut host);
    assert!(
        default_lines.join("\n").contains("Opus"),
        "{default_lines:?}"
    );
    assert!(
        !default_lines.join("\n").contains("gamebar:"),
        "{default_lines:?}"
    );
    host.set_env("GAMEBAR_SKIN", "zz-placed");
    let lines = render(&mut host);
    let all = lines.join("\n");
    assert!(!all.contains("PLACED"), "{lines:?}");
    assert!(
        all.contains("both through the mod and through the command"),
        "{lines:?}"
    );
    assert_eq!(
        lines[..default_lines.len()],
        default_lines[..],
        "the default skin is drawn"
    );

    // The placements the core reports for the session are the default skin's, as drawn.
    let mut cache = SkinCache::new();
    let placed = select_placements(&mut host, &reg, &mut cache)
        .unwrap()
        .expect("a skin is drawn");
    assert_eq!(placed.skin.name, "default");
    let default = find_skin(&mut host, &reg, "default").unwrap();
    let entry = entry_of(&mut host, &mut cache, &default).unwrap();
    assert_whole_tree(&placed.placements, &entry.root);
}

#[test]
fn the_selected_skins_placements_are_reported() {
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).unwrap();
    user_skin(
        &mut host,
        "zz-placed",
        "version = 2\n\n[skin.zz-placed]\nroot = \"top\"\n\
         placements = { under_prompt_command = \"top\", pane = { node = \"top\", max_fps = 12 } }\n\n\
         [element.top]\nkind = \"label\"\ntext = \"PLACED\"\n",
    );
    host.set_env("GAMEBAR_SKIN", "zz-placed");
    let mut cache = SkinCache::new();
    let placed = select_placements(&mut host, &reg, &mut cache)
        .unwrap()
        .expect("a skin is drawn");
    assert_eq!(placed.skin.name, "zz-placed");
    assert!(placed.placements.uses_command());
    assert_eq!(
        surfaces(&placed.placements),
        vec![Surface::UnderPromptCommand, Surface::Pane]
    );
    assert_eq!(
        placed.placements.get(Surface::Pane).unwrap().max_fps,
        Some(12)
    );
    let skin = find_skin(&mut host, &reg, "zz-placed").unwrap();
    let again = placements_of(&mut host, &reg, &mut cache, &skin).unwrap();
    assert_eq!(again.placements, placed.placements);
}
