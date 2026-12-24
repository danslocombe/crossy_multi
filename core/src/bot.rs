// Bots: a player driven by a search over what it can do in the next few seconds.
//
// Each tick a bot's player stands still, it searches (A*) over its own moves, stepping its PlayerState with the same
// step and should_kill as the simulation, at future ticks (cars and logs are a function of time, so it sees them
// exactly; other players are frozen where they are). Nodes are the bot standing still at a tick; edges wait a tick
// or hop (nine ticks, longer sliding on ice), and an edge that dies on any of its ticks is dropped.
//
// The score of a path, lower is better, is a sum of weighted terms in sixteenths of a tick (BotParams):
//
//   g (so far): every tick costs SCORE_PER_TICK; ticks on roads and rivers cost exposure_per_tick more; ticks near
//               the bottom of the screen cost bottom_per_tick more per row into the last bottom_rows; pushing
//               another player costs push_cost (bots are polite: they only push when nothing else will do); ticks
//               on a road or river next to another player (one with a lower id: bots give way to those, so two
//               bots don't both hold back) cost crowd_per_tick more, so bots spread out before crossing.
//   h (to go):  the ticks from where it stands to the top of the distance field, ignoring cars and logs (a hop is
//               nine ticks, a slide eight more per tile, sideways along a river is free as a log might carry you). Never
//               more than the real time, so plain A* would find the fastest safe way up; it's weighted by
//               h_weight_percent (weighted A*) so the search dives towards progress instead of trying every wait
//               everywhere first (a twenty lane road needs a plan for the whole crossing), at the cost of paths
//               that can be a little slower than the best.
//
// Aggression and defence (BotParams, off by default):
//
//   kill_reward:  a push that kills someone (checked with the rules: the victim, frozen where they are, pushed and
//                 followed until they've stood kill_window_ticks) takes kill_reward off the path's score, once per
//                 path; other pushes cost push_cost. To find kills, h is the lesser of the ticks to the top and the
//                 ticks to the top by way of an attack tile (where a hop would push someone within hunt_range_tiles
//                 onto a road or river), less the reward: a big reward pulls the bot to a victim by the water.
//   threat:       ticks on a tile where another player could push the bot onto a road or river cost
//                 threat_per_tick (they're next to it now) or threat_reach_per_tick (one hop from that).
//
// A node is a goal once it has reached the safe row past the next road or river (or, with none within climb_rows,
// climbed climb_rows: one hazard at a time, as a person would, not two rivers' worth of logs in one plan) or
// reached horizon_ticks, standing on safe ground (not a road or
// river, so it plans whole crossings) where standing safe_wait_ticks more doesn't kill it. The bot presses the first
// input on the path to the first goal popped. Out of budget (or nodes), it goes towards the node that got furthest
// (lowest h, then the latest), preferring nodes that would be goals but for climbing: safe ground it can stand on.
//
// Playing like a person, rather than perfectly (BotParams, all off by default):
//
//   hop_gap, hazard_hop_gap, hesitate: after landing a bot waits a while before it hops again (less on roads and
//                       rivers, and on safe ground now and then much longer). Drawn from the bot's own random numbers keyed by the tick it landed, inside the
//                       search, which plans round them: they slow a bot down but never kill it.
//   car_margin_tiles:   the search treats cars as wider than they are, so a cautious bot never cuts it fine.
//   mistakes:           now and then a planned hop is pressed a few ticks early or late, off the plan (it plans again
//                       once it lands). This is how bots misjudge a gap and die.
//   horizon_ticks, node_budget: how far ahead it looks.
//
// Thinking doesn't allocate per node or per search: the nodes, the open heap, the seen table, the field and each bot's
// plan are made once, fixed size (core/tests/bot_alloc.rs).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::hash::Hash;

use froggy_rand::FroggyRand;

use crate::crossy_ruleset::{should_kill, CrossyRulesetFST, RulesState, SCREEN_KILL_BUFFER, SCREEN_Y_BUFFER};
use crate::game::{CoordPos, GameState, Input, PlayerId, Pos, ALL_INPUTS};
use crate::map::road::CAR_KILL_DISTANCE;
use crate::map::{Map, RowType};
use crate::player::{ice_slide_input, MoveState, PlayState, PlayerState, StepContext};
use crate::SCREEN_SIZE;

mod flies;

#[cfg(test)]
mod tests;

// Scores are in sixteenths of a tick.
pub const SCORE_PER_TICK : i32 = 16;

// A hop pressed on one tick lands (and can hop again) nine ticks later; each tile more it slides on ice takes eight.
const HOP_TICKS : i32 = 9;
const SLIDE_TICKS : i32 = 8;

// A random number of ticks from min to max: the sum of n uniform draws (as froggy_rand's gen_froggy and the client's
// FroggyGenArgs), so n = 1 is uniform and more bunches towards the middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickRange {
    pub min : i32,
    pub max : i32,
    pub n : u32,
}

impl TickRange {
    pub const ZERO : TickRange = TickRange { min : 0, max : 0, n : 1 };

