// Deterministic randomness for the harness (splitmix64): the same scenario always plays out the same way.

pub struct Rng {
    state : u64,
}

impl Rng {
    pub fn new(seed : u64) -> Self {
        Self { state : seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        mix(self.state)
    }

    // Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

// A hash of a seed and two keys, for randomness that shouldn't depend on what else was drawn before it.
pub fn hash(seed : u64, a : u64, b : u64) -> u64 {
    mix(seed ^ mix(a.wrapping_add(0x632b_e59b_d9b4_e019)) ^ mix(b.wrapping_add(0x8cb9_2ba7_2f3d_8dd7)).rotate_left(17))
}

pub fn hash_unit(seed : u64, a : u64, b : u64) -> f64 {
    (hash(seed, a, b) >> 11) as f64 / (1u64 << 53) as f64
}

fn mix(mut z : u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
