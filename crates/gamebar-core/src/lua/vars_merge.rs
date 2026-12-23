//! How the variables of a session and those in the file come together.
//!
//! Three states tell who changed a variable: the file as the session last saw it, the session's own
//! changes to that, and the file as it is now. What both changed is the file's. Nothing depends on
//! when it happened.

use std::collections::BTreeMap;
use std::fmt;

use super::literal::{Key, Literal};

/// The most bytes that all of a skin's variables may take in the file.
pub const MOST: usize = 1 << 20;
/// The most entries that all of a skin's variables may have together: each variable is one, and so is
/// each entry of a table in it. A small one takes hundreds of bytes in memory and two in the file.
pub const ENTRIES: usize = 10_000;

/// The variables that are stored, without defaults.
pub type Stored = BTreeMap<Key, Literal>;

/// Changed variables, a removed one as None.
pub type Changes = BTreeMap<Key, Option<Literal>>;

/// The limit that all variables together would be over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    Bytes,
    Entries,
}

impl fmt::Display for Over {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Over::Bytes => write!(f, "{MOST} bytes"),
            Over::Entries => write!(f, "{ENTRIES} entries"),
        }
    }
}

/// What came of a merge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merged {
    pub vars: Stored,
    /// The changes there was no room for.
    pub left_out: BTreeMap<Key, Over>,
}

const HEAD: &str = "{\n";
const TAIL: &str = "}\n";

/// The line of one variable. It does not depend on any other.
fn line(key: &Key, value: &Literal) -> String {
    format!("\t{} = {},\n", key.write(), value.write())
}

/// The file that holds `vars`.
pub fn text_of(vars: &Stored) -> String {
    let lines: String = vars.iter().map(|(key, value)| line(key, value)).collect();
    format!("{HEAD}{lines}{TAIL}")
}

/// What variables take.
#[derive(Clone, Copy, Default)]
struct Size {
    bytes: i64,
    entries: i64,
}

impl Size {
    fn of(key: &Key, value: Option<&Literal>) -> Size {
        value.map_or(Size::default(), |value| Size {
            bytes: line(key, value).len() as i64,
            entries: 1 + value.entries() as i64,
        })
    }

    fn plus(self, other: Size) -> Size {
        Size {
            bytes: self.bytes + other.bytes,
            entries: self.entries + other.entries,
        }
    }

    fn minus(self, other: Size) -> Size {
        self.plus(Size {
            bytes: -other.bytes,
            entries: -other.entries,
        })
    }

    fn in_measure(self, over: Over) -> i64 {
        match over {
            Over::Bytes => self.bytes,
            Over::Entries => self.entries,
        }
    }

    fn of_all(vars: &Stored) -> Size {
        let frame = Size {
            bytes: (HEAD.len() + TAIL.len()) as i64,
            entries: 0,
        };
        let sizes = vars.iter().map(|(key, value)| Size::of(key, Some(value)));
        sizes.fold(frame, Size::plus)
    }

    fn over(self) -> Option<Over> {
        if self.bytes > MOST as i64 {
            Some(Over::Bytes)
        } else if self.entries > ENTRIES as i64 {
            Some(Over::Entries)
        } else {
            None
        }
    }
}

/// The limit that `vars` are over, written as the bar writes them.
pub fn over(vars: &Stored) -> Option<Over> {
    Size::of_all(vars).over()
}

/// Puts a session's `changes` to `base` into what the file has now. A variable that the file has
/// otherwise than both `base` and the change stays as it is there. When all together are over a limit,
/// the change that grew most in it is left out, then the next, until the rest fits; `file` alone has to
/// fit.
pub fn merge(base: &Stored, changes: &Changes, file: &Stored) -> Merged {
    if changes.is_empty() {
        return Merged {
            vars: file.clone(),
            left_out: BTreeMap::new(),
        };
    }
    let mut all = Size::of_all(file);
    let mut own = BTreeMap::new();
    for (key, value) in changes {
        let there = file.get(key);
        if there != base.get(key) || there == value.as_ref() {
            continue;
        }
        let growth = Size::of(key, value.as_ref()).minus(Size::of(key, there));
        all = all.plus(growth);
        own.insert(key, (value, growth));
    }
    // What leaves first is at the end.
    let mut grown = [Over::Bytes, Over::Entries].map(|over| {
        let growths = own.iter();
        let growths = growths.map(|(key, (_, growth))| (growth.in_measure(over), *key));
        let mut grown: Vec<_> = growths.filter(|(growth, _)| *growth > 0).collect();
        grown.sort_unstable();
        grown
    });
    let mut left_out = BTreeMap::new();
    while let Some(over) = all.over() {
        let Some((_, key)) = grown[over as usize].pop() else {
            break;
        };
        // It can be gone already, for the other measure.
        if let Some((_, growth)) = own.remove(key) {
            all = all.minus(growth);
            left_out.insert(key.clone(), over);
        }
    }
    let mut vars = file.clone();
    for (key, (value, _)) in own {
        match value {
            Some(value) => vars.insert(key.clone(), value.clone()),
            None => vars.remove(key),
        };
    }
    Merged { vars, left_out }
}