    fn sample<T : Hash>(self, rand : &FroggyRand, key : T) -> i32 {
        if self.max <= self.min {
            return self.min.max(0);
        }
        let x = rand.gen_froggy(key, self.min as f64, self.max as f64 + 1.0, self.n.max(1));
        (x.floor() as i32).clamp(self.min, self.max).max(0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BotParams {
    // Extra score for each tick on a road or river row: waiting between lanes is fragile.
    pub exposure_per_tick : i32,
    // Extra score for each tick per row into the last bottom_rows rows above the kill line at the bottom of the screen.
    pub bottom_per_tick : i32,
    pub bottom_rows : i32,
    // A node is a goal once it's this many rows above where the bot started...
    pub climb_rows : i32,
    // ...or this many ticks ahead,
    pub horizon_ticks : i32,
    // and it can stand there this many ticks without dying.
    pub safe_wait_ticks : i32,
    // Extra score for each push of another player.
    pub push_cost : i32,
    // Extra score for each tick on a road or river next to (or diagonally next to) a player with a lower id.
    pub crowd_per_tick : i32,
    // Nodes made per search at most (up to MAX_NODES), and ticks stepped (edges, can_stand checks and kill checks): the
    // work a search can do, whatever its nodes cost (a wait is a tick, a hop nine, a slide or a kill check dozens).
    pub node_budget : usize,
    pub tick_budget : u32,
    // How much h counts against g: 100 is plain A*, more is greedier.
    pub h_weight_percent : i32,

    // Ticks it waits after landing before it hops again: on safe ground, and on a road or river (where people hurry;
    // a long gap there makes busy roads impossible to cross). It can hop sooner (hurry, to catch a log say) at
    // hurry_cost a tick of the gap skipped, so it only does when waiting would cost it more.
    pub hop_gap : TickRange,
    pub hazard_hop_gap : TickRange,
    pub hurry_cost : i32,
    // The chance, landing on safe ground, that it waits `hesitate` instead.
    pub hesitate_chance : f64,
    pub hesitate : TickRange,
    // Cars count as this many tiles wider on each side than the rules make them.
    pub car_margin_tiles : f64,
    // The chance each planned hop is pressed early or late, by 1 to mistake_max_ticks ticks.
    pub mistake_chance : f64,
    pub mistake_max_ticks : i32,

    // Score taken off for pushing someone to their death (counted if they die before they've stood kill_window_ticks
    // after landing), and how far away (tiles, either way) it looks for someone to push.
    pub kill_reward : i32,
    pub kill_window_ticks : i32,
    pub hunt_range_tiles : i32,
    // Extra score for each tick on a tile another player could push it from onto a road or river: from where they
    // are now, and from one hop away.
    pub threat_per_tick : i32,
    pub threat_reach_per_tick : i32,

    // Fidgeting in the countdown before a round: the chance each tick it hops, and how much it prefers each way
    // (among the ways open to it).
    pub fidget_chance : f64,
    pub fidget_up : f64,
    pub fidget_side : f64,
    pub fidget_down : f64,
}

impl Default for BotParams {
    fn default() -> Self {
        Self {
            exposure_per_tick : 4,
            bottom_per_tick : 8,
            bottom_rows : 4,
            climb_rows : 8,
            horizon_ticks : 180,
            safe_wait_ticks : 12,
            push_cost : 300 * SCORE_PER_TICK,
            crowd_per_tick : 2 * SCORE_PER_TICK,
            node_budget : 2048,
            tick_budget : 20000,
            h_weight_percent : 200,
            hop_gap : TickRange::ZERO,
            hazard_hop_gap : TickRange::ZERO,
            hurry_cost : 2 * SCORE_PER_TICK,
            hesitate_chance : 0.0,
            hesitate : TickRange::ZERO,
            car_margin_tiles : 0.0,
            mistake_chance : 0.0,
            mistake_max_ticks : 0,
            kill_reward : 0,
            kill_window_ticks : 6,
            hunt_range_tiles : 4,
            threat_per_tick : 0,
            threat_reach_per_tick : 0,
            fidget_chance : 0.0,
            fidget_up : 2.0,
            fidget_side : 1.0,
            fidget_down : 1.0,
        }
    }
}

// How the last think went, for debugging and tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThinkOutcome {
    #[default]
    // Not in a round, dead, or mid-hop: nothing to decide.
    Idle,
    // Found a goal.
    Goal,
    // Ran out of budget (or of nodes) first: went towards the best node found.
    Best,
    // Every move dies.
    NoMoves,
    // Pressed the next input of a plan that still holds.
    FollowPlan,
    // Pressing a planned hop early, or holding it to press it late.
    Mistake,
    // Wanted to search, but another bot had this tick: followed its plan, or stood, instead.
    Deferred,
    // Hopped about in the countdown before a round.
    Fidget,
}

// Why a bot searched instead of following its plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replan {
    // No plan (the first think, or the last search found nothing, or the plan was dropped for a mistake).
    NoPlan,
    // It got to the end of its plan.
    Ended,
    // It isn't where the plan expected (blocked, pushed, or the plan's tick was missed).
    NotWhereExpected,
    // The screen rose past what the plan expected.
    ScreenRose,
    // Another player near it moved since the plan was made.
    OthersMoved,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ThinkStats {
    pub outcome : ThinkOutcome,
    // Why it searched (None if it didn't), and whether it had to build the distance field (the screen moved).
    pub replan : Option<Replan>,
    pub field_built : bool,
    pub input : Option<Input>,
    pub expanded : u32,
    pub generated : u32,
    // Ticks stepped: by edges, and by can_stand checks.
    pub edge_ticks : u32,
    pub stand_ticks : u32,
    pub stand_checks : u32,
    // The chosen node: its tick, score and estimate, and whether its path kills someone.
    pub chosen_t : i32,
    pub chosen_g : i32,
    pub chosen_h : i32,
    pub chosen_kills : bool,
    // Attack tiles found (players it could push to their death from there).
    pub attack_tiles : u32,
}

pub const MAX_NODES : usize = 8192;
const SEEN_BITS : u32 = 15;
const SEEN_CAPACITY : usize = 1 << SEEN_BITS;

const FIELD_COLS : usize = SCREEN_SIZE as usize;
const FIELD_ROWS : usize = 56;
const FIELD_TILES : usize = FIELD_COLS * FIELD_ROWS;
// The distance field goes up to this many rows above the top of the screen. Has to stay within what the map has
// generated (map::GENERATE_AHEAD_ROWS).
const FIELD_ROWS_ABOVE_SCREEN : i32 = 24;
const FIELD_UNREACHABLE : i32 = i32::MAX / 4;
// A tile that can't get to the top (an ice section the field cuts through, or one that can't be crossed) still counts
// as getting there, at eight ticks a row plus this, so the field always points up as far as it can get.
const FIELD_STUCK_TICKS : i32 = 2000;
// h below the field, in ticks: worse than anything in it, without overflowing.
const H_UNREACHABLE_TICKS : i32 = 4000;

#[derive(Debug, Clone, Copy)]
struct Node {
    player : PlayerState,
    // Ticks from now.
    t : i32,
    g : i32,
    h : i32,
    // The rules' screen_y as the bot moves it (others are frozen, so only the bot moves it up).
    screen_y : i32,
    // The first tick it may hop again: its hop gap after landing.
    ready_t : i32,
    // Its path has pushed someone to their death (rewarded once).
    killed : bool,
    // What its path has paid for hurrying out of hop gaps (part of g), which the out-of-budget fallback counts too.
    hurry_paid : i32,
    // The node this one was reached from (NO_PARENT for the root), and what was pressed there.
    parent : u32,
    input : Input,
}

const NO_PARENT : u32 = u32::MAX;

#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    key : u64,
    g : i32,
    stamp : u32,
}

// Where a static move from a tile ends up and how many ticks it takes. tile is NO_TILE for no move.
#[derive(Debug, Clone, Copy)]
struct FieldMove {
    tile : u16,
    ticks : u16,
}

const NO_TILE : u16 = u16::MAX;

// Ticks from each tile to the top of the field, ignoring cars and logs: rows y_top to y_top + rows - 1, built by
// relaxing until nothing changes. Tiles that can't get to the top count as getting there with FIELD_STUCK_TICKS. Only depends on the map and the screen, so it's kept until those change.
struct DistanceField {
    // What it was built for: round, y_top, rows, invincible. None if never built.
    built_for : Option<(u8, i32, i32, bool)>,
    y_top : i32,
    rows : i32,
    solid : [bool; FIELD_TILES],
    moves : [[FieldMove; 4]; FIELD_TILES],
    dist : [i32; FIELD_TILES],
    // Ticks to the nearest attack tile (built each search, by the same moves), and whether there are any.
    attack_dist : [i32; FIELD_TILES],
    has_attacks : bool,
}

impl DistanceField {
    fn in_rows(&self, y : i32) -> bool {
        y >= self.y_top && y < self.y_top + self.rows
    }

    fn tile(&self, x : i32, y : i32) -> usize {
        (y - self.y_top) as usize * FIELD_COLS + x as usize
    }

    fn is_river(map : &Map, round_id : u8, y : i32) -> bool {
        matches!(map.get_row(round_id, y).row_type, RowType::River(_))
    }

    // Where a hop from `from` in `dir` ends up, sliding on along ice as the game does, ignoring cars, logs and players.
    fn static_move(&self, map : &Map, rules_state : &RulesState, frame_id : u32, from : CoordPos, dir : Input) -> FieldMove {
        let round_id = rules_state.fst.get_round_id();
        let to = from.apply_input(dir);
        if !self.in_rows(to.y) || map.solid(frame_id, rules_state, to) {
            return FieldMove { tile : NO_TILE, ticks : 0 };
        }

        // A log can carry you along a river for free.
        let sideways = dir == Input::Left || dir == Input::Right;
        let mut ticks = if sideways && Self::is_river(map, round_id, from.y) { 0 } else { HOP_TICKS };

        let mut prev = from;
        let mut cur = to;
        while let Some(slide) = ice_slide_input(map, round_id, Pos::Coord(prev), Pos::Coord(cur)) {
            let next = cur.apply_input(slide);
            if !self.in_rows(next.y) || map.solid(frame_id, rules_state, next) {
                break;
            }
            prev = cur;
            cur = next;
            ticks += SLIDE_TICKS;
        }

        FieldMove { tile : self.tile(cur.x, cur.y) as u16, ticks : ticks as u16 }
    }

