// How bots play: core's BotParams, tuned from windows/config/bots.ini (hot reloaded) and copied into every bot each
// tick. Scores are in ticks here (core counts sixteenths of a tick); ranges are (min, max) n as elsewhere in config.

use std::mem::MaybeUninit;

use crossy_multi_core::bot::{BotParams, TickRange, SCORE_PER_TICK};
use fields_iter::FieldsInspect;
use froggy_rand::FroggyGenArgs;

#[derive(Debug, FieldsInspect)]
pub struct BotConfig {
    // Draw each bot's plan (set bot_debug).
    pub debug_view: bool,

    // Playing like a person.
    pub hop_gap: FroggyGenArgs,
    pub hazard_hop_gap: FroggyGenArgs,
    pub hurry_cost: f32,
    pub hesitate_chance: f32,
    pub hesitate: FroggyGenArgs,
    pub car_margin_tiles: f32,
    pub mistake_chance: f32,
    pub mistake_max_ticks: i32,

    // Aggression and defence (scores in ticks).
    pub kill_reward: f32,
    pub kill_window_ticks: i32,
    pub hunt_range_tiles: i32,
    pub threat_per_tick: f32,
    pub threat_reach_per_tick: f32,

    // Hopping about in the countdown before a round.
    pub fidget_chance: f32,
    pub fidget_up: f32,
    pub fidget_side: f32,
    pub fidget_down: f32,

    // The search.
    pub horizon_ticks: i32,
    pub node_budget: usize,
    pub tick_budget: u32,
    pub climb_rows: i32,
    pub safe_wait_ticks: i32,
    pub h_weight_percent: i32,

    // Scores, in ticks.
    pub exposure_per_tick: f32,
    pub bottom_per_tick: f32,
    pub bottom_rows: i32,
    pub push_cost: f32,
    pub crowd_per_tick: f32,
}

fn no_range() -> FroggyGenArgs {
    FroggyGenArgs { min: 0.0, max: 0.0, n: 1 }
}

fn ticks_to_score(ticks: f32) -> i32 {
    (ticks * SCORE_PER_TICK as f32).round() as i32
}

fn score_to_ticks(score: i32) -> f32 {
    score as f32 / SCORE_PER_TICK as f32
}

fn tick_range(args: &FroggyGenArgs) -> TickRange {
    TickRange {
        min: args.min.round() as i32,
        max: args.max.round() as i32,
        n: args.n.max(1),
    }
}

impl Default for BotConfig {
    // Core's defaults: the best bot, no imperfections.
    fn default() -> Self {
        let params = BotParams::default();
        Self {
            debug_view: false,
            hop_gap: no_range(),
            hazard_hop_gap: no_range(),
            hurry_cost: score_to_ticks(params.hurry_cost),
            hesitate_chance: 0.0,
            hesitate: no_range(),
            car_margin_tiles: 0.0,
            mistake_chance: 0.0,
            mistake_max_ticks: 0,
            kill_reward: score_to_ticks(params.kill_reward),
            kill_window_ticks: params.kill_window_ticks,
            hunt_range_tiles: params.hunt_range_tiles,
            threat_per_tick: score_to_ticks(params.threat_per_tick),
            threat_reach_per_tick: score_to_ticks(params.threat_reach_per_tick),
            fidget_chance: params.fidget_chance as f32,
            fidget_up: params.fidget_up as f32,
            fidget_side: params.fidget_side as f32,
            fidget_down: params.fidget_down as f32,
            horizon_ticks: params.horizon_ticks,
            node_budget: params.node_budget,
            tick_budget: params.tick_budget,
            climb_rows: params.climb_rows,
            safe_wait_ticks: params.safe_wait_ticks,
            h_weight_percent: params.h_weight_percent,
            exposure_per_tick: score_to_ticks(params.exposure_per_tick),
            bottom_per_tick: score_to_ticks(params.bottom_per_tick),
            bottom_rows: params.bottom_rows,
            push_cost: score_to_ticks(params.push_cost),
            crowd_per_tick: score_to_ticks(params.crowd_per_tick),
        }
    }
}

impl BotConfig {
    pub fn to_params(&self) -> BotParams {
        BotParams {
            exposure_per_tick: ticks_to_score(self.exposure_per_tick),
            bottom_per_tick: ticks_to_score(self.bottom_per_tick),
            bottom_rows: self.bottom_rows,
            climb_rows: self.climb_rows,
            horizon_ticks: self.horizon_ticks,
            safe_wait_ticks: self.safe_wait_ticks,
            push_cost: ticks_to_score(self.push_cost),
            crowd_per_tick: ticks_to_score(self.crowd_per_tick),
            node_budget: self.node_budget,
            tick_budget: self.tick_budget,
            h_weight_percent: self.h_weight_percent,
            hop_gap: tick_range(&self.hop_gap),
            hazard_hop_gap: tick_range(&self.hazard_hop_gap),
            hurry_cost: ticks_to_score(self.hurry_cost),
            hesitate_chance: self.hesitate_chance as f64,
            hesitate: tick_range(&self.hesitate),
            car_margin_tiles: self.car_margin_tiles as f64,
            mistake_chance: self.mistake_chance as f64,
            mistake_max_ticks: self.mistake_max_ticks,
            kill_reward: ticks_to_score(self.kill_reward),
            kill_window_ticks: self.kill_window_ticks,
            hunt_range_tiles: self.hunt_range_tiles,
            threat_per_tick: ticks_to_score(self.threat_per_tick),
            threat_reach_per_tick: ticks_to_score(self.threat_reach_per_tick),
            fidget_chance: self.fidget_chance as f64,
            fidget_up: self.fidget_up as f64,
            fidget_side: self.fidget_side as f64,
            fidget_down: self.fidget_down as f64,
        }
    }
}

pub static mut g_bot_config: MaybeUninit<BotConfig> = MaybeUninit::uninit();

pub fn bot_config() -> &'static BotConfig {
    unsafe { g_bot_config.assume_init_ref() }
}
