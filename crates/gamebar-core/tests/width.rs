//! The width corpus: every character the corpus draws, the bundled games' files hold and the image
//! raster uses, with the display width 3.x's `vlen` gave it (`corpus/widths.json`, frozen by
//! `scripts/export-widths.mjs`). The core must measure each one the same, or fit decisions differ.

use std::fs;
use std::path::Path;

use gamebar_core::js::{Value, json_parse};
use gamebar_core::text::vlen;

#[test]
fn every_glyph_in_the_width_corpus_measures_as_3x_measured_it() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/widths.json");
    let corpus = json_parse(&fs::read_to_string(file).expect("corpus/widths.json")).unwrap();
    assert_eq!(corpus.get("version").as_num(), Some(1.0));
    let Value::Obj(widths) = corpus.get("widths") else {
        panic!("widths is an object");
    };
    let mut wrong = Vec::new();
    for (name, width) in widths.entries() {
        let cp = name
            .strip_prefix("U+")
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32)
            .unwrap_or_else(|| panic!("{name} names a character"));
        let want = width
            .as_num()
            .unwrap_or_else(|| panic!("{name}: {width:?}")) as usize;
        let got = vlen(&cp.to_string());
        if got != want {
            wrong.push(format!("{name} ({cp}): 3.x {want}, core {got}"));
        }
    }
    assert!(widths.len() > 500, "{} glyphs", widths.len());
    assert!(
        wrong.is_empty(),
        "widths that differ:\n{}",
        wrong.join("\n")
    );
}
