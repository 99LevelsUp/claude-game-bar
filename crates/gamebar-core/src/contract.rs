//! The contract between the bar and the skins: the elements with their properties and layout rules,
//! the library, and the metrics with their types.
//!
//! A skin's manifest names the version it was written for. Every version only adds to the one
//! before, so a bar runs the skins of its own version and of all earlier ones.

/// The contract that this bar has.
pub const CONTRACT: i64 = 1;

/// Whether a skin written for `contract` can run; the error says why it cannot.
pub fn check(contract: i64) -> Result<(), String> {
    match contract {
        1..=CONTRACT => Ok(()),
        newer if newer > CONTRACT => Err(format!(
            "it is written for contract {newer} and this bar has contract {CONTRACT}; \
             a newer claude-game-bar is needed"
        )),
        other => Err(format!("there is no contract {other}")),
    }
}
