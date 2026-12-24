
#[derive(Debug, Clone)]
pub struct ObstacleRowDescr {
    pub seed : u32,
    pub inverted : bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Obstacle
{
    pub id : u32,
    pub group_id : u32,
    // @TODO can this be f32?
    pub x : f64,
}

// A car or log placed on screen this frame: its precise x in tiles, row y, and whether its row runs the other way.
#[derive(Debug, Clone, Copy)]
pub struct ObstaclePlacement {
    pub x : f64,
    pub y : i32,
    pub inverted : bool,
}

/// Used for both cars on roads, and lillipads on rivers
/// 
/// Describe obstacles as a closed function
/// Get a random generated velocity, constant for all obstacles on the row
/// obstacles are a randomly spaced by the seed
/// They can then be described by (x0 + t * v) % width
/// This way they feel random but not collide with each other
///
/// We take a view into an interval say [r0, r1] where 0 < r0 < r1 < width.
/// We can simplify by normalising v=1 and varying size of the view.
#[derive(Debug, Clone)]
pub struct ObstacleRow {
    obstacles0 : Vec<Obstacle>,
    pub y : i32,
    r0 : f64, 
    r1 : f64,
    // How far round the row (as a fraction of its width) obstacles move each tick.
    speed : f64,
    inverted : bool,
}

impl ObstacleRow {
    // cycle_ticks: ticks for an obstacle to go once round the row's whole width.
    pub fn new(y : i32, inverted : bool, cycle_ticks : f64, initial_obstacles : Vec<Obstacle>, r_width : f64) -> Self {
        ObstacleRow {
            y,
            obstacles0 : initial_obstacles,
            r0 : 0.5 - r_width,
            r1 : 0.5 + r_width,
            speed : 1.0 / cycle_ticks,
            inverted,
        }
    }

    pub fn realise_obstacle(&self, obstacle : &Obstacle) -> f64 {
        let pos = if (self.inverted) {
            1.0 - obstacle.x
        }
        else {
            obstacle.x
        };

        let x_over = pos - self.r0;
        ((x_over * super::SCREEN_SIZE as f64) / (self.r1 - self.r0))
    }

    fn placement(&self, car : &Obstacle) -> ObstaclePlacement {
        ObstaclePlacement { x : self.realise_obstacle(car), y : self.y, inverted : self.inverted }
    }

    pub fn get_placements(&self, frame_id : u32) -> Vec<ObstaclePlacement> {
        let mut placements = Vec::with_capacity(self.obstacles0.len());
        for obstacle in self.get_obstacles_onscreen(frame_id).iter() {
            placements.push(self.placement(obstacle));
        }
        placements
    }

    pub fn get_obstacles_onscreen(&self, frame_id : u32) -> Vec<Obstacle> {
        let mut cars = Vec::with_capacity(self.obstacles0.len());
        for car in &self.obstacles0 {
            let driven_car = car.at_time(self.speed * frame_id as f64);
            cars.push(driven_car);
        }

        cars
    }

    pub fn obstacle_count(&self) -> usize {
        self.obstacles0.len()
    }

    // Obstacle i at frame_id: as get_obstacles_onscreen()[i], without building the list.
    pub fn get_obstacle(&self, frame_id : u32, i : usize) -> Obstacle {
        self.obstacles0[i].at_time(self.speed * frame_id as f64)
    }
}

impl Obstacle {
    fn at_time(self, time : f64 ) -> Self {
        Obstacle {
            id : self.id,
            x : f64::fract(self.x + time),
            group_id : self.group_id,
        }
    }
}