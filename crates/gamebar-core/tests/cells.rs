//! Drawing into cells, and the terminal text they become.

use gamebar_core::cells::{Cells, Ink, Link, Rgba};
use gamebar_core::text::JoinedEmoji;
use gamebar_core::text::strip_ansi;

const RED: Rgba = Rgba::opaque([255, 0, 0]);
const BLUE: Rgba = Rgba::opaque([0, 0, 255]);
const HALF_WHITE: Rgba = Rgba([255, 255, 255, 128]);

fn ink(color: Rgba) -> Ink {
    Ink {
        color: Some(color),
        ..Ink::default()
    }
}

fn on(background: Rgba) -> Ink {
    Ink {
        background,
        ..Ink::default()
    }
}

/// The one line of `width` cells that `draw` drew into.
fn line(width: usize, draw: impl FnOnce(&mut Cells)) -> String {
    let mut c = Cells::new(width, 1);
    draw(&mut c);
    c.lines().remove(0)
}

#[test]
fn the_later_glyph_is_shown_and_a_space_shows_the_one_beneath() {
    let l = line(3, |c| {
        c.draw(0, 0, "abc", &ink(RED));
        c.draw(0, 0, "x y", &ink(BLUE));
    });
    assert_eq!(
        l,
        "\x1b[38;2;0;0;255mx\x1b[38;2;255;0;0mb\x1b[38;2;0;0;255my\x1b[0m"
    );
}

#[test]
fn a_later_colour_hides_or_tints_the_glyph_beneath() {
    let over_a = |draw: fn(&mut Cells)| {
        line(2, |c| {
            c.fill(0, 0, 2, 1, RED);
            c.draw(0, 0, "a", &ink(BLUE));
            draw(c);
        })
    };
    let hidden = over_a(|c| _ = c.draw(0, 0, " ", &on(BLUE)));
    assert_eq!(hidden, "\x1b[48;2;0;0;255m \x1b[48;2;255;0;0m \x1b[0m");
    assert_eq!(over_a(|c| c.fill(0, 0, 1, 1, BLUE)), hidden);
    let tinted = over_a(|c| c.fill(0, 0, 1, 1, HALF_WHITE));
    assert_eq!(
        tinted,
        "\x1b[48;2;255;128;128m\x1b[38;2;128;128;255ma\x1b[48;2;255;0;0m \x1b[0m"
    );
}

#[test]
fn a_half_transparent_colour_mixes_only_with_a_known_one() {
    let known = line(1, |c| {
        c.fill(0, 0, 1, 1, RED);
        c.fill(0, 0, 1, 1, HALF_WHITE);
    });
    assert_eq!(known, "\x1b[48;2;255;128;128m \x1b[0m");
    let rounded = line(1, |c| {
        c.fill(0, 0, 1, 1, Rgba::opaque([50, 0, 255]));
        c.fill(0, 0, 1, 1, Rgba([101, 1, 255, 128]));
    });
    assert_eq!(rounded, "\x1b[48;2;76;1;255m \x1b[0m");
    let unknown = line(1, |c| c.fill(0, 0, 1, 1, HALF_WHITE));
    assert_eq!(unknown, " ");

    let text = line(1, |c| {
        c.draw(0, 0, "a", &on(BLUE));
        c.draw(0, 0, "b", &ink(HALF_WHITE));
    });
    assert_eq!(text, "\x1b[48;2;0;0;255m\x1b[38;2;128;128;255mb\x1b[0m");
    // In a colour that counts as transparent the glyph is not there.
    let hidden = line(1, |c| {
        c.draw(0, 0, "a", &Ink::default());
        c.draw(0, 0, "b", &ink(HALF_WHITE));
        c.draw(0, 0, "b", &ink(Rgba::TRANSPARENT));
    });
    assert_eq!(hidden, "a");
    let hidden_over_a_known_one = line(2, |c| {
        c.fill(0, 0, 2, 1, RED);
        c.draw(0, 0, "a", &Ink::default());
        c.draw(0, 0, "🖤", &ink(Rgba::TRANSPARENT));
    });
    assert_eq!(hidden_over_a_known_one, "\x1b[48;2;255;0;0ma \x1b[0m");
}

