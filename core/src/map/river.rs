use froggy_rand::FroggyRand;

use crate::crossy_ruleset::CrossyRulesetFST;
use crate::map::obstacle_row::*;
use crate::{LillipadId};

#[derive(Debug, Clone)]
pub struct River {
    row : ObstacleRow,
}

const LILLIPAD_WIDTH_TILES : f64 = 1.0;
const R_WIDTH_MIN : f64 = 0.22;
const R_WIDTH_MAX : f64 = 0.42;
const TIME_SCALE : f64 = 18_000_000.0;

impl River {
    pub fn new(seed : u32, round : u8, y : i32, inverted : bool) -> Self {
        let rng = FroggyRand::from_hash((seed, round, y));

        let mut obstacles = Vec::with_capacity(16);
        let mut cur = 0.0;

        let length = 3 + (rng.gen_froggy("lillipad_length", 0., 5., 3)) as u32;
        let r_width = rng.gen_froggy("r_width", R_WIDTH_MIN, R_WIDTH_MAX, 4);

        let r = 2.0 * r_width;

        let min_spacing = r * 1.9 / crate::SCREEN_SIZE as f64;
        let max_spacing = r * 6.8 / crate::SCREEN_SIZE as f64;

        let lillipad_width_screen = r * LILLIPAD_WIDTH_TILES / crate::SCREEN_SIZE as f64;

        let squeeze_spacing = (1.0 + length as f64) / crate::SCREEN_SIZE as f64;

        let mut group_id = 0;

        while ({
            group_id += 1;
            cur += rng.gen_froggy(("lillipad_spacing", obstacles.len()), min_spacing, max_spacing, 2);
            cur < 1.0 - squeeze_spacing
        })
        {
            for _ in 0..length {
                let id = obstacles.len() as u32;
                obstacles.push(Obstacle {
                    id,
                    x : cur,
                    group_id,
                });
                
                cur += lillipad_width_screen;
            }
        }

        River {
            row : ObstacleRow::new(y, inverted, TIME_SCALE, obstacles, r_width),
        }
    }

    pub fn get_lillipads_public(&self, time_us : u32) -> Vec<ObstaclePublic> {
        self.row.get_obstacles_public(time_us)
    }

    pub fn lillipad_at_pos(&self, round_id : u8, time_us : u32, pos : crate::PreciseCoords) -> Option<LillipadId> {
        if (pos.y != self.row.y) {
            return None;
        }

        let frog_centre = pos.x;

        let mut closest = None;
        let mut closest_dist = f64::MAX;

        for i in 0..self.row.obstacle_count()
        {
            let lillipad = self.row.get_obstacle(time_us, i);
            let realised = self.row.realise_obstacle(&lillipad);
            let dist = (frog_centre - realised).abs();

            if (dist < closest_dist) {
                closest_dist = dist;
                closest = Some(lillipad.id);
            }
        }

        //const MARGIN : f64 = LILLIPAD_WIDTH_TILES / 1.9;
        const MARGIN : f64 = 0.9;
        if (closest_dist < MARGIN) {
            if let Some(id) = closest {
                let lillipad_id = LillipadId {
                    y : pos.y,
                    id : id  as u8,
                    round_id,
                };

                return Some(lillipad_id);
            }
        }

        None
    }

    pub fn get_lillipad_screen_x(&self, time_us : u32, lillipad_id : &LillipadId) -> f64 {
        let lillipad = self.row.get_obstacle(time_us, lillipad_id.id as usize);
        self.row.realise_obstacle(&lillipad)
    }
}

pub fn lobby_raft_at_pos(round_id : u8, pos : crate::PreciseCoords, ruleset_fst: &CrossyRulesetFST) -> Option<LillipadId>
{
    // @Hack @Dedup
    // Copypasted and adapted from lillipad_at_pos
    let frog_centre = pos.x;

    let mut closest = None;
    let mut closest_dist = f64::MAX;

    let raft_pos = if let CrossyRulesetFST::Lobby { raft_pos, .. } = ruleset_fst {
        *raft_pos as f64
    }
    else {
        debug_assert!(false,  "Unreachable, somehow we are testing a lobby river row in a non-lobby context");
        0.0
    };

    // @Perf
    // @Hacky
    let raft_positions = [
        raft_pos,
        raft_pos + 1.0,
        raft_pos + 2.0,
        raft_pos + 3.0,
    ];

    for (id, realised) in raft_positions.iter().enumerate()
    {
        let dist = (frog_centre - realised).abs();

        if (dist < closest_dist) {
            closest_dist = dist;
            closest = Some(id);
        }
    }

    //const MARGIN : f64 = LILLIPAD_WIDTH_TILES / 1.9;
    const MARGIN : f64 = 0.9;
    if (closest_dist < MARGIN) {
        if let Some(id) = closest {
            let lillipad_id = LillipadId {
                y : pos.y,
                id : id  as u8,
                round_id,
            };

            return Some(lillipad_id);
        }
    }

    None
}