    // Builds the field for this screen, unless it already is: whether it did.
    fn build(&mut self, map : &Map, rules_state : &RulesState, frame_id : u32, y_top : i32, rows : i32) -> bool {
        let key = (rules_state.fst.get_round_id(), y_top, rows, rules_state.config.invincible);
        if self.built_for == Some(key) {
            return false;
        }
        self.built_for = Some(key);
        self.y_top = y_top;
        self.rows = rows;

        let tiles = rows as usize * FIELD_COLS;
        for i in 0..tiles {
            let pos = CoordPos::new((i % FIELD_COLS) as i32, y_top + (i / FIELD_COLS) as i32);
            self.solid[i] = map.solid(frame_id, rules_state, pos);
            self.dist[i] = FIELD_UNREACHABLE;
            for d in 0..4 {
                self.moves[i][d] = if self.solid[i] {
                    FieldMove { tile : NO_TILE, ticks : 0 }
                }
                else {
                    self.static_move(map, rules_state, frame_id, pos, ALL_INPUTS[d])
                };
            }
        }

        for i in 0..tiles {
            if !self.solid[i] {
                self.dist[i] = if i < FIELD_COLS { 0 } else { (i / FIELD_COLS) as i32 * HOP_TICKS + FIELD_STUCK_TICKS };
            }
        }

        // Relax until nothing changes, sweeping down then up (most of the field settles in a few sweeps).
        let mut changed = true;
        let mut sweeps = 0;
        while changed && sweeps < 4 * FIELD_ROWS {
            changed = false;
            for i in 0..tiles {
                changed |= self.relax(i);
            }
            for i in (0..tiles).rev() {
                changed |= self.relax(i);
            }
            sweeps += 1;
        }

        true
    }

    fn relax(&mut self, i : usize) -> bool {
        let best = Self::relaxed(&self.dist, &self.moves[i], self.dist[i]);
        if best < self.dist[i] {
            self.dist[i] = best;
            true
        }
        else {
            false
        }
    }

    fn relaxed(dist : &[i32; FIELD_TILES], moves : &[FieldMove; 4], current : i32) -> i32 {
        let mut best = current;
        for m in moves {
            if m.tile != NO_TILE {
                let through = dist[m.tile as usize];
                if through < FIELD_UNREACHABLE && through + (m.ticks as i32) < best {
                    best = through + m.ticks as i32;
                }
            }
        }
        best
    }

    fn in_field(&self, coord : CoordPos) -> bool {
        self.in_rows(coord.y) && coord.x >= 0 && coord.x < FIELD_COLS as i32
    }

    // Attack tiles: where the bot could hop into a player within hunt_range_tiles of it and push them onto a road or
    // river (a tile, not a wall, behind them). Then from every tile the ticks to the top by way of one: to the attack
    // tile by the same moves as the climb, the hop, then the climb from where the victim stood. Players on logs are
    // left out.
    fn build_attacks(&mut self, world : &World, bot : &PlayerState) -> u32 {
        let tiles = self.rows as usize * FIELD_COLS;
        for i in 0..tiles {
            self.attack_dist[i] = FIELD_UNREACHABLE;
        }
        self.has_attacks = false;

        let bot_coord = match bot.pos {
            Pos::Coord(coord) => coord,
            _ => return 0,
        };

        let mut count = 0;
        for (id, other) in world.state.player_states.iter() {
            if id == bot.id || other.play != PlayState::Playing {
                continue;
            }
            let victim = match standing_tile(other) {
                Some(victim) => victim,
                None => continue,
            };
            if (victim.x - bot_coord.x).abs() > world.params.hunt_range_tiles || (victim.y - bot_coord.y).abs() > world.params.hunt_range_tiles {
                continue;
            }

            for dir in ALL_INPUTS {
                let behind = victim.apply_input(dir);
                let from = victim.apply_input(dir.invert());
                if !self.in_field(behind) || !self.in_field(from) {
                    continue;
                }
                if !is_hazard_row(world, behind.y) || self.solid[self.tile(behind.x, behind.y)] || self.solid[self.tile(from.x, from.y)] {
                    continue;
                }
                // From here: the hop (pushing them), then the climb from where they stood.
                let via = HOP_TICKS + self.dist[self.tile(victim.x, victim.y)];
                let tile = self.tile(from.x, from.y);
                if via < self.attack_dist[tile] {
                    self.attack_dist[tile] = via;
                }
                self.has_attacks = true;
                count += 1;
            }
        }

        if self.has_attacks {
            let mut changed = true;
            let mut sweeps = 0;
            while changed && sweeps < 4 * FIELD_ROWS {
                changed = false;
                for i in 0..tiles {
                    let best = Self::relaxed(&self.attack_dist, &self.moves[i], self.attack_dist[i]);
                    if best < self.attack_dist[i] {
                        self.attack_dist[i] = best;
                        changed = true;
                    }
                }
                for i in (0..tiles).rev() {
                    let best = Self::relaxed(&self.attack_dist, &self.moves[i], self.attack_dist[i]);
                    if best < self.attack_dist[i] {
                        self.attack_dist[i] = best;
                        changed = true;
                    }
                }
                sweeps += 1;
            }
        }

        count
    }

    // Ticks from (x, y) to the top by way of an attack tile, None if there's none it can get to.
    fn ticks_to_attack(&self, x : i32, y : i32) -> Option<i32> {
        if !self.has_attacks || !self.in_rows(y) {
            return None;
        }
        let dist = self.attack_dist[self.tile(x.clamp(0, FIELD_COLS as i32 - 1), y)];
        if dist < FIELD_UNREACHABLE { Some(dist) } else { None }
    }

    // Ticks from (x, y) to the top. Above the field counts as there; below it or boxed in, H_UNREACHABLE_TICKS.
    fn ticks_to_top(&self, x : i32, y : i32) -> i32 {
        if y < self.y_top {
            return 0;
        }
        if !self.in_rows(y) {
            return H_UNREACHABLE_TICKS;
        }
        let dist = self.dist[self.tile(x.clamp(0, FIELD_COLS as i32 - 1), y)];
        dist.min(H_UNREACHABLE_TICKS)
    }
}

pub const MAX_PLAN_STEPS : usize = 512;
use crate::player_id_map::MAX_PLAYERS;
// Another player moving within this many tiles (either way) of the bot or the rest of its plan makes it plan again (or
// within hunt_range_tiles, for a bot that hunts).
const REPLAN_NEAR_TILES : i32 = 2;

// A node on a bot's plan: where it expects to be standing, and the screen it expects, so many ticks after the plan
// was made, and what to press then.
#[derive(Debug, Clone, Copy)]
pub struct PlanStep {
    pub t : i32,
    pub expected : PlayerState,
    pub screen_y : i32,
    pub input : Input,
}

// A bot: the player it drives, how it plays, and its plan. Cars and logs move exactly as the search saw, so a plan
// holds until the bot isn't where it expected (blocked or pushed), the screen rises past what it expected, or
// another player near it has moved: then it searches again.
pub struct Bot {
    pub player_id : PlayerId,
    pub params : BotParams,
    plan_frame_id : u32,
    plan_len : usize,
    plan : Box<[PlanStep]>,
    // Where the players were standing (or hopping to) when the plan was made, by bucket (PlayerIdMap).
    others : [Option<(PlayerId, Pos)>; MAX_PLAYERS],
    // The tick it was last seen landing (standing after moving): hop gaps count from here.
    landed_frame : u32,
    was_moving : bool,
    // A planned hop it's holding to press late (a mistake): what, and on which tick.
    late_press : Option<(Input, u32)>,
    // How its last search went (for debug views).
    pub last_search : ThinkStats,
}

impl Bot {
    pub fn new(player_id : PlayerId, params : BotParams) -> Self {
        let empty = PlanStep {
            t : 0,
            expected : PlayerState::new(player_id, Pos::new_coord(0, 0)),
            screen_y : 0,
            input : Input::None,
        };

        Self {
            player_id,
            params,
            plan_frame_id : 0,
            plan_len : 0,
            plan : vec![empty; MAX_PLAN_STEPS].into_boxed_slice(),
            others : [None; MAX_PLAYERS],
            landed_frame : 0,
            was_moving : false,
            late_press : None,
            last_search : ThinkStats::default(),
        }
    }