#[test]
fn all_but_a_shape_is_drawn_only_over_a_colour_that_is_known() {
    let mut c = Cells::new(2, 1);
    assert!(!c.draw_around(0, 0, "▌", &ink(BLUE)));
    c.fill(0, 0, 9, 9, RED);
    assert!(c.draw_around(0, 0, "▌", &ink(BLUE)));
    assert_eq!(
        c.lines(),
        ["\x1b[48;2;0;0;255m\x1b[38;2;255;0;0m▌\x1b[48;2;255;0;0m \x1b[0m"]
    );
    assert!(!c.draw_around(1, 0, "a", &ink(BLUE)));
    assert!(!c.draw_around(1, 0, "▌", &Ink::default()));
    assert!(c.draw_around(2, 0, "▌", &ink(BLUE)), "outside is nothing");
}

#[test]
fn an_empty_cell_over_an_unknown_colour_is_a_plain_space() {
    let mut c = Cells::new(3, 2);
    c.draw(1, 0, "a", &ink(RED));
    assert_eq!(c.lines(), [" \x1b[38;2;255;0;0ma \x1b[0m", "   "]);
    let after_a_colour = line(2, |c| c.fill(0, 0, 1, 1, RED));
    assert_eq!(after_a_colour, "\x1b[48;2;255;0;0m \x1b[49m ");
}

#[test]
fn a_wide_glyph_takes_two_cells_and_is_never_half_drawn() {
    let plain = Ink::default();
    assert_eq!(
        line(4, |c| assert_eq!(c.draw(0, 0, "🖤a", &plain), 3)),
        "🖤a "
    );
    assert_eq!(line(3, |c| _ = c.draw(2, 0, "🖤", &plain)), "   ");
    for (at, want) in [(0, "x a"), (1, " xa")] {
        let l = line(3, |c| {
            c.draw(0, 0, "🖤a", &plain);
            c.draw(at, 0, "x", &plain);
        });
        assert_eq!(l, want);
    }
    let over_two = line(4, |c| {
        c.draw(0, 0, "🖤🖤", &plain);
        c.draw(1, 0, "❤️", &plain);
    });
    assert_eq!(over_two, " ❤️ ");
    let beneath_a_space = line(2, |c| {
        c.draw(0, 0, "🖤", &plain);
        c.draw(1, 0, " ", &on(RED));
    });
    assert_eq!(beneath_a_space, " \x1b[48;2;255;0;0m \x1b[0m");
    let beneath_a_faint_one = line(2, |c| {
        c.draw(0, 0, "🖤", &plain);
        c.draw(1, 0, " ", &on(HALF_WHITE));
    });
    assert_eq!(beneath_a_faint_one, "🖤");
}

#[test]
fn a_glyph_of_several_characters_stays_in_its_cells() {
    for (glyph, width) in [
        ("e\u{301}", 1),
        ("❤\u{fe0f}", 2),
        ("👍🏽", 2),
        ("🇨🇿", 2),
        ("漢", 2),
    ] {
        let mut c = Cells::new(4, 1);
        assert_eq!(c.draw(0, 0, glyph, &Ink::default()), width, "{glyph}");
        c.draw(width, 0, "|", &Ink::default());
        let rest = " ".repeat(3 - width);
        assert_eq!(c.lines(), [format!("{glyph}|{rest}")]);
    }
}

#[test]
fn a_joined_emoji_takes_the_cells_of_one_or_of_each() {
    let family = "👨\u{200d}👩\u{200d}👧";
    let mut one = Cells::new(6, 1);
    assert_eq!(one.draw(0, 0, family, &Ink::default()), 2);
    one.draw(2, 0, "|", &Ink::default());
    assert_eq!(one.lines(), [format!("{family}|   ")]);
    let mut each = Cells::new(6, 1).with_joined_emoji(JoinedEmoji::Apart);
    assert_eq!(each.draw(0, 0, family, &Ink::default()), 6);
    assert_eq!(each.lines(), ["👨👩👧"]);
}

