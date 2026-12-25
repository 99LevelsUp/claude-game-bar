//! What the tests of the skins share: a skin that is drawn while its metrics change.

use std::rc::Rc;

use gamebar_core::cells::Cells;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{Frame, Surface};
use gamebar_core::metrics::value::Values;
use gamebar_core::text::JoinedEmoji;

use crate::frames::Skin;

/// Draws `skin` in `width` times `height` cells four times a second, with each of `steps` for some
/// seconds, and calls `each` with the quarter of a second and the lines.
pub fn play(
    skin: &Skin,
    size: (usize, usize),
    glyphs: GlyphSets,
    steps: &[(Values, u32)],
    each: impl FnMut(u32, Vec<String>),
) {
    play_resized(skin, |_| size, glyphs, steps, each);
}

/// As [`play`], with the size that `size` gives for a quarter of a second.
pub fn play_resized(
    skin: &Skin,
    size: impl Fn(u32) -> (usize, usize),
    glyphs: GlyphSets,
    steps: &[(Values, u32)],
    mut each: impl FnMut(u32, Vec<String>),
) {
    let script = skin.load().unwrap();
    let quarters = steps.iter().flat_map(|(values, seconds)| {
        std::iter::repeat_n(Rc::new(values.clone()), 4 * *seconds as usize)
    });
    for (quarter, values) in (0..).zip(quarters) {
        let (width, height) = size(quarter);
        script.frame(&Frame {
            now: f64::from(quarter) / 4.0,
            values: Some(values),
            surfaces: &[(Surface::Under, width, height)],
            glyphs,
            joined: JoinedEmoji::default(),
        });
        let error = script.error(Surface::Under).map(|e| e.message);
        assert_eq!(error, None);
        let mut cells = Cells::new(width, height);
        script.draw(Surface::Under, &mut cells);
        assert_eq!(script.take_notices(), Vec::<String>::new());
        each(quarter, cells.lines());
    }
}