    // The plan it's following: where it expects to stand, so many ticks after plan_frame_id.
    pub fn plan(&self) -> &[PlanStep] {
        &self.plan[..self.plan_len]
    }

    pub fn plan_frame_id(&self) -> u32 {
        self.plan_frame_id
    }

    // The step of the plan for now (where it should be standing), if the plan has one.
    fn plan_index(&self, state : &GameState) -> Option<usize> {
        let elapsed = state.frame_id.wrapping_sub(self.plan_frame_id) as i32;

        // The step it's at, or waiting on: a wait can be many ticks (to the end of a hop gap), standing as it was.
        // The last step is where the plan ends, not a step to take.
        for i in 0..self.plan_len.saturating_sub(1) {
            let at = self.plan[i].t == elapsed;
            let waiting = self.plan[i].t < elapsed && self.plan[i].input == Input::None && self.plan[i + 1].t > elapsed;
            if at || waiting {
                return Some(i);
            }
        }
        None
    }

    // The step of the plan for now, or why it no longer holds.
    fn plan_step(&self, state : &GameState, player : &PlayerState) -> Result<usize, Replan> {
        if self.plan_len == 0 {
            return Err(Replan::NoPlan);
        }

        let elapsed = state.frame_id.wrapping_sub(self.plan_frame_id) as i32;
        if elapsed >= self.plan[self.plan_len - 1].t {
            return Err(Replan::Ended);
        }

        let index = self.plan_index(state).ok_or(Replan::NotWhereExpected)?;
        let step = self.plan[index];

        if step.expected != *player {
            return Err(Replan::NotWhereExpected);
        }

        // The screen rising only matters if the rest of the plan goes near the bottom of it.
        let screen_y = state.rules_state.fst.get_screen_y();
        if screen_y < step.screen_y {
            let danger_y = screen_y + SCREEN_SIZE + SCREEN_KILL_BUFFER - self.params.bottom_rows;
            for i in index..self.plan_len {
                if self.plan[i].expected.pos.get_y_grid() >= danger_y {
                    return Err(Replan::ScreenRose);
                }
            }
        }

        // Someone moving only matters near the bot or the rest of its path.
        let near = if self.params.kill_reward > 0 { REPLAN_NEAR_TILES.max(self.params.hunt_range_tiles) } else { REPLAN_NEAR_TILES };
        for (id, other) in state.player_states.iter() {
            if id == self.player_id {
                continue;
            }
            let now = heading(other);
            let mut was = None;
            if let Some(bucket) = state.player_states.bucket_of(id) {
                if let Some((was_id, was_pos)) = self.others[bucket] {
                    if was_id == id {
                        was = Some(was_pos);
                    }
                }
            }
            if was == Some(now) {
                continue;
            }
            if self.near_plan(index, now, near) || was.map_or(false, |was| self.near_plan(index, was, near)) {
                return Err(Replan::OthersMoved);
            }
        }

        Ok(index)
    }

    // Whether pos is within `near` tiles of where the plan has the bot from step `from` on. On a log only rows count
    // (where the log is along them would need the map).
    fn near_plan(&self, from : usize, pos : Pos, near : i32) -> bool {
        for i in from..self.plan_len {
            if tiles_near(self.plan[i].expected.pos, pos, near) {
                return true;
            }
        }
        false
    }

    // What to press at plan step `index`: the plan's input, unless this is a hop it gets wrong (mistake_shift). A late
    // one is held (late_press); an early one is the next hop pressed while still waiting for it.
    fn act_on_plan(&mut self, index : usize, state : &GameState, rand : &FroggyRand) -> (Input, ThinkOutcome) {
        let step = self.plan[index];

        if step.input != Input::None {
            let shift = mistake_shift(&self.params, rand, self.plan_frame_id.wrapping_add(step.t as u32));
            if shift > 0 {
                self.late_press = Some((step.input, state.frame_id.wrapping_add(shift as u32)));
                self.plan_len = 0;
                return (Input::None, ThinkOutcome::Mistake);
            }
            return (step.input, ThinkOutcome::FollowPlan);
        }

        // Waiting here: the plan's next hop, if it's from here and due to be pressed early, is pressed now.
        let elapsed = state.frame_id.wrapping_sub(self.plan_frame_id) as i32;
        let mut j = index + 1;
        while j < self.plan_len && self.plan[j].expected.pos == step.expected.pos && self.plan[j].t - elapsed <= self.params.mistake_max_ticks {
            if self.plan[j].input != Input::None {
                let shift = mistake_shift(&self.params, rand, self.plan_frame_id.wrapping_add(self.plan[j].t as u32));
                if shift < 0 && elapsed >= self.plan[j].t + shift {
                    let input = self.plan[j].input;
                    self.plan_len = 0;
                    return (input, ThinkOutcome::Mistake);
                }
                break;
            }
            j += 1;
        }

        (Input::None, ThinkOutcome::FollowPlan)
    }
}

// In the countdown before a round, now and then (fidget_chance a tick) a hop in a random open direction (not a wall,
// not another player), weighted by fidget_up, fidget_side and fidget_down: the starting barrier keeps it in the pen
// and nothing there can kill it.
fn fidget(params : &BotParams, state : &GameState, map : &Map, player : &PlayerState) -> Input {
    if params.fidget_chance <= 0.0 {
        return Input::None;
    }
    let rand = bot_rand(map, player.id);
    if rand.gen_unit(("fidget", state.frame_id)) >= params.fidget_chance {
        return Input::None;
    }

    let ctx = state.step_context();
    let mut options = [(Input::None, 0.0); 4];
    let mut count = 0;
    let mut total = 0.0;
    for (input, weight) in [(Input::Up, params.fidget_up), (Input::Left, params.fidget_side), (Input::Right, params.fidget_side), (Input::Down, params.fidget_down)] {
        if weight <= 0.0 {
            continue;
        }
        if let Some(target) = map.try_apply_input(state.frame_id, &state.rules_state, &player.pos, input) {
            if !ctx.occupied(target, Some(player.id)) {
                options[count] = (input, weight);
                count += 1;
                total += weight;
            }
        }
    }

    let mut pick = rand.gen_unit(("fidget_way", state.frame_id)) * total;
    for i in 0..count {
        if pick < options[i].1 {
            return options[i].0;
        }
        pick -= options[i].1;
    }
    Input::None
}

// The bot's own random numbers: the same for a player id on a map, so the search and the game agree on them.
fn bot_rand(map : &Map, player_id : PlayerId) -> FroggyRand {
    FroggyRand::from_hash((map.get_seed(), player_id.0, "bot"))
}

// Ticks a planned hop on tick `frame` is pressed off by: 0 (on time), negative (early) or positive (late).
fn mistake_shift(params : &BotParams, rand : &FroggyRand, frame : u32) -> i32 {
    if params.mistake_chance <= 0.0 || params.mistake_max_ticks <= 0 {
        return 0;
    }
    if rand.gen_unit(("mistake", frame)) >= params.mistake_chance {
        return 0;
    }

    let ticks = (1 + (rand.gen_unit(("mistake_ticks", frame)) * params.mistake_max_ticks as f64) as i32).min(params.mistake_max_ticks);
    if rand.gen_unit(("mistake_early", frame)) < 0.5 { -ticks } else { ticks }
}

// What one think reads: the state it's planning from and the bot.
struct World<'a> {
    state : &'a GameState,
    map : &'a Map,
    params : &'a BotParams,
    round_id : u8,
    // The tiles of the players this bot gives way to (lower ids, alive, on tiles: where they are and where they're
    // hopping to), as they are now.
    give_way : [CoordPos; 2 * MAX_PLAYERS],
    give_way_count : usize,
    rand : FroggyRand,
    // Per field tile (rows from threat_y_top), how easily another player could push the bot from it onto a road or
    // river: 2 they could now, 1 they could from one hop away, 0 not.
    threat : [u8; FIELD_TILES],
    threat_y_top : i32,
    threat_rows : i32,
}

