#![allow(unused_parens)]

// Rollback over the core simulation. See docs/rollback.md.
//
// Timeline keeps the last few frames' states and inputs, so a frame's inputs can be corrected and the frames after
// it replayed. A Session is one peer of an online game: it simulates every frame as soon as it can, with the inputs
// it has for each peer and a prediction (no new press) for the ones it doesn't, and sends its own inputs to every
// other peer. When a peer's real inputs arrive and differ from the prediction, its timeline replays from there. A
// frame is confirmed once every peer's inputs for it are known; confirmed frames never change.
//
// Sessions do no IO: Session::update makes messages, the caller delivers them with Session::receive. A NetPeer is
// a machine of an online game as the game runs it (a session, its players' joins, which state to read for what): the
// game's window and the rollback harness's peers both.

pub use crossy_multi_core;

pub mod input;
pub mod timeline;
pub mod checksum;
pub mod message;
pub mod session;
pub mod reactions;
pub mod net_peer;

pub use input::{frame_player_inputs, peer_of, player_id, player_inputs, PeerId, PeerInput, PeerLife, RosterEvent, COORDINATOR, MAX_LOCAL_PLAYERS, MAX_PEERS, NEVER};
pub use timeline::Timeline;
pub use checksum::{checksum, encode_state, decode_state};
pub use message::{Inputs, Message, Welcome, MESSAGE_VERSION};
pub use reactions::{FiredKeys, ReactionCursor, ReactionKey};
pub use session::{Session, SessionConfig, SessionStats, UpdateResult, Desync, ConfirmedInputs};
pub use net_peer::NetPeer;
