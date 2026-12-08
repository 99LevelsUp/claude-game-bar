//! The glyph steps, from half blocks to octants, and each step's glyphs with their masks.

/// The glyph steps, poorest first.
pub const STEPS: [&str; 5] = ["half", "quadrant", "sextant", "wedge", "octant"];

/// The index of `step` in [`STEPS`], or -1.
pub fn step_index(step: &str) -> i64 {
    STEPS
        .iter()
        .position(|s| *s == step)
        .map_or(-1, |i| i as i64)
}
