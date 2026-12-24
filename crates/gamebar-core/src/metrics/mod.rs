//! Metric values: everything a session reports, from its payload, its journal and the machine,
//! turned into raw values keyed by the metric catalogue. `registry` collects them.

pub mod account;
pub mod activity;
pub mod catalogue;
pub mod format;
pub mod history;
pub mod journal;
pub mod models;
pub mod ratelimits;
#[cfg(test)]
mod ratelimits_tests;
pub mod reaction;
pub mod registry;
#[cfg(test)]
mod registry_tests;
pub mod session;
pub mod shared;
pub mod subagents;
pub mod system;
pub mod tasks;
#[cfg(test)]
pub(crate) mod testhost;
pub mod value;

use serde_json::Value;

use crate::host::{Host, observe};

/// The wall clock in milliseconds, for the reads that use it instead of the render's `now` (a
/// recorded render keeps each reading).
pub fn wall_clock<H: Host + ?Sized>(host: &mut H) -> Result<f64, String> {
    observe(host, "clock.wall", |h| h.live("clock.wall", &Value::Null))?
        .as_f64()
        .ok_or_else(|| "clock.wall: not a number".to_owned())
}