// Scratch for thinking, shared by every bot (they think one after another). Allocated once.
pub struct BotSearch {
    nodes : Vec<Node>,
    open : BinaryHeap<Reverse<(i32, u32)>>,
    seen : Box<[Seen]>,
    stamp : u32,
    field : Box<DistanceField>,
    // The tick of the last search, and how many there have been on it: bots search at most MAX_SEARCHES_PER_TICK a
    // tick between them.
    search_frame : u32,
    searches_this_frame : u32,
    pub last : ThinkStats,
}

// Searches a tick, between all the bots. Another bot that wants one follows its stale plan, or stands, a tick longer.
const MAX_SEARCHES_PER_TICK : u32 = 1;

impl BotSearch {
    pub fn new() -> Self {
        let field = DistanceField {
            built_for : None,
            y_top : 0,
            rows : 0,
            solid : [false; FIELD_TILES],
            moves : [[FieldMove { tile : NO_TILE, ticks : 0 }; 4]; FIELD_TILES],
            dist : [FIELD_UNREACHABLE; FIELD_TILES],
            attack_dist : [FIELD_UNREACHABLE; FIELD_TILES],
            has_attacks : false,
        };

        Self {
            nodes : Vec::with_capacity(MAX_NODES),
            open : BinaryHeap::with_capacity(MAX_NODES),
            seen : vec![Seen::default(); SEEN_CAPACITY].into_boxed_slice(),
            stamp : 0,
            field : Box::new(field),
            search_frame : u32::MAX,
            searches_this_frame : 0,
            last : ThinkStats::default(),
        }
    }

    // The bot's input this tick. None unless it's in a round, alive and standing still. Follows the bot's plan while
    // it still holds, else searches for a new one.
    pub fn think(&mut self, bot : &mut Bot, state : &GameState, map : &Map) -> Input {
        self.last = ThinkStats::default();
        let player_id = bot.player_id;

        let player = match state.get_player(player_id) {
            Some(player) => *player,
            None => return Input::None,
        };

        // Hop gaps count from the tick it's first seen standing after moving.
        if player.can_move() {
            if bot.was_moving {
                bot.landed_frame = state.frame_id;
            }
            bot.was_moving = false;
        }
        else {
            bot.was_moving = true;
        }

        let fst = &state.rules_state.fst;

        // The flies minigame: its own, much simpler, bot (bot/flies.rs).
        if matches!(fst, CrossyRulesetFST::FliesWarmup(_) | CrossyRulesetFST::Flies(_) | CrossyRulesetFST::FliesEnd(_)) {
            bot.late_press = None;
            let CrossyRulesetFST::Flies(flies_state) = fst else {
                return Input::None;
            };
            if player.play != PlayState::Playing || !player.can_move() {
                return Input::None;
            }
            let input = flies::think(bot, state, flies_state, map, &player, &bot_rand(map, player_id));
            if input != Input::None {
                self.last.outcome = ThinkOutcome::Goal;
                self.last.input = Some(input);
            }
            return input;
        }

        if let CrossyRulesetFST::RoundWarmup(_) = fst {
            bot.late_press = None;
            if player.play == PlayState::Playing && player.can_move() {
                let input = fidget(&bot.params, state, map, &player);
                if input != Input::None {
                    self.last.outcome = ThinkOutcome::Fidget;
                    self.last.input = Some(input);
                }
                return input;
            }
            return Input::None;
        }

        let in_round = matches!(fst, CrossyRulesetFST::Round(_) | CrossyRulesetFST::RoundCooldown(_));
        if !in_round || player.play != PlayState::Playing {
            bot.late_press = None;
            return Input::None;
        }

        if !player.can_move() {
            return Input::None;
        }

        let rand = bot_rand(map, player_id);

        if let Some((input, frame)) = bot.late_press {
            self.last.outcome = ThinkOutcome::Mistake;
            if state.frame_id < frame {
                return Input::None;
            }
            bot.late_press = None;
            self.last.input = Some(input);
            return input;
        }

        match bot.plan_step(state, &player) {
            Ok(index) => {
                let (input, outcome) = bot.act_on_plan(index, state, &rand);
                self.last.outcome = outcome;
                self.last.input = Some(input);
                return input;
            }
            Err(replan) => self.last.replan = Some(replan),
        }

        // Another bot has already searched this tick: if this one's plan is only stale (others moved, the screen
        // rose) it follows it a tick longer, and if it's at its plan's end (somewhere it can stand) it stands. Not
        // where it expected, or without a plan, it searches anyway.
        if self.search_frame != state.frame_id {
            self.search_frame = state.frame_id;
            self.searches_this_frame = 0;
        }
        if self.searches_this_frame >= MAX_SEARCHES_PER_TICK {
            let deferred = match self.last.replan {
                Some(Replan::OthersMoved) | Some(Replan::ScreenRose) => match bot.plan_index(state) {
                    Some(index) => Some(bot.act_on_plan(index, state, &rand).0),
                    None => None,
                },
                Some(Replan::Ended) => Some(Input::None),
                _ => None,
            };
            if let Some(input) = deferred {
                self.last.outcome = ThinkOutcome::Deferred;
                self.last.replan = None;
                self.last.input = Some(input);
                return input;
            }
        }
        self.searches_this_frame += 1;

        let params = bot.params;
        let mut world = World {
            state,
            map,
            params : &params,
            round_id : fst.get_round_id(),
            give_way : [CoordPos::new(0, 0); 2 * MAX_PLAYERS],
            give_way_count : 0,
            rand,
            threat : [0; FIELD_TILES],
            threat_y_top : 0,
            threat_rows : 0,
        };
        // Players who step before the bot (earlier buckets): it gives way to where they are and where they're going.
        let bot_bucket = state.player_states.bucket_of(player_id);
        for (id, other) in state.player_states.iter() {
            if state.player_states.bucket_of(id) >= bot_bucket || other.play != PlayState::Playing {
                continue;
            }
            if let Pos::Coord(coord) = other.pos {
                world.give_way[world.give_way_count] = coord;
                world.give_way_count += 1;
            }
            if let MoveState::Moving(moving_state) = other.move_state {
                if let Pos::Coord(coord) = moving_state.target {
                    world.give_way[world.give_way_count] = coord;
                    world.give_way_count += 1;
                }
            }
        }

        let screen_y = fst.get_screen_y();
        let y_top = screen_y - FIELD_ROWS_ABOVE_SCREEN;
        let y_bottom = (screen_y + SCREEN_SIZE + SCREEN_KILL_BUFFER).min(SCREEN_SIZE - 1);
        let rows = (y_bottom - y_top + 1).min(FIELD_ROWS as i32);
        self.last.field_built = self.field.build(map, &state.rules_state, state.frame_id, y_top, rows);

        if params.kill_reward > 0 {
            self.last.attack_tiles = self.field.build_attacks(&world, &player);
        }
        else {
            self.field.has_attacks = false;
        }

        if params.threat_per_tick > 0 || params.threat_reach_per_tick > 0 {
            build_threat(&mut world, &self.field, player_id);
        }

        // Its hop gap from its last landing (which may be long over).
        let gap = landing_gap(&world, bot.landed_frame, player.pos);
        let ready_t = (bot.landed_frame as i64 + gap as i64 - state.frame_id as i64).max(0) as i32;

        let chosen = self.search(&world, player, screen_y, ready_t);
        bot.plan_len = 0;
        if let Some(c) = chosen {
            self.keep_plan(bot, state, c);
        }

        bot.last_search = self.last;

        let mut input = Input::None;
        if let Ok(index) = bot.plan_step(state, &player) {
            let (plan_input, outcome) = bot.act_on_plan(index, state, &world.rand);
            input = plan_input;
            if outcome == ThinkOutcome::Mistake {
                self.last.outcome = outcome;
            }
        }
        self.last.input = Some(input);
        input
    }

