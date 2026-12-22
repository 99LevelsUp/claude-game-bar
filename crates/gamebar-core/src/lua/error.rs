//! Why a call into a script failed, in one line for the surface it was for.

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

/// A failed call into a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    pub kind: ErrorKind,
    /// One line, with the file and line when Luau knows them. It holds the script's own text, so
    /// it must be cleaned before it is drawn.
    pub message: String,
}

impl ScriptError {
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
        let line = text.lines().next().unwrap_or_default();
        Self {
            kind,
            message: line.to_string(),
        }
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ScriptError {}
