//! The render core of claude-game-bar.
//!
//! Given a snapshot of everything a render reads from outside (payload, environment,
//! clock, journal, state files, assets), the core returns the frame bytes and the state
//! writes. It performs no I/O of its own, so recorded 3.x inputs can be replayed exactly.
