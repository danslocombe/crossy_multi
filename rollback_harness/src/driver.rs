// What presses the buttons for one peer's players in a run: bots (core's bot.rs) or random presses in rounds,
// every player walking to the raft in the lobby (lobby_press), and joining as the game's input controller does,
// through the peer's NetPeer. Checks what the NetPeer says about joins as it goes (Driver::check).

use crossy_rollback::crossy_multi_core::bot::{Bot, BotParams, BotSearch};
use crossy_rollback::crossy_multi_core::crossy_ruleset::CrossyRulesetFST;
use crossy_rollback::crossy_multi_core::map::river::lobby_raft_x;
use crossy_rollback::crossy_multi_core::{GameState, Input, Join, PlayerId, PlayerInputs, Pos, CoordPos, ALL_INPUTS};
use crossy_rollback::{player_id, NetPeer, PeerId, MAX_LOCAL_PLAYERS};

use crate::rng;
use crate::scenario::{InputMode, Scenario};

// A peer's players: its first players_per_peer slots.
pub fn peer_players(scenario : &Scenario, peer : usize) -> [Option<PlayerId>; MAX_LOCAL_PLAYERS] {
    let mut players = [None; MAX_LOCAL_PLAYERS];
    for slot in 0..scenario.players_per_peer {
        players[slot] = Some(player_id(PeerId(peer as u8), slot));
    }
    players
}

#[derive(Debug, Clone, Copy)]
enum Slot {
    Empty,
    // Index into Driver::bots.
    Bot(usize),
    Random(PlayerId),
}

// Presses the buttons for one peer's players and asks for them to join, as the game's input controller does
// (PlayerInputs by player id, through the peer's NetPeer): from its first update, before a joining machine's welcome
// too (as someone pressing while it connects: the NetPeer holds the join), and with rejoin_ms, again after the
// NetPeer reports a player gone (the game frees their device; pressing joins again).
pub struct Driver {
    search : BotSearch,
    bots : Vec<Bot>,
    slots : [Slot; MAX_LOCAL_PLAYERS],
    players : [Option<PlayerId>; MAX_LOCAL_PLAYERS],
    // The update each slot last asked to join on, and the peer's committed frame then (or when it got into the
    // session, for joins asked before).
    asked : [Option<u32>; MAX_LOCAL_PLAYERS],
    asked_committed : [u32; MAX_LOCAL_PLAYERS],
    // Reported gone since the slot last asked: nothing's driving the player.
    out : [bool; MAX_LOCAL_PLAYERS],
    // The peer was in the session at the last check.
    was_joined : bool,
}

// A join is in or turned away (NetPeer::is_joining) by the time the peer's committed frame is this far past the one
// when it was asked: it goes into the next frame the peer simulates, which is at most the prediction window (plus
// input delay) past the committed frame.
const JOIN_RESOLVE_FRAMES : u32 = 72;

impl Driver {
    pub fn new(scenario : &Scenario, peer : usize) -> Self {
        let mut bots = Vec::new();
        let mut slots = [Slot::Empty; MAX_LOCAL_PLAYERS];
        let players = peer_players(scenario, peer);
        for slot in 0..MAX_LOCAL_PLAYERS {
            if let Some(player_id) = players[slot] {
                let is_bot = match scenario.inputs {
                    InputMode::Bots => true,
                    InputMode::Random => false,
                    // Every other player, counting through the peers' players in turn.
                    InputMode::Mixed => (peer * scenario.players_per_peer + slot) % 2 == 0,
                };
                if is_bot {
                    slots[slot] = Slot::Bot(bots.len());
                    bots.push(Bot::new(player_id, BotParams::default()));
                }
                else {
                    slots[slot] = Slot::Random(player_id);
                }
            }
        }

        Self {
            search : BotSearch::new(),
            bots,
            slots,
            players,
            asked : [None; MAX_LOCAL_PLAYERS],
            asked_committed : [0; MAX_LOCAL_PLAYERS],
            out : [false; MAX_LOCAL_PLAYERS],
            was_joined : false,
        }
    }

