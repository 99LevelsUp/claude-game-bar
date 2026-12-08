//! Shared low-level ANSI primitives.

use crate::js::num_to_string;

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
/// The assumed terminal background, for blends.
pub const TERM_RGB: [f64; 3] = [0.0, 0.0, 0.0];

/// Shared text and status colours.
pub const TEXT: [f64; 3] = [182.0, 186.0, 200.0];
pub const OK: [f64; 3] = [96.0, 200.0, 104.0];
pub const CRIT: [f64; 3] = [224.0, 84.0, 64.0];

/// Truecolor foreground SGR from an [r, g, b] colour.
pub fn sgr_fg(c: [f64; 3]) -> String {
    format!(
        "\x1b[38;2;{};{};{}m",
        num_to_string(c[0]),
        num_to_string(c[1]),
        num_to_string(c[2])
    )
}

/// Truecolor background SGR from an [r, g, b] colour.
pub fn sgr_bg(c: [f64; 3]) -> String {
    format!(
        "\x1b[48;2;{};{};{}m",
        num_to_string(c[0]),
        num_to_string(c[1]),
        num_to_string(c[2])
    )
}

/// Python's `round()`: half to even. Bar and sparkline heights were tuned against it.
pub fn pyround(x: f64) -> f64 {
    let fl = x.floor();
    let d = x - fl;
    if d < 0.5 {
        fl
    } else if d > 0.5 {
        fl + 1.0
    } else if fl % 2.0 == 0.0 {
        fl
    } else {
        fl + 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pyround_rounds_half_to_even() {
        assert_eq!(pyround(0.5), 0.0);
        assert_eq!(pyround(1.5), 2.0);
        assert_eq!(pyround(2.5), 2.0);
        assert_eq!(pyround(2.6), 3.0);
        assert_eq!(pyround(-0.5), -0.0);
    }

    #[test]
    fn sgr_prints_numbers_as_javascript() {
        assert_eq!(sgr_fg([1.0, 2.5, 255.0]), "\x1b[38;2;1;2.5;255m");
    }
}