#[test]
fn a_mark_with_nothing_to_ride_on_does_not_join_the_cell_before() {
    let l = line(2, |c| {
        c.draw(0, 0, "e", &Ink::default());
        c.draw(1, 0, "\u{301}", &Ink::default());
    });
    assert_eq!(l, "e\u{fffd}");
    let skin_tone = line(3, |c| {
        assert_eq!(c.draw(0, 0, "\u{1f3fd}", &Ink::default()), 1);
    });
    assert_eq!(skin_tone, "\u{fffd}  ");
}

#[test]
fn a_link_is_one_span_over_its_cells() {
    let linked = Ink {
        link: Link::new("https://example.com/a"),
        ..ink(RED)
    };
    let l = line(6, |c| {
        c.draw(0, 0, "a b", &linked);
        c.draw(
            3,
            0,
            "c",
            &Ink {
                link: linked.link.clone(),
                ..ink(BLUE)
            },
        );
        c.draw(4, 0, "d", &ink(BLUE));
    });
    assert_eq!(
        l,
        "\x1b]8;;https://example.com/a\x1b\\\x1b[38;2;255;0;0ma b\x1b[38;2;0;0;255mc\
         \x1b]8;;\x1b\\d \x1b[0m"
    );
    let to_the_end = line(1, |c| _ = c.draw(0, 0, "a", &linked));
    assert!(
        to_the_end.ends_with("a\x1b]8;;\x1b\\\x1b[0m"),
        "{to_the_end:?}"
    );
    let under_a_space = line(1, |c| {
        c.draw(0, 0, "a", &linked);
        c.draw(0, 0, " ", &Ink::default());
    });
    assert_eq!(under_a_space, to_the_end);
    // Another glyph over a linked one is not linked.
    let covered = line(1, |c| {
        c.draw(0, 0, "a", &linked);
        c.draw(0, 0, "b", &Ink::default());
    });
    assert_eq!(covered, "b");
}

#[test]
fn only_a_plain_web_address_is_a_link() {
    for url in [
        "https://example.com/a?b#c",
        "http://example.com",
        "HTTPS://example.com",
    ] {
        assert!(Link::new(url).is_some(), "{url}");
    }
    for url in [
        "file:///x",
        "javascript:x",
        "//example.com",
        "example.com",
        "",
        "https://example.com/a b",
        "https://example.com/\x1b\\",
        "https://example.com/\x07",
        "https://example.com/\u{9c}",
        "https://example.com/\n",
        "https://example.com/\u{202e}",
        "https://example.com/\u{200f}",
        "https:example.com",
        "https://",
        "http:///a",
        "https://:443/a",
        "https://user@/a",
    ] {
        assert_eq!(Link::new(url), None, "{url:?}");
    }
}

#[test]
fn no_control_character_reaches_the_terminal() {
    let clipboard = "a\x1b]52;c;aGk=\x07b\u{9b}2J\u{9d}\x7f\t\r\n\0\u{202e}\u{61c}\u{200e}\u{200f}";
    let l = line(40, |c| _ = c.draw(0, 0, clipboard, &Ink::default()));
    let want = "a�]52;c;aGk=�b�2J����������";
    assert_eq!(l.trim_end(), want);
    // One that rides on another character is replaced too, and nothing but colours and links is
    // left of a coloured line.
    let all: String = (0..=0x9f).filter_map(char::from_u32).collect();
    let l = line(200, |c| _ = c.draw(0, 0, &all, &ink(RED)));
    assert!(!strip_ansi(&l).contains(char::is_control), "{l:?}");
}

#[test]
fn what_lies_outside_is_left_out() {
    let mut c = Cells::new(2, 1);
    c.fill(1, 0, usize::MAX, usize::MAX, RED);
    c.draw(1, 0, "abc", &Ink::default());
    c.draw(0, 1, "x", &Ink::default());
    c.draw(5, 0, "x", &Ink::default());
    assert_eq!(c.draw(usize::MAX, 0, "🖤x", &Ink::default()), 3);
    assert_eq!(c.lines(), [" \x1b[48;2;255;0;0ma\x1b[0m"]);
    assert_eq!(Cells::new(0, 2).lines(), ["", ""]);
}
