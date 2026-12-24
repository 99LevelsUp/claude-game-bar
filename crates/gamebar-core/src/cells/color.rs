//! Colours and their names.

/// An opaque colour: red, green, blue.
pub type Rgb = [u8; 3];

/// A colour with its opacity: red, green, blue, alpha (255 is opaque).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba([0; 4]);

    pub const fn opaque([r, g, b]: Rgb) -> Rgba {
        Rgba([r, g, b, 255])
    }

    /// The colour a skin writes as `#rrggbb`, `#rrggbbaa`, `transparent` or a CSS colour name, in
    /// any case.
    pub fn parse(text: &str) -> Option<Rgba> {
        let Some(hex) = text.strip_prefix('#') else {
            let name = text.to_ascii_lowercase();
            if name == "transparent" {
                return Some(Rgba::TRANSPARENT);
            }
            let i = NAMES
                .binary_search_by_key(&name.as_str(), |(n, _)| n)
                .ok()?;
            let [_, r, g, b] = NAMES[i].1.to_be_bytes();
            return Some(Rgba::opaque([r, g, b]));
        };
        if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let n = u32::from_str_radix(hex, 16).ok()?;
        let n = if hex.len() == 6 { n << 8 | 0xff } else { n };
        Some(Rgba(n.to_be_bytes()))
    }
}

/// Colours that pass into one another at equal distances; one alone is a plain colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gradient(Vec<Rgba>);

impl Gradient {
    /// None without a colour.
    pub fn new(colors: Vec<Rgba>) -> Option<Gradient> {
        (!colors.is_empty()).then_some(Gradient(colors))
    }

    /// The colour of cell `i` of `count`: the first cell has the first colour, the last the last.
    pub fn at(&self, i: usize, count: usize) -> Rgba {
        let steps = self.0.len() - 1;
        let cells = count.saturating_sub(1).max(1);
        let along = i.min(cells) * steps;
        let (from, part) = (along / cells, along % cells);
        let Some(Rgba(to)) = self.0.get(from + 1) else {
            return self.0[steps];
        };
        let Rgba(from) = self.0[from];
        let mix = |a: u8, b: u8| {
            let (a, b) = (usize::from(a), usize::from(b));
            ((a * (cells - part) + b * part + cells / 2) / cells) as u8
        };
        Rgba([0, 1, 2, 3].map(|c| mix(from[c], to[c])))
    }
}

/// The named colours of CSS, by name.
#[rustfmt::skip]
const NAMES: [(&str, u32); 148] = [
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff), ("beige", 0xf5f5dc), ("bisque", 0xffe4c4),
    ("black", 0x000000), ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a), ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00), ("chocolate", 0xd2691e),
    ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c), ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b), ("darkgray", 0xa9a9a9), ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f), ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000), ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b), ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3), ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff), ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22), ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080),
    ("green", 0x008000), ("greenyellow", 0xadff2f), ("grey", 0x808080), ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c), ("indigo", 0x4b0082), ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080), ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3), ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1), ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de), ("lightyellow", 0xffffe0), ("lime", 0x00ff00),
    ("limegreen", 0x32cd32), ("linen", 0xfaf0e6), ("magenta", 0xff00ff), ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970), ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1), ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead),
    ("navy", 0x000080), ("oldlace", 0xfdf5e6), ("olive", 0x808000), ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093), ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f), ("pink", 0xffc0cb), ("plum", 0xdda0dd), ("powderblue", 0xb0e0e6),
    ("purple", 0x800080), ("rebeccapurple", 0x663399), ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072), ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd), ("slategray", 0x708090), ("slategrey", 0x708090),
    ("snow", 0xfffafa), ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4), ("tan", 0xd2b48c),
    ("teal", 0x008080), ("thistle", 0xd8bfd8), ("tomato", 0xff6347), ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee), ("wheat", 0xf5deb3), ("white", 0xffffff), ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00), ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_as_a_skin_writes_them() {
        for (text, want) in [
            ("#12abCD", Some([0x12, 0xab, 0xcd, 255])),
            ("#12abcd80", Some([0x12, 0xab, 0xcd, 0x80])),
            ("transparent", Some([0; 4])),
            ("Tomato", Some([255, 99, 71, 255])),
            ("#fff", None),
            ("#+12345", None),
            ("#ééé", None),
            ("tomatoes", None),
            ("", None),
        ] {
            assert_eq!(Rgba::parse(text).map(|c| c.0), want, "{text}");
        }
    }

    #[test]
    fn a_gradient_reaches_both_ends() {
        let [red, green, blue] = ["red", "lime", "blue"].map(|c| Rgba::parse(c).unwrap());
        let of = |colors: &[Rgba], count| -> Vec<_> {
            let gradient = Gradient::new(colors.to_vec()).unwrap();
            (0..count).map(|i| gradient.at(i, count).0).collect()
        };
        let mixed = [128, 0, 128, 255];
        assert_eq!(of(&[red, blue], 3), [red.0, mixed, blue.0]);
        assert_eq!(of(&[red, green, blue], 3), [red.0, green.0, blue.0]);
        assert_eq!(of(&[red, green, blue], 2), [red.0, blue.0]);
        assert_eq!(of(&[red, blue], 1), [red.0]);
        assert_eq!(of(&[red], 2), [red.0; 2]);
        assert_eq!(Gradient::new(vec![]), None);
    }

    #[test]
    fn every_name_is_found() {
        for (name, _) in NAMES {
            assert!(Rgba::parse(name).is_some(), "{name}");
        }
    }
}
