//! The ledger: what every bundled game skin draws at every width from 40 to 250 columns and every
//! row budget from 1 to 8, compared with the signatures 3.x recorded in test/ledger/. A difference
//! names the skin, the row budget and the first width where the drawing changed.
//!
//! A signature reads what a user sees: the rows drawn, the box titles left and right of the
//! mugshot, the column the mugshot starts at, the rows it takes, the hotbar slots visible, and
//! whether the bar is cut. The drawing is the render daemon's without scripts: the metric values
//! are a fixed sample, the clock is fixed, and the mugshot is drawn at the richest glyph step from
//! its default frame.

mod common;

use common::{Checkout, TestHost, raw_sample, repo_root, strip};
use gamebar_core::games::Registry;
use gamebar_core::js::{Obj, Value, json_parse, json_stringify};
use gamebar_core::layout::draw::draw_fit;
use gamebar_core::layout::fit::{Fit, Placed, fit_tree};
use gamebar_core::nodes::{FitEnv, KindId, RenderCtx};
use gamebar_core::select::find_skin;
use gamebar_core::skin::load::SkinCache;
use gamebar_core::skin::resolve::resolve_tree;
use gamebar_core::skin::vars::Scope;
use gamebar_core::skin_assets::entry_of;
use gamebar_core::text::vlen;

const NOW: f64 = 1_793_500_000.0;

fn is_octant(c: char) -> bool {
    ('\u{1CD00}'..='\u{1CDE5}').contains(&c)
}

/// The display width of the first `n` chars of `s`.
fn cols(s: &str, n: usize) -> usize {
    vlen(&s.chars().take(n).collect::<String>())
}

/// The column of the first octant glyph in `lines`, or None.
fn mugshot_column(lines: &[String]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for line in lines {
        let text = strip(line);
        if let Some(i) = text.chars().position(is_octant) {
            let col = cols(&text, i);
            if best.is_none_or(|b| col < b) {
                best = Some(col);
            }
        }
    }
    best
}

/// The box titles of the first row (runs of three or more capitals), each with its column.
fn titles_of(lines: &[String]) -> Vec<(String, usize)> {
    let Some(first) = lines.first() else {
        return Vec::new();
    };
    let chars: Vec<char> = strip(first).chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_uppercase() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_uppercase() {
                i += 1;
            }
            if i - start >= 3 {
                let text: String = chars[..start].iter().collect();
                out.push((chars[start..i].iter().collect(), vlen(&text)));
            }
        } else {
            i += 1;
        }
    }
    out
}

/// The hotbar's visible slots: the most cells any row splits into between heavy vertical lines.
fn slots_of(lines: &[String]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for line in lines {
        let bars = strip(line)
            .chars()
            .filter(|c| *c == '┃' || *c == '│')
            .count();
        if bars >= 2 {
            best = Some(best.unwrap_or(0).max(bars - 1));
        }
    }
    best
}

/// `face` is the rows the fit gave the mugshot (Some(None) when it has none), or None when the
/// caller does not know it: then the lines with an octant glyph count.
fn signature_of(lines: &[String], clipped: bool, face: Option<Option<f64>>) -> Value {
    let face = face.unwrap_or_else(|| {
        Some(
            lines
                .iter()
                .filter(|l| strip(l).chars().any(is_octant))
                .count() as f64,
        )
    });
    let mugshot = mugshot_column(lines);
    let titles = titles_of(lines);
    let list = |xs: Vec<String>| Value::Arr(xs.into_iter().map(Value::Str).collect());
    let left = titles
        .iter()
        .filter(|(_, c)| mugshot.is_none_or(|m| *c < m))
        .map(|(t, _)| t.clone())
        .collect();
    let right = match mugshot {
        None => Vec::new(),
        Some(m) => titles
            .iter()
            .filter(|(_, c)| *c >= m)
            .map(|(t, _)| t.clone())
            .collect(),
    };
    let opt = |x: Option<f64>| x.map(Value::Num).unwrap_or(Value::Null);
    let mut o = Obj::new();
    o.set("rows", Value::Num(lines.len() as f64));
    o.set("left", list(left));
    o.set("right", list(right));
    o.set("mugshot", opt(mugshot.map(|m| m as f64)));
    o.set(
        "face",
        if mugshot.is_none() {
            Value::Null
        } else {
            opt(face)
        },
    );
    o.set("slots", opt(slots_of(lines).map(|s| s as f64)));
    o.set("clipped", Value::Bool(clipped));
    Value::Obj(o)
}

