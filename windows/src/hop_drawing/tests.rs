use super::*;

// A player hopping right from (x, 5) with `remaining` ticks left of a hop `ticks` long.
fn hopping(x: f64, remaining: u32) -> PlayerStatePublic {
    let mut state = PlayerStatePublic::default();
    state.x = x;
    state.y = 5;
    state.moving = true;
    state.t_x = x + 1.0;
    state.t_y = 5;
    state.remaining_move_ticks = remaining;
    state.pushing = -1;
    state.pushed_by = -1;
    state
}

fn standing(x: f64) -> PlayerStatePublic {
    let mut state = PlayerStatePublic::default();
    state.x = x;
    state.y = 5;
    state.pushing = -1;
    state.pushed_by = -1;
    state
}

// The simulation's states for a hop from x to x + 1 starting on the first tick, then standing: MOVE_TICKS + 1
// ticks moving (remaining MOVE_TICKS down to 0), then landed.
fn hop_states(x: f64, standing_ticks: u32) -> Vec<PlayerStatePublic> {
    let mut states = Vec::new();
    let mut remaining = MOVE_TICKS as i32;
    while remaining >= 0 {
        states.push(hopping(x, remaining as u32));
        remaining -= 1;
    }
    for _ in 0..standing_ticks {
        states.push(standing(x + 1.0));
    }
    states
}

// Ticks the hop through `states`, starting with the player drawn at `drawn`, and returns where it's drawn each tick
// (None: standing).
fn run(hop: &mut ConstantHop, states: &[PlayerStatePublic], mut drawn: V2) -> Vec<Option<f32>> {
    let mut xs = Vec::new();
    for (frame, state) in states.iter().enumerate() {
        if hop.tick(state, frame as u32 + 1, drawn) {
            drawn = hop.pos();
            xs.push(Some(drawn.x));
        }
        else {
            drawn = sim_pos(state);
            xs.push(None);
        }
    }
    xs
}

fn assert_close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-4, "{} != {}", a, b);
}

#[test]
// A hop seen at its start (this window's own) is drawn just as the simulation has it.
fn hop_seen_at_start_is_drawn_as_simulated() {
    let states = hop_states(3.0, 2);
    let mut hop = ConstantHop::default();
    let xs = run(&mut hop, &states, V2::new(3.0, 5.0));
    for (i, state) in states.iter().enumerate() {
        if state.moving {
            assert_close(xs[i].unwrap(), sim_pos(state).x);
        }
        else {
            assert_eq!(xs[i], None);
        }
    }
}

#[test]
// Seen past halfway: drawn from halfway, the second half over the hop's whole length, landing late.
fn hop_seen_past_halfway_draws_second_half_over_hop_length() {
    // Seen with 3 of 7 ticks left (4/7 through).
    let mut states = Vec::new();
    for remaining in (0..=3).rev() {
        states.push(hopping(3.0, remaining));
    }
    for _ in 0..6 {
        states.push(standing(4.0));
    }
    let mut hop = ConstantHop::default();
    let xs = run(&mut hop, &states, V2::new(3.0, 5.0));

    let ticks = MOVE_TICKS as f32;
    for i in 0..=(MOVE_TICKS as usize) {
        assert_close(xs[i].unwrap(), 3.5 + 0.5 * i as f32 / ticks);
    }
    assert_eq!(xs[MOVE_TICKS as usize + 1], None);
}

#[test]
// Seen before halfway: in step with the simulation to halfway, then slowed, on screen for the hop's length.
fn hop_seen_before_halfway_catches_up_to_halfway_then_slows() {
    // Seen with 5 of 7 ticks left (2/7 through).
    let mut states = Vec::new();
    for remaining in (0..=5).rev() {
        states.push(hopping(3.0, remaining));
    }
    for _ in 0..4 {
        states.push(standing(4.0));
    }
    let mut hop = ConstantHop::default();
    let xs = run(&mut hop, &states, V2::new(3.0, 5.0));

    let ticks = MOVE_TICKS as f32;
    assert_close(xs[0].unwrap(), 3.0 + 2.0 / ticks);
    assert_close(xs[1].unwrap(), 3.0 + 3.0 / ticks);
    // Halfway after 1.5 ticks, then the second half over (1/2 + 2/7) * 7 = 5.5.
    let tail_rate = 0.5 / 5.5;
    assert_close(xs[2].unwrap(), 3.5 + 0.5 * tail_rate);
    assert_close(xs[MOVE_TICKS as usize].unwrap(), 4.0);
    assert_eq!(xs[MOVE_TICKS as usize + 1], None);
}

#[test]
// The next hop from where the drawn one lands waits for it, then is drawn by the same rule.
fn next_hop_waits_for_the_drawn_one() {
    // Seen with 0 ticks left (finished): drawn over 7 ticks. The simulation hops again straight away.
    let mut states = vec![hopping(3.0, 0), standing(4.0)];
    for remaining in (0..=MOVE_TICKS).rev() {
        states.push(hopping(4.0, remaining));
    }
    let mut hop = ConstantHop::default();
    let xs = run(&mut hop, &states, V2::new(3.0, 5.0));

    // The first hop is drawn to its end at tick 7, the second starts after it, at the simulation's progress then.
    assert_close(xs[MOVE_TICKS as usize].unwrap(), 4.0);
    let second = xs[MOVE_TICKS as usize + 1].unwrap();
    assert!(second >= 4.0 && second <= 4.5, "{}", second);
}

#[test]
// A rollback undoing the hop being drawn: back to standing where the simulation has them.
fn undone_hop_stops_drawing() {
    let states = vec![hopping(3.0, 3), hopping(3.0, 2), standing(3.0)];
    let mut hop = ConstantHop::default();
    let xs = run(&mut hop, &states, V2::new(3.0, 5.0));
    assert!(xs[1].is_some());
    assert_eq!(xs[2], None);
}

#[test]
// A pushed hop is shorter: halfway and the hop's length go by its own length.
fn pushed_hop_uses_its_own_length() {
    let mut first = hopping(3.0, PUSHED_MOVE_TICKS);
    first.pushed_by = 1;
    let mut hop = ConstantHop::default();
    assert!(hop.tick(&first, 1, V2::new(3.0, 5.0)));
    assert_close(hop.pos().x, 3.0);
    let mut next = first;
    next.remaining_move_ticks -= 1;
    assert!(hop.tick(&next, 2, hop.pos()));
    assert_close(hop.pos().x, 3.0 + 1.0 / PUSHED_MOVE_TICKS as f32);
}

#[test]
// While the simulation stalls (a session waiting for input) the drawn hop waits too.
fn drawn_hop_waits_while_the_simulation_stalls() {
    let mut hop = ConstantHop::default();
    assert!(hop.tick(&hopping(3.0, MOVE_TICKS), 1, V2::new(3.0, 5.0)));
    assert!(hop.tick(&hopping(3.0, MOVE_TICKS - 1), 2, hop.pos()));
    let x = hop.pos().x;
    assert!(hop.tick(&hopping(3.0, MOVE_TICKS - 1), 2, hop.pos()));
    assert_close(hop.pos().x, x);
}
