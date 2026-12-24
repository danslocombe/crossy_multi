use super::*;
use crossy_multi_core::game::{Pos};
use crossy_multi_core::PlayerId;
use crossy_multi_core::player::{MovingState, PushInfo};

// A test player: its core state and its realised positions, in tiles.
struct TestPlayer {
    state: PlayerState,
    from: V2,
    to: V2,
}

impl TestPlayer {
    fn moving(&self) -> bool {
        self.state.is_moving()
    }

    fn set_pushed_by(&mut self, id: PlayerId) {
        if let MoveState::Moving(ms) = &mut self.state.move_state {
            ms.push_info.pushed_by = Some(id);
        }
    }

    fn set_remaining(&mut self, remaining: u32) {
        if let MoveState::Moving(ms) = &mut self.state.move_state {
            ms.remaining_ticks = remaining;
        }
    }

    fn state_remaining(&self) -> u32 {
        remaining_move_ticks(&self.state)
    }
}

// A player hopping right from (x, 5) with `remaining` ticks left of a hop.
fn hopping(x: f64, remaining: u32) -> TestPlayer {
    let from = V2::new(x as f32, 5.0);
    let to = V2::new(x as f32 + 1.0, 5.0);
    let mut state = PlayerState::new(PlayerId(0), Pos::new_coord(x as i32, 5));
    state.move_state = MoveState::Moving(MovingState {
        remaining_ticks: remaining,
        target: Pos::new_coord(x as i32 + 1, 5),
        push_info: PushInfo::empty_at_frame(0),
    });
    TestPlayer { state, from, to }
}

fn standing(x: f64) -> TestPlayer {
    let from = V2::new(x as f32, 5.0);
    let state = PlayerState::new(PlayerId(0), Pos::new_coord(x as i32, 5));
    TestPlayer { state, from, to: from }
}