    // A* from the bot standing at `player`: the node to head for, None if every move dies.
    fn search(&mut self, world : &World, player : PlayerState, screen_y : i32, ready_t : i32) -> Option<usize> {
        self.nodes.clear();
        self.open.clear();
        self.next_stamp();

        let budget = world.params.node_budget.min(MAX_NODES);
        let start_y = player.pos.get_y_grid();
        let goal_y = goal_row(world, start_y);

        let mut root = Node {
            player,
            t : 0,
            g : 0,
            h : 0,
            screen_y,
            ready_t,
            killed : false,
            hurry_paid : 0,
            parent : NO_PARENT,
            input : Input::None,
        };
        root.h = self.h_score(world, &root);
        self.add_node(root);

        // Out of budget, the furthest node (lowest h, then g) on safe ground it can stand on, else the furthest.
        let mut best_safe : Option<usize> = None;
        let mut best_any : Option<usize> = None;
        let mut goal : Option<usize> = None;
        let mut out_of_budget = false;

        while let Some(Reverse((_f, index))) = self.open.pop() {
            let node = self.nodes[index as usize];

            // A better way here was found after this one was queued.
            if self.seen_g(node_key(&node)) < seen_cost(world, &node) {
                continue;
            }

            self.last.expanded += 1;

            if index != 0 {
                if self.further(world, &node, best_any) {
                    best_any = Some(index as usize);
                }

                // can_stand steps safe_wait_ticks ahead: only ask where the answer matters. A kill is a goal too (it
                // plans again after, everyone having moved).
                let reached = node.player.pos.get_y_grid() <= goal_y || node.t >= world.params.horizon_ticks || node.killed;
                if (reached || self.further_safe(world, &node, best_safe)) && can_stand(world, &node, &mut self.last) {
                    if reached {
                        goal = Some(index as usize);
                        break;
                    }
                    best_safe = Some(index as usize);
                }
            }

            if out_of_budget || node.t >= 2 * world.params.horizon_ticks {
                continue;
            }

            for input in [Input::None, Input::Up, Input::Left, Input::Right, Input::Down] {
                if self.nodes.len() >= budget || self.last.edge_ticks + self.last.stand_ticks >= world.params.tick_budget {
                    out_of_budget = true;
                    break;
                }

                // Still in its hop gap: waiting is one edge to the end of the gap (not a node a tick, which a long
                // hesitation would spend the budget on); hopping now (hurrying, to catch a log say) costs hurry_cost a
                // tick of the gap skipped.
                let gap_left = node.ready_t - node.t;
                if gap_left > 0 && input == Input::None {
                    if let Some(mut child) = advance(world, &node, Input::None, gap_left, &mut self.last.edge_ticks) {
                        child.parent = index;
                        child.input = Input::None;
                        child.h = self.h_score(world, &child);
                        if self.try_see(node_key(&child), seen_cost(world, &child)) {
                            self.add_node(child);
                        }
                    }
                    continue;
                }

                let mut child = match step_tick(world, &node, input, &mut self.last.edge_ticks) {
                    Some(child) => child,
                    None => continue,
                };

                if input != Input::None {
                    // A blocked hop is just a wait.
                    let target = match child.player.move_state {
                        MoveState::Moving(moving_state) => moving_state.target,
                        MoveState::Stationary => continue,
                    };

                    // Where and when it lands is known now (unless it slides on): if that's been reached at least as
                    // well, there's no need to step the rest of the hop.
                    if !is_ice(world, target) {
                        let land_t = node.t + HOP_TICKS;
                        let gap = landing_gap(world, world.state.frame_id.wrapping_add(land_t as u32), target);
                        let lower_bound = child.g + (HOP_TICKS - 1) * SCORE_PER_TICK + gap * world.params.hurry_cost;
                        if self.seen_g(pos_key(target, land_t) | ((node.killed as u64) << 56)) <= lower_bound {
                            continue;
                        }
                    }

                    child = match advance(world, &child, Input::None, 0, &mut self.last.edge_ticks) {
                        Some(child) => child,
                        None => continue,
                    };

                    child.ready_t = child.t + landing_gap(world, world.state.frame_id.wrapping_add(child.t as u32), child.player.pos);
                }

                if gap_left > 0 {
                    child.g += gap_left * world.params.hurry_cost;
                    child.hurry_paid += gap_left * world.params.hurry_cost;
                }

                child.parent = index;
                child.input = input;
                child.h = self.h_score(world, &child);

                if self.try_see(node_key(&child), seen_cost(world, &child)) {
                    self.add_node(child);
                }
            }
        }

        let (outcome, chosen) = match (goal, best_safe, best_any) {
            (Some(g), _, _) => (ThinkOutcome::Goal, Some(g)),
            (None, Some(b), _) => (ThinkOutcome::Best, Some(b)),
            (None, None, Some(b)) => (ThinkOutcome::Best, Some(b)),
            (None, None, None) => (ThinkOutcome::NoMoves, None),
        };

        self.last.outcome = outcome;
        self.last.generated = self.nodes.len() as u32;
        if let Some(c) = chosen {
            let node = self.nodes[c];
            self.last.chosen_t = node.t;
            self.last.chosen_g = node.g;
            self.last.chosen_h = node.h;
            self.last.chosen_kills = node.killed;
        }
        chosen
    }

    // Keeps the path from the root to `chosen` as the bot's plan, with the other players as they are now.
    fn keep_plan(&self, bot : &mut Bot, state : &GameState, chosen : usize) {
        let mut count = 0;
        let mut index = chosen as u32;
        while index != NO_PARENT {
            count += 1;
            index = self.nodes[index as usize].parent;
        }

        // Too long to keep (can't be, with horizon_ticks well under MAX_PLAN_STEPS): keep the first steps.
        bot.plan_len = count.min(MAX_PLAN_STEPS);
        bot.plan_frame_id = state.frame_id;

        // Walk back from chosen, filling the plan from the end. Each step presses what the next node was reached by.
        let mut index = chosen as u32;
        let mut next_input = Input::None;
        let mut i = count;
        while index != NO_PARENT {
            i -= 1;
            let node = self.nodes[index as usize];
            if i < bot.plan_len {
                bot.plan[i] = PlanStep {
                    t : node.t,
                    expected : node.player,
                    screen_y : node.screen_y,
                    input : next_input,
                };
            }
            next_input = node.input;
            index = node.parent;
        }

        bot.others = [None; MAX_PLAYERS];
        for (id, other) in state.player_states.iter() {
            if let Some(bucket) = state.player_states.bucket_of(id) {
                bot.others[bucket] = Some((id, heading(other)));
            }
        }
    }

