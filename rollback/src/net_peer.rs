// One machine of an online game as the game runs it: its session, its players joining and going, and which state
// to read for what. The game's window (windows/src/net_game.rs, which adds the socket, fake lag and logging) and
// every peer in the rollback harness are one of these, so the harness's soaks run what the game does. Bytes in and
// out, no IO, and nothing about drawing.

use crossy_multi_core::{GameState, PlayerId, PlayerInputs};

use crate::input::{peer_of, player_id, PeerId, PeerInput, MAX_LOCAL_PLAYERS};
use crate::message::Message;
use crate::session::{Session, SessionConfig, UpdateResult};

pub struct NetPeer {
    pub session : Session,
    // This machine's slots with a join asked for whose outcome isn't committed yet, each with the slot's
    // Session::join_frame when it was asked: the new join has gone in once that changes (until then it waits in the
    // session for a frame to go in), and its outcome is final once that frame is committed. (Waiting for the frame
    // from before, a join asked again while the session's stalled looked done at once: the player was reported gone
    // and their device freed, then joined with nothing driving them.)
    joining : [Option<u32>; MAX_LOCAL_PLAYERS],
    // Joins asked for before the session's joined (a machine joining waits for its welcome), and whether as bots: they
    // go in once it is. (Session::update takes nothing until then.)
    held_joins : [Option<bool>; MAX_LOCAL_PLAYERS],
    outgoing : Vec<(PeerId, Message)>,
}

impl NetPeer {
    // A machine in the session from its start.
    pub fn new(config : SessionConfig, start_state : GameState, map_seed : u32, founders : &[PeerId]) -> Self {
        Self::from_session(Session::new(config, start_state, map_seed, founders))
    }

    // A machine joining a session under way (Session::join).
    pub fn join(config : SessionConfig, map_seed : u32) -> Self {
        Self::from_session(Session::join(config, map_seed))
    }

    fn from_session(session : Session) -> Self {
        Self {
            session,
            joining : [None; MAX_LOCAL_PLAYERS],
            held_joins : [None; MAX_LOCAL_PLAYERS],
            outgoing : Vec::new(),
        }
    }

    pub fn local_peer(&self) -> PeerId {
        self.session.config.local_peer
    }

    // A player driven from this machine.
    pub fn is_local(&self, player : PlayerId) -> bool {
        peer_of(player) == self.local_peer()
    }

    // The coordinator asks for a peer to be removed now (a leave notice or timeout), rather than waiting.
    pub fn request_remove(&mut self, peer : PeerId) -> bool {
        self.session.request_remove(peer)
    }

    // A slot's join is asked for and its outcome isn't committed yet.
    pub fn is_joining(&self, slot : usize) -> bool {
        self.joining[slot].is_some()
    }

    // A message that arrived from peer `from`. Taken if it's a message (of this version) and says it's from them;
    // anything else is dropped, like a lost packet.
    pub fn receive(&mut self, from : PeerId, bytes : &[u8]) -> bool {
        let Some(message) = Message::decode(bytes) else {
            return false;
        };
        if message.from() != from {
            return false;
        }
        self.session.receive(&message);
        true
    }

    // One update: this machine's players' presses and joins (by player id: its slots' players). A slot sends no
    // presses until its player is in the committed state, so nothing moves a player nobody's drawing yet; a join asked
    // for before the machine's in the session waits for it. Then `gone` is this machine's players with no player in
    // the committed state and no join waiting (turned away when the game was full, left, drowned in the lobby, or
    // never joined): whatever drives them can stop.
    pub fn update(&mut self, inputs : &PlayerInputs, gone : &mut Vec<PlayerId>) -> UpdateResult {
        let local = self.local_peer();
        let joined = self.session.is_joined();
        let in_game = self.local_players_committed();
        let mut input = PeerInput::default();
        for slot in 0..MAX_LOCAL_PLAYERS {
            let player = player_id(local, slot);
            let mut joins = false;
            for join in inputs.joins.iter() {
                if join.player == player {
                    joins = true;
                    if joined {
                        input.join(slot, join.bot);
                    }
                    else {
                        self.held_joins[slot] = Some(join.bot);
                    }
                }
            }
            if joined {
                if let Some(bot) = self.held_joins[slot] {
                    self.held_joins[slot] = None;
                    joins = true;
                    input.join(slot, bot);
                }
            }
            if joins {
                if self.joining[slot].is_none() {
                    self.joining[slot] = Some(self.session.join_frame(slot));
                }
            }
            else if self.joining[slot].is_none() && in_game[slot] {
                input.inputs[slot] = inputs.get(player);
            }
        }
        let result = self.session.update(input);

        let committed_frame = self.session.committed_frame();
        let in_game = self.local_players_committed();
        gone.clear();
        for slot in 0..MAX_LOCAL_PLAYERS {
            let player = player_id(local, slot);
            match self.joining[slot] {
                Some(asked_at) => {
                    let join_frame = self.session.join_frame(slot);
                    if join_frame != asked_at && committed_frame >= join_frame {
                        self.joining[slot] = None;
                        if !in_game[slot] {
                            gone.push(player);
                        }
                    }
                }
                None => {
                    if !in_game[slot] {
                        gone.push(player);
                    }
                }
            }
        }
        result
    }

    // What to send, encoded: (to, bytes).
    pub fn drain_outgoing(&mut self, out : &mut Vec<(PeerId, Vec<u8>)>) {
        self.session.drain_outgoing(&mut self.outgoing);
        for (to, message) in self.outgoing.drain(..) {
            let mut bytes = Vec::new();
            message.encode(&mut bytes);
            out.push((to, bytes));
        }
    }

    // The predicted present: the session's newest frame, with this machine's own input at once and everyone else's
    // guessed until it arrives. A rollback can rewrite it.
    pub fn predicted(&self) -> &GameState {
        self.session.state()
    }

    // The committed frame: the last one with every input, about one one-way trip behind the predicted present. It
    // only moves forward, and its state can't change (but for a peer being removed). Outcomes come from here: shown
    // as predicted, a toad in a car's path before we hear it hopped away dies and comes back, and the round it was
    // ending flashes up its winner and goes on.
    pub fn committed(&self) -> &GameState {
        // Always kept: the session never runs more than its history past the confirmed frame, which is at most the
        // committed one.
        match self.session.state_at(self.session.committed_frame()) {
            Some(state) => state,
            None => panic!("committed frame {} isn't kept (top {})", self.session.committed_frame(), self.session.frame()),
        }
    }

    // What's seen moving: the predicted present, except while it's in another round than the committed frame (the
    // next round, or back at the lobby, before that's committed), when it's the committed frame, so the scene only
    // changes once it's sure to. Nobody's input matters across the boundary. (The lobby and the end screens are all
    // round 0, so going back to the lobby is told apart by the state.)
    pub fn view(&self) -> &GameState {
        let committed = self.committed();
        let predicted = self.predicted();
        if committed.get_round_id() != predicted.get_round_id()
            || committed.rules_state.fst.in_lobby() != predicted.rules_state.fst.in_lobby() {
            return committed;
        }
        predicted
    }

    // Which of this machine's slots have a player in the committed state.
    fn local_players_committed(&self) -> [bool; MAX_LOCAL_PLAYERS] {
        let committed = self.committed();
        let mut in_game = [false; MAX_LOCAL_PLAYERS];
        for slot in 0..MAX_LOCAL_PLAYERS {
            in_game[slot] = committed.player_states.contains(player_id(self.local_peer(), slot));
        }
        in_game
    }
}

#[cfg(test)]
mod tests;
