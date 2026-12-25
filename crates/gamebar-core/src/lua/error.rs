//! Why a call into a script failed, in one line for the surface it was for.

use std::collections::BTreeSet;
use std::fmt;

/// What kind of failure it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The script raised it, or does not compile.
    Runtime,
    /// It ran past its time.
    Budget,
    /// It filled its memory; what the state holds can no longer be trusted.
    Memory,
}

/// The most characters of a message: a script can raise one as large as its memory.
const LONGEST: usize = 300;
/// The most different messages told of one skin. One that writes a number into each would never end.
pub(super) const MESSAGES: usize = 50;

/// The start of `text`, as long as a message may be.
pub(super) fn shortened(text: &str) -> &str {
    let end = text.char_indices().nth(LONGEST);
    &text[..end.map_or(text.len(), |(i, _)| i)]
}

/// What the user should know, each once.
#[derive(Clone, Default)]
pub(super) struct Notices {
    waiting: Vec<String>,
    told: BTreeSet<String>,
}

impl Notices {
    pub(super) fn tell(&mut self, notice: &str) {
        let notice = shortened(notice);
        if self.told.len() < MESSAGES && !self.told.contains(notice) {
            self.told.insert(notice.into());
            self.waiting.push(notice.into());
        }
    }

    /// Those that came since this was last asked.
    pub(super) fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.waiting)
    }
}

/// A failed call into a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    pub kind: ErrorKind,
    /// One line, with the file and line when Luau knows them. It holds the script's own text, so
    /// it must be cleaned before it is drawn.
    pub message: String,
}

impl ScriptError {
    /// An error that says the first line of `text`.
    pub(super) fn new(kind: ErrorKind, text: &str) -> Self {
        let line = text.lines().next().unwrap_or_default();
        Self {
            kind,
            message: shortened(line).to_string(),
        }
    }

    /// Whether the same call can end well another time.
    pub(super) fn is_passing(&self) -> bool {
        self.kind == ErrorKind::Budget
    }

    pub(super) fn from_lua(error: &mlua::Error) -> Self {
        let mut cause = error;
        while let mlua::Error::CallbackError { cause: inner, .. } = cause {
            cause = inner;
        }
        let (kind, text) = match cause {
            mlua::Error::MemoryError(_) => (ErrorKind::Memory, "ran out of memory".to_string()),
            mlua::Error::RuntimeError(text) => (ErrorKind::Runtime, text.clone()),
            mlua::Error::SyntaxError { message, .. } => (ErrorKind::Runtime, message.clone()),
            other => (ErrorKind::Runtime, other.to_string()),
        };
        Self::new(kind, &text)
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ScriptError {}
