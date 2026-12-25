//! What the tests of the skins share: a skin that is drawn while its metrics change.

use std::rc::Rc;

use gamebar_core::cells::Cells;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{ErrorKind, Frame, Surface};
use gamebar_core::metrics::value::Values;
use gamebar_core::text::JoinedEmoji;

use crate::frames::{Skin, TRIES};

/// Draws `skin` in `width` times `height` cells four times a second, with each of `steps` for some
/// seconds, and calls `each` with the quarter of a second and the lines. None when a script ran out
/// of time.
pub fn play(
    skin: &Skin,
    size: (usize, usize),
    glyphs: GlyphSets,
    steps: &[(Values, u32)],
    each: impl FnMut(u32, Vec<String>),
) -> Option<()> {
    play_resized(skin, |_| size, glyphs, steps, each)
}

/// As [`play`], with the size that `size` gives for a quarter of a second.
pub fn play_resized(
    skin: &Skin,
    size: impl Fn(u32) -> (usize, usize),
    glyphs: GlyphSets,
    steps: &[(Values, u32)],
    mut each: impl FnMut(u32, Vec<String>),
) -> Option<()> {
    let script = match skin.load() {
        Err(e) if e.kind == ErrorKind::Budget => return None,
        script => script.unwrap(),
    };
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
        if let Some(e) = script.error(Surface::Under) {
            assert_eq!(e.kind, ErrorKind::Budget, "{}", e.message);
            return None;
        }
        let mut cells = Cells::new(width, height);
        script.draw(Surface::Under, &mut cells);
        assert_eq!(script.take_notices(), Vec::<String>::new());
        each(quarter, cells.lines());
    }
    Some(())
}

/// What the first try gives in which no script ran out of time.
pub fn tried<T>(attempt: impl Fn() -> Option<T>) -> T {
    let done = (0..TRIES).find_map(|_| attempt());
    done.expect("the scripts have the time they need")
}