    // This update's presses: bots think from the peer's current (predicted) state, as they would in the game. Outside
    // rounds everyone plays as lobby_press says.
    pub fn input(&mut self, scenario : &Scenario, update : u32, peer : &NetPeer) -> PlayerInputs {
        let state = peer.predicted();
        let mut inputs = PlayerInputs::new();
        for slot in 0..MAX_LOCAL_PLAYERS {
            let Some(player_id) = self.players[slot] else {
                continue;
            };
            let mut press = match self.slots[slot] {
                Slot::Empty => Input::None,
                Slot::Bot(i) => self.search.think(&mut self.bots[i], state, peer.session.map()),
                Slot::Random(player_id) => random_press(scenario, player_id, update),
            };
            if let Some(lobby) = lobby_press(scenario, state, player_id, update) {
                press = lobby;
            }
            inputs.set(player_id, press);
        }
        if peer.session.is_removed() {
            return inputs;
        }

        let rejoin_updates = scenario.rejoin_ms * 60 / 1000;
        for slot in 0..MAX_LOCAL_PLAYERS {
            let Some(player_id) = self.players[slot] else {
                continue;
            };
            let ask = match self.asked[slot] {
                None => true,
                Some(at) => rejoin_updates > 0 && self.out[slot] && update >= at + rejoin_updates,
            };
            if ask {
                let bot = matches!(self.slots[slot], Slot::Bot(_));
                inputs.joins.push(Join { player : player_id, bot });
                self.asked[slot] = Some(update);
                self.asked_committed[slot] = peer.session.committed_frame();
                self.out[slot] = false;
            }
        }
        inputs
    }

    // After the peer's update: notes the players it reported gone, and checks what it says about joins. A player
    // reported gone (nothing drives them now) mustn't then be in the game without asking again, and every join is
    // in or turned away in time. (Removing a peer can change committed frames, so a player can come back: not
    // checked once anyone's been removed.)
    pub fn check(&mut self, peer : &NetPeer, gone : &[PlayerId]) -> Option<String> {
        // Joins asked before the welcome go in once it's come: count their time from then.
        if !self.was_joined && peer.session.is_joined() {
            self.was_joined = true;
            for slot in 0..MAX_LOCAL_PLAYERS {
                self.asked_committed[slot] = peer.session.committed_frame();
            }
        }
        if !peer.session.is_joined() {
            for slot in 0..MAX_LOCAL_PLAYERS {
                if self.asked[slot].is_some() && gone.contains(&player_id(peer.local_peer(), slot)) {
                    return Some(format!("slot {}'s join, asked before the welcome, was reported gone (its device freed)", slot));
                }
            }
            return None;
        }
        let mut any_removed = false;
        for life in peer.session.lives().iter() {
            if life.is_removed() {
                any_removed = true;
            }
        }
        let committed = peer.committed();
        let mut failure = None;
        for slot in 0..MAX_LOCAL_PLAYERS {
            let Some(player_id) = self.players[slot] else {
                continue;
            };
            if self.asked[slot].is_none() {
                continue;
            }
            if self.out[slot] && committed.player_states.contains(player_id) && !any_removed && failure.is_none() {
                failure = Some(format!("{:?} was reported gone (its device freed), then joined the game without asking again (committed frame {})",
                    player_id, peer.session.committed_frame()));
            }
            if gone.contains(&player_id) {
                self.out[slot] = true;
            }
            if peer.is_joining(slot) && peer.session.committed_frame() > self.asked_committed[slot] + JOIN_RESOLVE_FRAMES && failure.is_none() {
                failure = Some(format!("{:?}'s join, asked at committed frame {}, still isn't in or turned away at {}",
                    player_id, self.asked_committed[slot], peer.session.committed_frame()));
            }
        }
        failure
    }
}

