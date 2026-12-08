use crate::game::CoordPos;
use crate::map::obstacle_row::*;

use froggy_rand::FroggyRand;

#[derive(Debug, Clone)]
pub struct Road {
    row : ObstacleRow,
}

const CAR_WIDTH : f64 = 24.0 / 8.0;

// A frog whose centre is closer than this to a car's centre is run over, in tiles. "Be a little kind": a little under
// half a car's width.
pub const CAR_KILL_DISTANCE : f64 = CAR_WIDTH / 2.25;

const R_WIDTH_MIN : f64 = 0.11;
const R_WIDTH_MAX : f64 = 0.31;
// Ticks for a car to go once round the road's whole width (of which the screen shows the middle): 8.5 seconds in the
// old 16666us ticks, kept exactly so every road moves as it always has.
const CYCLE_TICKS : f64 = 510.020_400_816_032_63;

const MIN_SPAWN_DIST_TILES : f64 = CAR_WIDTH * 0.8;
const MAX_SPAWN_DIST_TILES : f64 = CAR_WIDTH * 10.5;
const SQUEEZE_SPAWN_DIST_TILES : f64 = CAR_WIDTH * 3.45;


impl Road {
    pub fn new(seed : u32, round : u8, y : i32, inverted : bool) -> Self {
        let rng = FroggyRand::from_hash((seed, round, y));


        let r_width = rng.gen_froggy("r_width", R_WIDTH_MIN, R_WIDTH_MAX, 4);

        let r = r_width * 2.;
        let min_spacing = r * MIN_SPAWN_DIST_TILES / crate::SCREEN_SIZE as f64;
        let max_spacing = r * MAX_SPAWN_DIST_TILES / crate::SCREEN_SIZE as f64;
        let squeeze_spacing = r * SQUEEZE_SPAWN_DIST_TILES / crate::SCREEN_SIZE as f64;

        let mut obstacles = Vec::with_capacity(16);

        // initial spacing
        let mut cur = rng.gen_range("car_spacing_0", 0., min_spacing) + rng.gen_range("car_spacing_0_0", 0., min_spacing);

        // Make sure that there is at least one space at the end of the cycle large enough to go through
        // Make sure we never produce an impossible level
        let mut group_id = 0;
        while (cur < 1.0 - squeeze_spacing)
        {
            group_id += 1;
            let id = obstacles.len() as u32;
            obstacles.push(Obstacle {
                id,
                x : cur,
                group_id
            });
            cur += rng.gen_froggy(("car_spacing", obstacles.len()), min_spacing, max_spacing, 2);
        }

        Road {
            row : ObstacleRow::new(y, inverted, CYCLE_TICKS, obstacles, r_width),
        }
    }

    pub fn get_cars_public(&self, frame_id : u32) -> Vec<ObstaclePublic> {
        self.row.get_obstacles_public(frame_id)
    }

    pub fn collides_car(&self, frame_id : u32, frog_pos : CoordPos) -> bool {
        if (frog_pos.y != self.row.y) {
            return false
        }

        let frog_centre = frog_pos.x as f64 + 0.5;

        for i in 0..self.row.obstacle_count() {
            let car = self.row.get_obstacle(frame_id, i);
            let realised_car = self.row.realise_obstacle(&car);
            if (frog_centre - realised_car).abs() < CAR_KILL_DISTANCE {
                return true;
            }
        }

        false
    }

    // How far a frog at frog_pos is from the nearest car on its row (centre to centre, in tiles), None if it's not on
    // this row.
    pub fn nearest_car_distance(&self, frame_id : u32, frog_pos : CoordPos) -> Option<f64> {
        if (frog_pos.y != self.row.y) {
            return None;
        }

        let frog_centre = frog_pos.x as f64 + 0.5;
        let mut nearest = f64::MAX;
        for i in 0..self.row.obstacle_count() {
            let car = self.row.get_obstacle(frame_id, i);
            let distance = (frog_centre - self.row.realise_obstacle(&car)).abs();
            if distance < nearest {
                nearest = distance;
            }
        }

        Some(nearest)
    }
}