    // How far a node has still to go, for the out-of-budget fallback: h, less the reward its path has already had (h
    // before a kill counts it), plus what it paid to hurry (so it only hurries where that's worth it, as in g).
    fn to_go(&self, world : &World, node : &Node) -> i32 {
        let h = if node.killed { node.h - world.params.kill_reward } else { node.h };
        h + node.hurry_paid
    }

    // Whether node got further than the node at `than`: less to go, then lower g.
    fn further(&self, world : &World, node : &Node, than : Option<usize>) -> bool {
        match than {
            Some(b) => {
                let other = &self.nodes[b];
                (self.to_go(world, node), node.g) < (self.to_go(world, other), other.g)
            }
            None => true,
        }
    }

    // As further, but among nodes it can stand at the later the better: waiting there longer is as good, and the
    // plan lasts longer before it has to search again.
    fn further_safe(&self, world : &World, node : &Node, than : Option<usize>) -> bool {
        match than {
            Some(b) => {
                let other = &self.nodes[b];
                (self.to_go(world, node), -node.t) < (self.to_go(world, other), -other.t)
            }
            None => true,
        }
    }

    fn add_node(&mut self, node : Node) {
        let index = self.nodes.len() as u32;
        self.nodes.push(node);
        self.open.push(Reverse((node.g + node.h, index)));
    }

    fn h_score(&self, world : &World, node : &Node) -> i32 {
        let (x, y) = match node.player.pos {
            Pos::Coord(coord) => (coord.x, coord.y),
            Pos::Lillipad(lillipad) => {
                let x = world.map.get_lillipad_screen_x(tick_frame(world, node.t), &lillipad, &world.state.rules_state.fst);
                (x.round() as i32, lillipad.y)
            }
            Pos::Absolute(_) => return H_UNREACHABLE_TICKS * SCORE_PER_TICK,
        };
        let weight = SCORE_PER_TICK * world.params.h_weight_percent / 100;
        let mut h = self.field.ticks_to_top(x, y) * weight;

        // Or by way of a kill, less its reward (not weighted: the push takes off just the reward).
        if !node.killed {
            if let Some(via_attack) = self.field.ticks_to_attack(x, y) {
                h = h.min(via_attack.min(H_UNREACHABLE_TICKS) * weight - world.params.kill_reward);
            }
        }

        h
    }

    fn next_stamp(&mut self) {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            for seen in self.seen.iter_mut() {
                *seen = Seen::default();
            }
            self.stamp = 1;
        }
    }

    fn seen_slot(&self, key : u64) -> usize {
        let mut slot = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - SEEN_BITS)) as usize;
        loop {
            let seen = &self.seen[slot];
            if seen.stamp != self.stamp || seen.key == key {
                return slot;
            }
            slot = (slot + 1) & (SEEN_CAPACITY - 1);
        }
    }

    // The best score a node with this key has been reached with this think (i32::MAX if never).
    fn seen_g(&self, key : u64) -> i32 {
        let seen = &self.seen[self.seen_slot(key)];
        if seen.stamp == self.stamp { seen.g } else { i32::MAX }
    }

    // Records reaching this key with score g; false if it was already reached at least as well.
    fn try_see(&mut self, key : u64, g : i32) -> bool {
        let slot = self.seen_slot(key);
        let stamp = self.stamp;
        let seen = &mut self.seen[slot];
        if seen.stamp == stamp && seen.g <= g {
            return false;
        }
        *seen = Seen { key, g, stamp };
        true
    }
}

// A node is the bot standing still somewhere at a tick (and whether its path has had a kill). Nodes there with
// different hop gaps left count as the same, compared by seen_cost: one with gap left can always hurry out of it, so
// it's no better than one without at that much more cost, and keeping both filled the budget with near copies.
fn node_key(node : &Node) -> u64 {
    pos_key(node.player.pos, node.t) | ((node.killed as u64) << 56)
}

// What a node's reached the seen table with: its score, plus what hurrying out of its hop gap would cost.
fn seen_cost(world : &World, node : &Node) -> i32 {
    node.g + (node.ready_t - node.t).max(0) * world.params.hurry_cost
}

fn pos_key(pos : Pos, t : i32) -> u64 {
    let (kind, a, y) = match pos {
        Pos::Coord(coord) => (0u64, coord.x as u64 & 0xFF, coord.y),
        Pos::Lillipad(lillipad) => (1u64, lillipad.id as u64, lillipad.y),
        Pos::Absolute(_) => (2u64, 0, 0),
    };
    (((t as u64) & 0xFFFF) << 32) | (kind << 30) | ((((y + 0x8000) as u64) & 0xFFFF) << 8) | a
}

// The row a search heads for from start_y: the first safe row past the next road or river up, if that's within
// climb_rows; else climb_rows up.
fn goal_row(world : &World, start_y : i32) -> i32 {
    let mut y = start_y - 1;
    while y >= start_y - world.params.climb_rows {
        if is_hazard_row(world, y) {
            while is_hazard_row(world, y) && y > start_y - world.params.climb_rows - SCREEN_SIZE {
                y -= 1;
            }
            return y;
        }
        y -= 1;
    }
    start_y - world.params.climb_rows
}

fn is_hazard_row(world : &World, y : i32) -> bool {
    matches!(world.map.get_row(world.round_id, y).row_type, RowType::Road(_) | RowType::River(_))
}

// How long the bot waits after landing at `pos` on tick `frame`: hazard_hop_gap on a road or river; on safe ground
// hop_gap, or now and then hesitate.
fn landing_gap(world : &World, frame : u32, pos : Pos) -> i32 {
    let params = world.params;
    if is_hazard_row(world, pos.get_y_grid()) {
        return params.hazard_hop_gap.sample(&world.rand, ("hazard_hop_gap", frame));
    }

    if params.hesitate_chance > 0.0 && world.rand.gen_unit(("hesitate", frame)) < params.hesitate_chance {
        params.hesitate.sample(&world.rand, ("hesitate_ticks", frame))
    }
    else {
        params.hop_gap.sample(&world.rand, ("hop_gap", frame))
    }
}

// Whether the bot is nearer a car than the rules allow plus car_margin_tiles, where the rules look for cars: the tile
// it's hopping to, else the tile it's on (not on a log).
fn too_close_to_car(world : &World, player : &PlayerState, frame_id : u32) -> bool {
    let pos = match (player.pos, player.move_state) {
        (Pos::Coord(_), MoveState::Moving(moving_state)) => moving_state.target,
        (Pos::Coord(_), MoveState::Stationary) => player.pos,
        _ => return false,
    };

    if let Pos::Coord(coord) = pos {
        if let Some(distance) = world.map.nearest_car_distance(frame_id, world.round_id, coord) {
            return distance < CAR_KILL_DISTANCE + world.params.car_margin_tiles;
        }
    }

    false
}

fn is_ice(world : &World, pos : Pos) -> bool {
    matches!(world.map.get_row(world.round_id, pos.get_y_grid()).row_type, RowType::IcyRow(_))
}

fn tick_frame(world : &World, t : i32) -> u32 {
    world.state.frame_id.wrapping_add(t as u32)
}