// The simulation's states for a hop from x to x + 1 starting on the first tick, then standing: MOVE_TICKS + 1
// ticks moving (remaining MOVE_TICKS down to 0), then landed.
fn hop_states(x: f64, standing_ticks: u32) -> Vec<TestPlayer> {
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
fn run(hop: &mut ConstantHop, states: &[TestPlayer], mut drawn: V2) -> Vec<Option<f32>> {
    let mut xs = Vec::new();
    for (frame, state) in states.iter().enumerate() {
        if hop.tick(&state.state, frame as u32 + 1, state.from, state.to, drawn) {
            drawn = hop.pos();
            xs.push(Some(drawn.x));
        }
        else {
            drawn = sim_pos(&state.state, state.from, state.to);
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
        if state.moving() {
            assert_close(xs[i].unwrap(), sim_pos(&state.state, state.from, state.to).x);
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
// Seen before halfway: drawn from there to the end at a steady speed, on screen for the hop's length.
fn hop_seen_before_halfway_is_drawn_from_there_over_the_hops_length() {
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
    for i in 0..=(MOVE_TICKS as usize) {
        assert_close(xs[i].unwrap(), 3.0 + 2.0 / ticks + (5.0 / ticks) * i as f32 / ticks);
    }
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
// A rollback undoing the hop being drawn: drawn going back to where the simulation has them standing.
fn undone_hop_goes_back() {
    let mut states = vec![hopping(3.0, 3), hopping(3.0, 2)];
    for _ in 0..(MOVE_TICKS + 2) {
        states.push(standing(3.0));
    }
    let mut hop = ConstantHop::default();
    let xs = run(&mut hop, &states, V2::new(3.0, 5.0));
    let furthest = xs[1].unwrap();
    assert!(furthest > 3.5);
    // Back from where it's drawn, a hop's length, then standing.
    assert_close(xs[2].unwrap(), furthest);
    assert_close(xs[2 + MOVE_TICKS as usize].unwrap(), 3.0);
    assert_eq!(xs[3 + MOVE_TICKS as usize], None);
}

#[test]
// A pushed hop is shorter: halfway and the hop's length go by its own length.
fn pushed_hop_uses_its_own_length() {
    let mut first = hopping(3.0, PUSHED_MOVE_TICKS);
    first.set_pushed_by(PlayerId(1));
    let mut hop = ConstantHop::default();
    assert!(hop.tick(&first.state, 1, first.from, first.to, V2::new(3.0, 5.0)));
    assert_close(hop.pos().x, 3.0);
    let mut next = first;
    next.set_remaining(next.state_remaining().saturating_sub(1));
    assert!(hop.tick(&next.state, 2, next.from, next.to, hop.pos()));
    assert_close(hop.pos().x, 3.0 + 1.0 / PUSHED_MOVE_TICKS as f32);
}

#[test]
// While the simulation stalls (a session waiting for input) the drawn hop waits too.
fn drawn_hop_waits_while_the_simulation_stalls() {
    let mut hop = ConstantHop::default();
    let first = hopping(3.0, MOVE_TICKS);
    assert!(hop.tick(&first.state, 1, first.from, first.to, V2::new(3.0, 5.0)));
    let second = hopping(3.0, MOVE_TICKS - 1);
    assert!(hop.tick(&second.state, 2, second.from, second.to, hop.pos()));
    let x = hop.pos().x;
    assert!(hop.tick(&second.state, 2, second.from, second.to, hop.pos()));
    assert_close(hop.pos().x, x);
}

// A move in a scenario: the frame it starts, its length in ticks, and whether it's a push (MOVE_TICKS or
// PUSHED_MOVE_TICKS). Each goes one tile right from where the last landed; the next can start on the landing frame
// (start + ticks + 1) or later.
#[derive(Clone, Copy)]
struct Move {
    start: u32,
    ticks: u32,
    pushed: bool,
}

// Where the simulation has a player starting at x 3.0 at frame f, knowing only the moves that started by `known`.
fn scenario_state(moves: &[Move], f: u32, known: i64) -> TestPlayer {
    let mut x = 3.0;
    for m in moves.iter() {
        if (m.start as i64) > known || m.start > f {
            break;
        }
        if f <= m.start + m.ticks {
            let mut state = hopping(x, m.ticks - (f - m.start));
            if m.pushed {
                state.set_pushed_by(PlayerId(1));
            }
            return state;
        }
        x += 1.0;
    }
    standing(x)
}

// Draws a scenario as a window seeing it `delay` frames late would (each move known `delay` frames after it
// starts), and returns the biggest step the drawn player makes in a frame, in tiles.
fn biggest_drawn_step(moves: &[Move], delay: u32, frames: u32) -> (f32, u32) {
    biggest_drawn_step_jittered(moves, delay, 0, frames)
}

// As biggest_drawn_step, with each frame's delay `delay` give or take up to `jitter` frames (fixed pseudo-random):
// what's heard of moves on unevenly, never back.
fn biggest_drawn_step_jittered(moves: &[Move], delay: u32, jitter: u32, frames: u32) -> (f32, u32) {
    let mut hop = ConstantHop::default();
    let mut drawn = V2::new(3.0, 5.0);
    let mut biggest = (0.0, 0);
    let mut known: i64 = 0;
    for f in 1..=frames {
        let mut frame_delay = delay as i64;
        if jitter > 0 {
            let h = (f.wrapping_mul(2654435761) >> 13) as i64;
            frame_delay += h % (2 * jitter as i64 + 1) - jitter as i64;
        }
        known = known.max(f as i64 - frame_delay.max(0));
        let state = scenario_state(moves, f, known);
        let next = if hop.tick(&state.state, f, state.from, state.to, drawn) { hop.pos() } else { sim_pos(&state.state, state.from, state.to) };
        let step = (next.x - drawn.x).abs().max((next.y - drawn.y).abs());
        if step > biggest.0 {
            biggest = (step, f);
        }
        drawn = next;
    }
    biggest
}

// Scenarios: hops and pushes alone, back to back (the next on the landing frame) and with gaps.
fn scenarios() -> Vec<(&'static str, Vec<Move>)> {
    let hop = MOVE_TICKS;
    let push = PUSHED_MOVE_TICKS;
    let mut scenarios = vec![
        ("hop", vec![Move { start: 10, ticks: hop, pushed: false }]),
        ("push", vec![Move { start: 10, ticks: push, pushed: true }]),
    ];
    for gap in 0..4 {
        let names = ["back to back (gap 0)", "gap 1", "gap 2", "gap 3"];
        scenarios.push((names[gap as usize], vec![
            Move { start: 10, ticks: hop, pushed: false },
            Move { start: 10 + hop + 1 + gap, ticks: hop, pushed: false },
            Move { start: 10 + 2 * (hop + 1 + gap), ticks: hop, pushed: false },
        ]));
    }
    scenarios.push(("push then hop", vec![
        Move { start: 10, ticks: push, pushed: true },
        Move { start: 10 + push + 1, ticks: hop, pushed: false },
    ]));
    scenarios.push(("hop then push", vec![
        Move { start: 10, ticks: hop, pushed: false },
        Move { start: 10 + hop + 1, ticks: push, pushed: true },
    ]));
    scenarios
}

#[test]
// However late a move is seen (up to a session's prediction window, and past it), the player is never drawn
// jumping more than the scheme's half a tile (plus a tick's movement): every move is drawn as a hop.
fn no_move_is_drawn_without_a_hop() {
    let mut failures = Vec::new();
    for (name, moves) in scenarios() {
        for delay in 0..=10 {
            let (step, frame) = biggest_drawn_step(&moves, delay, 80);
            if step > 0.5 + 1.0 / PUSHED_MOVE_TICKS as f32 + 1e-3 {
                failures.push(format!("{} at {} frames late: a step of {:.2} tiles at frame {}", name, delay, step, frame));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
// The same with jitter: what's heard of arrives unevenly, sometimes several frames at once.
fn no_move_is_drawn_without_a_hop_with_jitter() {
    let mut failures = Vec::new();
    for (name, moves) in scenarios() {
        for delay in 0..=10 {
            for jitter in 1..=3 {
                let (step, frame) = biggest_drawn_step_jittered(&moves, delay, jitter, 80);
                if step > 0.5 + 1.0 / PUSHED_MOVE_TICKS as f32 + 1e-3 {
                    failures.push(format!("{} at {}+-{} frames late: a step of {:.2} tiles at frame {}", name, delay, jitter, step, frame));
                }
            }
        }
    }
    assert!(failures.is_empty(), "
{}", failures.join("
"));
}

#[test]
// A player's own sideways hop turns them to face its way; hops up or down, pushes, and going back don't.
fn own_sideways_hops_turn_the_player() {
    let mut hop = ConstantHop::default();
    let right = hopping(3.0, MOVE_TICKS);
    assert!(hop.tick(&right.state, 1, right.from, right.to, V2::new(3.0, 5.0)));
    assert_eq!(hop.facing(), Some(false));

    let mut left = hopping(3.0, MOVE_TICKS);
    left.to = V2::new(2.0, 5.0);
    let mut hop = ConstantHop::default();
    assert!(hop.tick(&left.state, 1, left.from, left.to, V2::new(3.0, 5.0)));
    assert_eq!(hop.facing(), Some(true));
    // Only as it starts: a press the other way mid-hop isn't turned back.
    let mut later = hopping(3.0, MOVE_TICKS - 1);
    later.to = V2::new(2.0, 5.0);
    assert!(hop.tick(&later.state, 2, later.from, later.to, hop.pos()));
    assert_eq!(hop.facing(), None);

    let mut up = hopping(3.0, MOVE_TICKS);
    up.to = V2::new(3.0, 4.0);
    let mut hop = ConstantHop::default();
    assert!(hop.tick(&up.state, 1, up.from, up.to, V2::new(3.0, 5.0)));
    assert_eq!(hop.facing(), None);

    let mut pushed = left;
    pushed.set_pushed_by(PlayerId(1));
    let mut hop = ConstantHop::default();
    assert!(hop.tick(&pushed.state, 1, pushed.from, pushed.to, V2::new(3.0, 5.0)));
    assert_eq!(hop.facing(), None);

    // Undone: drawn going back (left) without turning.
    let mut hop = ConstantHop::default();
    let undone = hopping(3.0, 3);
    assert!(hop.tick(&undone.state, 1, undone.from, undone.to, V2::new(3.0, 5.0)));
    let stopped = standing(3.0);
    assert!(hop.tick(&stopped.state, 2, stopped.from, stopped.to, hop.pos()));
    assert_eq!(hop.facing(), None);
}

#[test]
// A move that wasn't seen (over before it was) still turns the player: most are their own hops.
fn a_move_not_seen_turns_the_player() {
    let mut hop = ConstantHop::default();
    let start = standing(3.0);
    assert!(!hop.tick(&start.state, 1, start.from, start.to, V2::new(3.0, 5.0)));
    let jumped = standing(2.0);
    assert!(hop.tick(&jumped.state, 2, jumped.from, jumped.to, V2::new(3.0, 5.0)));
    assert_eq!(hop.facing(), Some(true));
}
