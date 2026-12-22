//! The styles of drawn lines and the characters where they meet.

/// The style of a line, a weaker one before a stronger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LineStyle {
    Ascii,
    /// Single with round corners.
    Rounded,
    Single,
    Double,
    Heavy,
}

use LineStyle::{Ascii, Double, Heavy, Rounded, Single};

impl LineStyle {
    pub const ALL: [LineStyle; 5] = [Ascii, Rounded, Single, Double, Heavy];

    pub fn name(self) -> &'static str {
        match self {
            Ascii => "ascii",
            Rounded => "rounded",
            Single => "single",
            Double => "double",
            Heavy => "heavy",
        }
    }

    pub fn horizontal(self) -> char {
        match self {
            Ascii => '-',
            Rounded | Single => '─',
            Double => '═',
            Heavy => '━',
        }
    }

    pub fn vertical(self) -> char {
        match self {
            Ascii => '|',
            Rounded | Single => '│',
            Double => '║',
            Heavy => '┃',
        }
    }
}

/// The lines that meet in a cell, by the side they come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arms {
    pub up: Option<LineStyle>,
    pub down: Option<LineStyle>,
    pub left: Option<LineStyle>,
    pub right: Option<LineStyle>,
}

/// The joints that Unicode has: a digit each for the line up, down, left and right, 1 for a single,
/// 2 for a heavy and 3 for a double one.
#[rustfmt::skip]
const JOINTS: [(u16, char); 101] = [
    (11, '─'), (12, '╼'), (21, '╾'), (22, '━'), (33, '═'), (101, '┌'), (102, '┍'), (103, '╒'),
    (110, '┐'), (111, '┬'), (112, '┮'), (120, '┑'), (121, '┭'), (122, '┯'), (130, '╕'),
    (133, '╤'), (201, '┎'), (202, '┏'), (210, '┒'), (211, '┰'), (212, '┲'), (220, '┓'),
    (221, '┱'), (222, '┳'), (301, '╓'), (303, '╔'), (310, '╖'), (311, '╥'), (330, '╗'),
    (333, '╦'), (1001, '└'), (1002, '┕'), (1003, '╘'), (1010, '┘'), (1011, '┴'), (1012, '┶'),
    (1020, '┙'), (1021, '┵'), (1022, '┷'), (1030, '╛'), (1033, '╧'), (1100, '│'), (1101, '├'),
    (1102, '┝'), (1103, '╞'), (1110, '┤'), (1111, '┼'), (1112, '┾'), (1120, '┥'), (1121, '┽'),
    (1122, '┿'), (1130, '╡'), (1133, '╪'), (1200, '╽'), (1201, '┟'), (1202, '┢'), (1210, '┧'),
    (1211, '╁'), (1212, '╆'), (1220, '┪'), (1221, '╅'), (1222, '╈'), (2001, '┖'), (2002, '┗'),
    (2010, '┚'), (2011, '┸'), (2012, '┺'), (2020, '┛'), (2021, '┹'), (2022, '┻'), (2100, '╿'),
    (2101, '┞'), (2102, '┡'), (2110, '┦'), (2111, '╀'), (2112, '╄'), (2120, '┩'), (2121, '╃'),
    (2122, '╇'), (2200, '┃'), (2201, '┠'), (2202, '┣'), (2210, '┨'), (2211, '╂'), (2212, '╊'),
    (2220, '┫'), (2221, '╉'), (2222, '╋'), (3001, '╙'), (3003, '╚'), (3010, '╜'), (3011, '╨'),
    (3030, '╝'), (3033, '╩'), (3300, '║'), (3301, '╟'), (3303, '╠'), (3310, '╢'), (3311, '╫'),
    (3330, '╣'), (3333, '╬'),
];