// One tick on from `node`, pressing `input`: None if the rules would kill it.
fn step_tick(world : &World, node : &Node, input : Input, stepped_ticks : &mut u32) -> Option<Node> {
    let rules_state = &world.state.rules_state;
    *stepped_ticks += 1;

    let mut next = *node;
    next.t += 1;

    let frame_id = tick_frame(world, next.t);
    let ctx = StepContext {
        frame_id,
        rules_state,
        player_states : &world.state.player_states,
        blocks : &world.state.blocks,
    };
    let (stepped, push, _block_push, _) = next.player.step(&ctx, input, world.map);
    next.player = stepped;
    if let Some(push) = push {
        if !next.killed && world.params.kill_reward > 0 && push_kills(world, &push, &ctx, next.t, next.screen_y, stepped_ticks) {
            next.g -= world.params.kill_reward;
            next.killed = true;
        }
        else {
            next.g += world.params.push_cost;
        }
    }

    // As the rules do: the screen follows, then whoever's off it or hit dies.
    let y = next.player.pos.get_y_grid();
    next.screen_y = next.screen_y.min(y - SCREEN_Y_BUFFER);
    if !rules_state.config.invincible {
        if should_kill(frame_id, world.round_id, world.map, &world.state.blocks, &next.player, next.screen_y, &rules_state.fst) {
            return None;
        }
        if world.params.car_margin_tiles > 0.0 && too_close_to_car(world, &next.player, frame_id) {
            return None;
        }
    }

    next.g += tick_score(world, &next.player, next.screen_y);
    Some(next)
}

// Steps `node` a tick at a time, pressing `input` on the first, until it's standing still again and at least
// min_ticks have passed; None if the rules would kill it on the way.
fn advance(world : &World, node : &Node, input : Input, min_ticks : i32, stepped_ticks : &mut u32) -> Option<Node> {
    let mut next = *node;
    let mut input = input;
    let mut ticks = 0;
    loop {
        if ticks >= min_ticks && next.player.can_move() {
            return Some(next);
        }

        next = step_tick(world, &next, input, stepped_ticks)?;
        input = Input::None;
        ticks += 1;
    }
}

// Whether the bot can stop at node: on safe ground (not a road or river) and still alive after safe_wait_ticks.
fn can_stand(world : &World, node : &Node, stats : &mut ThinkStats) -> bool {
    match world.map.get_row(world.round_id, node.player.pos.get_y_grid()).row_type {
        RowType::Road(_) | RowType::River(_) => false,
        _ => {
            stats.stand_checks += 1;
            advance(world, node, Input::None, world.params.safe_wait_ticks, &mut stats.stand_ticks).is_some()
        }
    }
}

fn tick_score(world : &World, player : &PlayerState, screen_y : i32) -> i32 {
    let params = world.params;
    let mut score = SCORE_PER_TICK;

    let y = player.pos.get_y_grid();
    match world.map.get_row(world.round_id, y).row_type {
        RowType::Road(_) | RowType::River(_) => {
            score += params.exposure_per_tick;
            if let Pos::Coord(coord) = player.pos {
                for i in 0..world.give_way_count {
                    let other = world.give_way[i];
                    if (other.x - coord.x).abs() <= 1 && (other.y - coord.y).abs() <= 1 {
                        score += params.crowd_per_tick;
                        break;
                    }
                }
            }
        }
        _ => {}
    }

    if let Pos::Coord(coord) = player.pos {
        match threat_at(world, coord) {
            2 => score += params.threat_per_tick,
            1 => score += params.threat_reach_per_tick,
            _ => {}
        }
    }

    // Dies once y > kill_y.
    let kill_y = screen_y + SCREEN_SIZE + SCREEN_KILL_BUFFER;
    let rows_left = kill_y - y;
    if rows_left < params.bottom_rows {
        score += params.bottom_per_tick * (params.bottom_rows - rows_left);
    }

    score
}

// The tile a player stands on, or is hopping to (where they can push from next). None on a log.
fn standing_tile(player : &PlayerState) -> Option<CoordPos> {
    match (player.move_state, player.pos) {
        (MoveState::Moving(moving_state), _) => match moving_state.target {
            Pos::Coord(coord) => Some(coord),
            _ => None,
        },
        (MoveState::Stationary, Pos::Coord(coord)) => Some(coord),
        _ => None,
    }
}

// Whether `push` (the bot hopping into someone, on tick t) kills them: the victim, frozen where they are, is pushed
// and stepped on with no input until they've stood kill_window_ticks, with the rules' kill check each tick.
fn push_kills(world : &World, push : &crate::player::Push, ctx : &StepContext, t : i32, screen_y : i32, stepped_ticks : &mut u32) -> bool {
    let rules_state = &world.state.rules_state;
    let mut victim = match world.state.player_states.get(push.id) {
        Some(victim) => victim.push(push, ctx, world.map),
        None => return false,
    };

    let mut t = t;
    let mut stood = 0;
    // A push is shorter than a hop; this bounds it whatever happens.
    for _ in 0..(4 * HOP_TICKS + world.params.kill_window_ticks) {
        let frame_id = tick_frame(world, t);
        if should_kill(frame_id, world.round_id, world.map, &world.state.blocks, &victim, screen_y, &rules_state.fst) {
            return true;
        }

        if victim.can_move() {
            stood += 1;
            if stood > world.params.kill_window_ticks {
                return false;
            }
        }

        t += 1;
        *stepped_ticks += 1;
        let ctx = StepContext {
            frame_id : tick_frame(world, t),
            rules_state,
            player_states : &world.state.player_states,
            blocks : &world.state.blocks,
        };
        victim = victim.step(&ctx, Input::None, world.map).0;
    }

    false
}

// Marks the tiles other players could push the bot from onto a road or river (see World::threat): from where each
// stands (or is hopping to) now, and from each tile one hop from there.
fn build_threat(world : &mut World, field : &DistanceField, bot_id : PlayerId) {
    world.threat_y_top = field.y_top;
    world.threat_rows = field.rows;

    for (id, other) in world.state.player_states.iter() {
        if id == bot_id || other.play != PlayState::Playing {
            continue;
        }
        let origin = match standing_tile(other) {
            Some(origin) => origin,
            None => continue,
        };

        mark_threats_from(world, field, origin, 2);
        for dir in ALL_INPUTS {
            let near = origin.apply_input(dir);
            if field.in_field(near) && !field.solid[field.tile(near.x, near.y)] {
                mark_threats_from(world, field, near, 1);
            }
        }
    }
}

// A player at `from` hopping into the bot at from + dir pushes it to from + 2 dir: threatening if that's a road or
// river and nothing's in the way.
fn mark_threats_from(world : &mut World, field : &DistanceField, from : CoordPos, level : u8) {
    for dir in ALL_INPUTS {
        let victim = from.apply_input(dir);
        let landing = victim.apply_input(dir);
        if !field.in_field(victim) || !field.in_field(landing) {
            continue;
        }
        if field.solid[field.tile(victim.x, victim.y)] || field.solid[field.tile(landing.x, landing.y)] || !is_hazard_row(world, landing.y) {
            continue;
        }
        let tile = field.tile(victim.x, victim.y);
        if world.threat[tile] < level {
            world.threat[tile] = level;
        }
    }
}

fn threat_at(world : &World, coord : CoordPos) -> u8 {
    if coord.y < world.threat_y_top || coord.y >= world.threat_y_top + world.threat_rows || coord.x < 0 || coord.x >= FIELD_COLS as i32 {
        return 0;
    }
    world.threat[(coord.y - world.threat_y_top) as usize * FIELD_COLS + coord.x as usize]
}

// Where a player stands, or is hopping to.
fn heading(player : &PlayerState) -> Pos {
    match player.move_state {
        MoveState::Moving(moving_state) => moving_state.target,
        MoveState::Stationary => player.pos,
    }
}

// Whether two positions are within `near` tiles of each other (rows only if either is on a log).
fn tiles_near(a : Pos, b : Pos, near : i32) -> bool {
    match (a, b) {
        (Pos::Coord(a), Pos::Coord(b)) => (a.x - b.x).abs() <= near && (a.y - b.y).abs() <= near,
        (Pos::Absolute(_), _) | (_, Pos::Absolute(_)) => false,
        _ => (a.get_y_grid() - b.get_y_grid()).abs() <= near,
    }
}
