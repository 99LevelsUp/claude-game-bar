//! Shared low-level ANSI primitives.

pub const RESET: &str = "\x1b[0m";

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
}