/// The character where the lines `arms` meet.
///
/// Not every pair of styles has one. Then a double line that meets a heavy one is drawn heavy, and
/// where only one side of a line that goes through is double, both are.
pub fn joint(arms: Arms) -> char {
    let Arms {
        up,
        down,
        left,
        right,
    } = arms;
    // A line that only ends here goes through.
    let (mut up, mut down, mut left, mut right) = (up, down, left, right);
    if left.is_none() && right.is_none() {
        (up, down) = (up.or(down), down.or(up));
    }
    if up.is_none() && down.is_none() {
        (left, right) = (left.or(right), right.or(left));
    }
    let sides = [up, down, left, right];
    if sides.contains(&Some(Ascii)) {
        return match (up, left) {
            (None, _) if down.is_none() => '-',
            (_, None) if right.is_none() => '|',
            _ => '+',
        };
    }
    if sides.iter().flatten().all(|s| *s == Rounded) {
        match sides.map(|s| s.is_some()) {
            [false, true, false, true] => return '╭',
            [false, true, true, false] => return '╮',
            [true, false, false, true] => return '╰',
            [true, false, true, false] => return '╯',
            _ => {}
        }
    }
    let has_heavy = sides.contains(&Some(Heavy));
    let mut digits = sides.map(|s| match s {
        None => 0,
        Some(Heavy) => 2,
        Some(Double) if has_heavy => 2,
        Some(Double) => 3,
        Some(_) => 1,
    });
    for i in [0, 2] {
        if let pair @ ([1, 3] | [3, 1]) = &mut digits[i..i + 2] {
            pair.fill(3);
        }
    }
    let key = digits.iter().fold(0, |key, digit| key * 10 + digit);
    let found = JOINTS.binary_search_by_key(&key, |(key, _)| *key);
    found.map_or(' ', |i| JOINTS[i].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at([up, down, left, right]: [Option<LineStyle>; 4]) -> char {
        joint(Arms {
            up,
            down,
            left,
            right,
        })
    }

    #[test]
    fn every_style_has_its_joints() {
        let shapes = [
            "0101", "0011", "0111", "0110", "1100", "1101", "1111", "1110", "1001", "1011", "1010",
        ];
        for (style, want) in [
            (Single, "┌─┬┐│├┼┤└┴┘"),
            (Heavy, "┏━┳┓┃┣╋┫┗┻┛"),
            (Double, "╔═╦╗║╠╬╣╚╩╝"),
            (Rounded, "╭─┬╮│├┼┤╰┴╯"),
            (Ascii, "+-++|++++++"),
        ] {
            let of = |shape: &str| {
                let mut sides = shape.chars().map(|c| (c == '1').then_some(style));
                at([(); 4].map(|()| sides.next().unwrap()))
            };
            assert_eq!(shapes.iter().map(|s| of(s)).collect::<String>(), want);
            assert_eq!(style.horizontal(), of("0011"));
            assert_eq!(style.vertical(), of("1100"));
        }
    }

    #[test]
    fn different_styles_meet() {
        let (s, h, d, r) = (Some(Single), Some(Heavy), Some(Double), Some(Rounded));
        for (arms, want) in [
            ([s, h, s, h], '╆'),
            ([None, h, s, s], '┰'),
            ([d, d, None, s], '╟'),
            ([s, s, d, d], '╪'),
            ([None, r, None, s], '┌'),
            ([r, r, None, h], '┝'),
            ([Some(Ascii), h, None, h], '+'),
            // No such characters.
            ([h, h, d, d], '╋'),
            ([None, d, None, h], '┏'),
            ([s, d, h, None], '┪'),
            ([None, s, s, d], '╤'),
            ([s, d, None, s], '╟'),
            // Ends.
            ([None, None, None, d], '═'),
            ([h, None, None, None], '┃'),
        ] {
            assert_eq!(at(arms), want, "{arms:?}");
        }
    }

    #[test]
    fn lines_of_any_styles_can_meet() {
        assert!(JOINTS.is_sorted_by(|a, b| a.0 < b.0));
        let sides = [
            None,
            Some(Ascii),
            Some(Rounded),
            Some(Single),
            Some(Double),
            Some(Heavy),
        ];
        for i in 1..6usize.pow(4) {
            let arms = [216, 36, 6, 1].map(|n| sides[i / n % 6]);
            assert_ne!(at(arms), ' ', "{arms:?}");
        }
    }
}