/// The rows the first sprite (the mugshot) is given in a fitted tree, or None.
fn sprite_rows(fit: &Fit, pl: &Placed) -> Option<f64> {
    if fit.tree.nodes[pl.r].kind.id == KindId::Sprite {
        return Some(pl.h);
    }
    pl.kids
        .iter()
        .find_map(|k| sprite_rows(fit, k).filter(|h| *h != 0.0))
}

struct Ledger {
    host: TestHost,
    reg: Registry,
    cache: SkinCache,
    values: Obj,
}

impl Ledger {
    fn new() -> Ledger {
        let mut host = TestHost::new();
        let reg = Registry::load(&mut host).expect("the registry loads");
        Ledger {
            host,
            reg,
            cache: SkinCache::new(),
            values: raw_sample(),
        }
    }

    /// One drawing of the skin `name` at `width` columns and at most `rows` rows.
    fn draw(&mut self, name: &str, width: f64, rows: f64) -> Value {
        let selected = find_skin(&mut self.host, &self.reg, name).expect("a bundled skin");
        let game = selected.game.clone().expect("a bundled game");
        let entry = entry_of(&mut self.host, &mut self.cache, &selected).expect("an entry");
        let scope = Scope::new(
            Some(&game.vars),
            entry.vars.as_ref(),
            None,
            &self.values,
            NOW,
            0.0,
        );
        let tree = resolve_tree(&entry.root, &scope, &self.values, &mut |_| {});
        let mut measure = Checkout {
            folder: Some(game.dir.clone()),
            reports: Vec::new(),
        };
        let mut env = FitEnv {
            host: &mut self.host,
            assets: Some(&mut measure),
            step: "octant".into(),
        };
        let fit = fit_tree(tree, width, rows, &mut env, &mut |_| {});
        let mut assets = Checkout {
            folder: Some(game.dir.clone()),
            reports: Vec::new(),
        };
        let mut ctx = RenderCtx {
            host: &mut self.host,
            assets: Some(&mut assets),
            tick: 0.0,
            step: "octant".into(),
            now: NOW,
            blank: false,
        };
        let lines = draw_fit(
            &fit,
            width,
            &self.values,
            &mut ctx,
            &Obj::new(),
            &game.lines,
        )
        .expect("draws");
        let face = fit.placed.as_ref().and_then(|p| sprite_rows(&fit, p));
        signature_of(&lines, fit.clipped, Some(face))
    }
}

fn same(a: &Value, b: &Value) -> bool {
    json_stringify(a, "") == json_stringify(b, "")
}

/// Every row budget of the ledger file `entry` drawn and compared.
fn check(entry: &str) {
    let path = std::path::Path::new(&repo_root())
        .join("test")
        .join("ledger")
        .join(format!("{entry}.json"));
    let recorded =
        json_parse(&std::fs::read_to_string(path).expect("the ledger file")).expect("JSON");
    let mut l = Ledger::new();
    let mut failures = Vec::new();
    for rows in 1..=8 {
        let runs = recorded
            .get(&rows.to_string())
            .as_arr()
            .cloned()
            .unwrap_or_default();
        let at = |w: f64| {
            runs.iter()
                .find(|r| r.get("from").to_number() <= w && w <= r.get("to").to_number())
                .map(|r| r.get("signature").clone())
                .unwrap_or_default()
        };
        for width in 40..=250 {
            let want = at(width as f64);
            let got = l.draw(entry, width as f64, rows as f64);
            if !same(&want, &got) {
                failures.push(format!(
                    "{entry} at {rows} row(s), {width} columns: recorded {}, drawn {}",
                    json_stringify(&want, "").unwrap_or_default(),
                    json_stringify(&got, "").unwrap_or_default()
                ));
                break;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_signature_reads_what_a_user_sees() {
    let sig = signature_of(
        &[
            "\x1b[1m  MODEL  \u{1CD00}\u{1CD01} ACTIVITY".to_string(),
            "┃ a ┃ b ┃".to_string(),
        ],
        false,
        None,
    );
    assert_eq!(
        json_stringify(&sig, "").unwrap(),
        r#"{"rows":2,"left":["MODEL"],"right":["ACTIVITY"],"mugshot":9,"face":1,"slots":2,"clipped":false}"#
    );
}

#[test]
fn doom_line_draws_as_recorded() {
    check("doom-line");
}

#[test]
fn minecraft_draws_as_recorded() {
    check("minecraft");
}

#[test]
#[ignore = "the mugshot needs crate::raster, another part of the port"]
fn doom_draws_as_recorded() {
    check("doom");
}

#[test]
#[ignore = "the mugshot needs crate::raster, another part of the port"]
fn doom_minimal_draws_as_recorded() {
    check("doom-minimal");
}

#[test]
#[ignore = "the mugshot needs crate::raster, another part of the port"]
fn doom_compact_draws_as_recorded() {
    check("doom-compact");
}
