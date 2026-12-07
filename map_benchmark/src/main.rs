fn main() {
    let mut map = crossy_multi_core::map::Map::exact_seed(123);
    println!("Seed {}", map.get_seed());
    let mut y = 20;
    loop {
        y -= 1;
        // Generates round 1 up to GENERATE_AHEAD_ROWS above y.
        map.generate_ahead(1, y);
        map.get_row(1, y);
        println!("y = {}", y);
    }
}
