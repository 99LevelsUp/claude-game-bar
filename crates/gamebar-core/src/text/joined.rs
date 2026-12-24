//! Joined emoji: a family, a profession or a flag that is written as several emoji with a joiner
//! between them and drawn as one picture.
//!
//! Which ones a terminal joins differs, and one it does not join takes more columns than were
//! counted, which moves everything after it. So only those of Unicode's list up to Emoji 15.0
//! count as one, exactly as the list writes them; any other is drawn as the emoji it consists of.
//! Where a terminal joins fewer, the user turns joining off ([`JoinedEmoji::of`]).

use super::rides;
use crate::host::{Host, env_get};

/// Asks a terminal to draw the emoji on its two sides as one.
pub(crate) const JOINER: char = '\u{200d}';
/// Asks for the emoji form of the character before it.
pub(crate) const EMOJI_FORM: char = '\u{fe0f}';

/// How the joined emoji of a text are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JoinedEmoji {
    /// A listed one as one picture of two columns.
    #[default]
    Together,
    /// Each as the emoji it consists of.
    Apart,
}

impl JoinedEmoji {
    /// The session's choice: apart when `GAMEBAR_JOINED_EMOJI` is `0`.
    pub fn of<H: Host + ?Sized>(host: &H) -> JoinedEmoji {
        match env_get(host, "JOINED_EMOJI") {
            Some(v) if v.trim() == "0" => JoinedEmoji::Apart,
            _ => JoinedEmoji::Together,
        }
    }
}

/// One emoji of a joined one.
#[derive(Clone, Copy, Default)]
struct Part {
    base: char,
    tone: Option<char>,
    has_form: bool,
}

/// The most emoji a listed one consists of.
const MOST_PARTS: usize = 4;

/// The length in bytes of the listed joined emoji `text` starts with. None without one, and when
/// something more is joined to it or drawn on it.
pub(crate) fn joined_len(text: &str) -> Option<usize> {
    let mut parts = [Part::default(); MOST_PARTS];
    let mut chars = text.char_indices().peekable();
    for n in 0..MOST_PARTS {
        let (_, base) = chars.next()?;
        let tone = chars.next_if(|(_, c)| is_tone(*c)).map(|(_, c)| c);
        let has_form = chars.next_if(|(_, c)| *c == EMOJI_FORM).is_some();
        parts[n] = Part {
            base,
            tone,
            has_form,
        };
        if chars.next_if(|(_, c)| *c == JOINER).is_none() {
            let next = chars.peek();
            let is_whole = next.is_none_or(|(_, c)| !rides(*c));
            return (is_whole && is_listed(&parts[..=n]))
                .then(|| next.map_or(text.len(), |(i, _)| *i));
        }
    }
    None
}

/// The length in bytes of what `text` starts with up to the first character that is neither joined
/// to the one before nor drawn on it.
pub(crate) fn chain_len(text: &str) -> usize {
    let mut is_joined = true;
    text.char_indices()
        .find(|(_, c)| {
            let is_next = !is_joined && !rides(*c);
            is_joined = *c == JOINER;
            is_next
        })
        .map_or(text.len(), |(i, _)| i)
}

pub(super) fn is_tone(c: char) -> bool {
    matches!(c, '\u{1f3fb}'..='\u{1f3ff}')
}

/// Whether `base` is text by itself and needs [`EMOJI_FORM`] to be an emoji.
fn needs_form(base: char) -> bool {
    "☠♀♂⚕⚖⚧⛹✈❄❤🌫🏋🏌🏳👁🕵🗨".contains(base)
}

/// The skin tones a joined emoji may have.
enum Tones {
    None,
    /// One on its first emoji, or none.
    First,
    /// One on each of its outer emoji, or none.
    Pair,
    /// Two different ones on its outer emoji.
    Differing,
}

fn is_listed(parts: &[Part]) -> bool {
    let [first, middle @ .., last] = parts else {
        return false;
    };
    let is_written_so = |p: &Part| p.has_form == (p.tone.is_none() && needs_form(p.base));
    if !parts.iter().all(is_written_so) || middle.iter().any(|p| p.tone.is_some()) {
        return false;
    }
    let mut bases = ['\0'; MOST_PARTS];
    for (base, part) in bases.iter_mut().zip(parts) {
        *base = part.base;
    }
    match tones(&bases[..parts.len()]) {
        Some(Tones::None) => first.tone.is_none() && last.tone.is_none(),
        Some(Tones::First) => last.tone.is_none(),
        Some(Tones::Pair) => first.tone.is_some() == last.tone.is_some(),
        Some(Tones::Differing) => {
            first.tone.is_some() && last.tone.is_some() && first.tone != last.tone
        }
        None => false,
    }
}

/// The tones the joined emoji of `bases` may have; None when it is not on the list.
fn tones(bases: &[char]) -> Option<Tones> {
    /// The professions, the hair and what a person holds or sits in.
    const THINGS: &str = "⚕⚖✈🌾🍳🍼🎓🎤🎨🏫🏭💻💼🔧🔬🚀🚒🦯🦰🦱🦲🦳🦼🦽";
    /// Those with a woman's and a man's form.
    const PEOPLE: &str = "⛹🏃🏄🏊🏋🏌👮👰👱👳👷💁💂💆💇🕵🙅🙆🙇🙋🙍🙎🚣🚴🚵🚶🤦🤵🤷🤸🤹🤽🤾🦸🦹🧍🧎🧏🧔🧖🧗🧘🧙🧚🧛🧜🧝";
    /// Those with both forms and no skin tone.
    const TONELESS: &str = "👯🤼🧞🧟";
    Some(match bases {
        ['👨' | '👩' | '🧑', thing] if THINGS.contains(*thing) => Tones::First,
        ['🧑', '🎄'] => Tones::First,
        [who, '♀' | '♂'] if PEOPLE.contains(*who) => Tones::First,
        [who, '♀' | '♂'] if TONELESS.contains(*who) => Tones::None,
        ['👨' | '👩', children @ ..] | ['👨', '👨' | '👩', children @ ..]
            if are_children(children) =>
        {
            Tones::None
        }
        ['👩', '👩', children @ ..] if are_children(children) => Tones::None,
        ['👨', '❤', '👨'] | ['👩', '❤', '👨' | '👩'] => Tones::Pair,
        ['👨', '❤', '💋', '👨'] | ['👩', '❤', '💋', '👨' | '👩'] => Tones::Pair,
        ['🧑', '🤝', '🧑'] => Tones::Pair,
        ['🧑', '❤', '🧑'] | ['🧑', '❤', '💋', '🧑'] => Tones::Differing,
        ['👨', '🤝', '👨'] | ['👩', '🤝', '👨' | '👩'] | ['🫱', '🫲'] => {
            Tones::Differing
        }
        ['❤', '🔥' | '🩹']
        | ['🏳', '🌈' | '⚧']
        | ['🏴', '☠']
        | ['🐈' | '🐦', '⬛']
        | ['🐕', '🦺']
        | ['🐻', '❄']
        | ['👁', '🗨']
        | ['😮', '💨']
        | ['😵', '💫']
        | ['😶', '🌫'] => Tones::None,
        _ => return None,
    })
}

/// The children of a family, in the one order the list has.
fn are_children(bases: &[char]) -> bool {
    matches!(bases, ['👦' | '👧'] | ['👦', '👦'] | ['👧', '👦' | '👧'])
}