// The lobby's rows (core's map, generate_lobby): open ground down to LOBBY_BANK_Y, then the river the raft is on
// (rows 14 to 17).
const LOBBY_BANK_Y : i32 = 13;
const LOBBY_RAFT_TOP_Y : i32 = 14;

// How every player plays outside rounds, bot or not (None in a round: the bot or random player plays).
// - In the lobby: walk to the raft and board it, a press now and then a random direction instead (lobby_wander:
//   into the river, they drown and are out of the game until they join again), and on the raft mostly wait
//   (raft_wander a tick: hopping off holds everyone up, or drowns them), moving back off its front row.
// - On the end screens: random presses (the winner walks about the lobby: onto the river too).
fn lobby_press(scenario : &Scenario, state : &GameState, player_id : PlayerId, update : u32) -> Option<Input> {
    let seed = rng::hash(scenario.net_seed, 0x6c6f_6262_79, player_id.0 as u64);
    let roll = rng::hash_unit(seed, update as u64, 0);
    let random_dir = ALL_INPUTS[(rng::hash(seed, update as u64, 1) % 4) as usize];
    match &state.rules_state.fst {
        CrossyRulesetFST::Lobby { .. } => {}
        CrossyRulesetFST::EndWinner(_) | CrossyRulesetFST::EndAllLeft(_) => {
            if roll < scenario.press_rate {
                return Some(random_dir);
            }
            return Some(Input::None);
        }
        _ => return None,
    }

    let Some(player) = state.get_player(player_id) else {
        return Some(Input::None);
    };
    if !player.can_move() {
        return Some(Input::None);
    }
    match player.pos {
        Pos::Lillipad(raft) => {
            if roll < scenario.raft_wander {
                return Some(random_dir);
            }
            if raft.y == LOBBY_RAFT_TOP_Y && rng::hash_unit(seed, update as u64, 2) < scenario.press_rate {
                return Some(Input::Down);
            }
            Some(Input::None)
        }
        Pos::Coord(pos) => {
            if roll >= scenario.press_rate {
                return Some(Input::None);
            }
            if rng::hash_unit(seed, update as u64, 3) < scenario.lobby_wander {
                return Some(random_dir);
            }
            Some(towards_raft(state, player_id, pos))
        }
        Pos::Absolute(_) => Some(Input::None),
    }
}

// A step to a column above the raft (one of its four by player, so they don't all queue for one), then onto it.
fn towards_raft(state : &GameState, player_id : PlayerId, pos : CoordPos) -> Input {
    let raft_x = lobby_raft_x(&state.rules_state.fst);
    if pos.y > LOBBY_BANK_Y {
        return Input::None;
    }
    // Over the raft (core's lobby_raft_at_pos: within 0.9 of one of its tiles).
    let x = pos.x as f64;
    if pos.y == LOBBY_BANK_Y && x > raft_x - 0.9 && x < raft_x + 3.9 {
        return Input::Down;
    }
    let column = (player_id.0 / MAX_LOCAL_PLAYERS as u8 + player_id.0 % MAX_LOCAL_PLAYERS as u8) % 4;
    let target_x = raft_x.round() as i32 + column as i32;
    if pos.x < target_x {
        Input::Right
    }
    else if pos.x > target_x {
        Input::Left
    }
    else {
        Input::Down
    }
}

fn random_press(scenario : &Scenario, player_id : PlayerId, update : u32) -> Input {
    let seed = rng::hash(scenario.net_seed, 0x7072_6573_73, player_id.0 as u64);
    if rng::hash_unit(seed, update as u64, 0) >= scenario.press_rate {
        return Input::None;
    }
    match rng::hash(seed, update as u64, 1) % 10 {
        0..=4 => Input::Up,
        5 | 6 => Input::Left,
        7 | 8 => Input::Right,
        _ => Input::Down,
    }
}
