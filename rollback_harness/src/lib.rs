#![allow(unused_parens)]

// Plays rollback sessions (crossy_rollback) against each other over a fake network and checks them against a
// reference simulation. See docs/rollback.md.
//
// Each peer runs its game loop by its own clock; messages between them are delayed, reordered, lost and duplicated
// as the Scenario says; bots or random presses drive the players. Every frame a peer confirms must have the same
// inputs on every peer, and the same state as the reference run (the start state simulated with those inputs).
// Everything is deterministic: a scenario's text reproduces its run exactly.

pub mod rng;
pub mod scenario;
pub mod net;
pub mod driver;
pub mod run;

pub use scenario::{Scenario, InputMode, Freeze, Outage, Cut, PeerEvent, Phase};
pub use run::{run, Report, PeerReport};
