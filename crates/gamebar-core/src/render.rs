//! Render one session's bar: the selected skin, loaded, its parameters resolved for this render's
//! values, fitted to the width and the row budget, and drawn, with a warning line under it while
//! any part of it needs the user's attention.

use crate::host::Host;
use crate::js::Value;

/// A session's script state, kept between renders: each script node's state by node path, in the
/// order first stored.
#[derive(Clone, Debug, Default)]
pub struct ScriptState(pub Vec<(String, Value)>);

/// How the skin's scripts run.
pub enum Scripts<'a> {
    /// Not at all (the read-only self-render of a tick).
    Off,
    /// With no state kept between renders.
    Fresh,
    /// With this session's state, kept between renders.
    Kept(&'a mut ScriptState),
}

/// Where the warning store keeps when each warning first appeared.
pub enum WarningStore<'a> {
    /// In memory, for as long as the process lives.
    Memory(&'a mut crate::js::Obj),
    /// In a state file.
    File(String),
}

/// What to draw.
pub struct RenderOptions<'a> {
    /// The session's payload (undefined for a blank render).
    pub data: Value,
    /// Seconds since the epoch, with a fraction.
    pub now: f64,
    /// Draw the skin empty: every metric at its empty value, a calm reaction, no scripts.
    pub blank: bool,
    /// A fixed session (`{ values, reaction }`) drawn instead of what the payload gives.
    pub session: Option<Value>,
    pub warning_store: WarningStore<'a>,
    pub scripts: Scripts<'a>,
}

/// The bar's lines, without newlines.
pub fn render_session<H: Host + ?Sized>(
    _host: &mut H,
    _options: RenderOptions<'_>,
) -> Result<Vec<String>, String> {
    Err("the render is not ported yet".into())
}
