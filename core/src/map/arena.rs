// The flies minigame's arena (flies.rs, docs/flies.md), drawn as a picture: ARENA_LAYOUT, one character a tile, a row
// of 20 for each row of the level from the top of the screen (y 0) to the bottom of the level (y 20; off the bottom of
// the screen). Read once (arena_layout) into what the map's rows are and where things start.
//
//   #        wall
//   .        floor
//   o        pillar (a wall in the room; something to grapple to)
//   ~        river: a whole row (LobbyRiver: water with no logs; scenery, as the walls keep everyone out of it)
//   *        where the prize starts (floor)
//   1 to 8   where players start (floor), by bucket, facing the prize (the longer way to it; up or down if even)
//
// The room is the box round every floor tile. The client puts its scenery round that: stands and crowds either side,
// grass in it, trees on the walls next to it, bunting over the river's bank.

use std::sync::OnceLock;

use crate::game::{CoordPos, Input};
use crate::map::LEVEL_BOTTOM_Y;
use crate::SCREEN_SIZE;

pub const ARENA_ROWS : usize = (LEVEL_BOTTOM_Y + 1) as usize;

pub const ARENA_LAYOUT : [&str; ARENA_ROWS] = [
    "####################",
    "####################",
    "####################",
    "####################",
    "#####...oooo...#####",
    "#####..........#####",
    "#####1...5...3.#####",
    "#####..........#####",
    "#####..oo..oo..#####",
    "#####..oo..oo..#####",
    "#####7...*...8.#####",
    "#####...o..o...#####",
    "#####oo.o..o.oo#####",
    "#####...o..o...#####",
    "#####4...6...2.#####",
    "#####..........#####",
    "####################",
    "~~~~~~~~~~~~~~~~~~~~",
    "~~~~~~~~~~~~~~~~~~~~",
    "~~~~~~~~~~~~~~~~~~~~",
    "~~~~~~~~~~~~~~~~~~~~",
];

pub const MAX_STARTS : usize = 8;

#[derive(Debug, Clone)]
pub struct ArenaLayout {
    // Each row's blocked tiles (bit x for column x: walls and pillars), and whether it's river.
    pub blocks : [u32; ARENA_ROWS],
    pub river : [bool; ARENA_ROWS],
    // The room: the box round every floor tile, inclusive.
    pub left : i32,
    pub right : i32,
    pub top : i32,
    pub bottom : i32,
    pub prize : CoordPos,
    // Where players start, by bucket (start_count of them; more players go round again), and which way they face.
    pub starts : [(CoordPos, Input); MAX_STARTS],
    pub start_count : usize,
}

static LAYOUT : OnceLock<ArenaLayout> = OnceLock::new();

// ARENA_LAYOUT, read.
pub fn arena_layout() -> &'static ArenaLayout {
    LAYOUT.get_or_init(read_arena_layout)
}

fn read_arena_layout() -> ArenaLayout {
    read(&ARENA_LAYOUT)
}

// A picture of an arena, read. For pictures in code, where a bad one is a programmer's mistake: it asserts.
pub fn read(rows : &[&str; ARENA_ROWS]) -> ArenaLayout {
    match try_read(rows) {
        Ok(layout) => layout,
        Err(error) => panic!("{}", error),
    }
}

// A picture of an arena from text (a file): its rows a line each, lines starting // left out. What's wrong with it, if
// it's no good.
pub fn read_text(text : &str) -> Result<ArenaLayout, String> {
    let mut rows = [""; ARENA_ROWS];
    let mut count = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if count == ARENA_ROWS {
            return Err(format!("an arena is {} rows, this has more", ARENA_ROWS));
        }
        rows[count] = line;
        count += 1;
    }
    if count < ARENA_ROWS {
        return Err(format!("an arena is {} rows, this has {}", ARENA_ROWS, count));
    }
    try_read(&rows)
}

// A picture of an arena, read, or what's wrong with it.
pub fn try_read(rows : &[&str; ARENA_ROWS]) -> Result<ArenaLayout, String> {
    let mut layout = ArenaLayout {
        blocks : [0; ARENA_ROWS],
        river : [false; ARENA_ROWS],
        left : SCREEN_SIZE,
        right : -1,
        top : ARENA_ROWS as i32,
        bottom : -1,
        prize : CoordPos::new(0, 0),
        starts : [(CoordPos::new(0, 0), Input::Up); MAX_STARTS],
        start_count : 0,
    };
    let mut prizes = 0;
    let mut start_seen = [false; MAX_STARTS];

    for y in 0..ARENA_ROWS {
        let row = rows[y].as_bytes();
        if row.len() != SCREEN_SIZE as usize {
            return Err(format!("arena row {} isn't {} wide: {:?}", y, SCREEN_SIZE, rows[y]));
        }
        if row[0] == b'~' {
            for x in 0..row.len() {
                if row[x] != b'~' {
                    return Err(format!("arena row {} is river, so all of it has to be: {:?}", y, rows[y]));
                }
            }
            layout.river[y] = true;
            continue;
        }

        for x in 0..row.len() {
            let tile = CoordPos::new(x as i32, y as i32);
            let floor = match row[x] {
                b'#' | b'o' => {
                    layout.blocks[y] |= 1 << x;
                    false
                }
                b'.' => true,
                b'*' => {
                    layout.prize = tile;
                    prizes += 1;
                    true
                }
                b'1'..=b'8' => {
                    let slot = (row[x] - b'1') as usize;
                    if start_seen[slot] {
                        return Err(format!("arena start {} is there twice", slot + 1));
                    }
                    start_seen[slot] = true;
                    layout.starts[slot].0 = tile;
                    true
                }
                other => return Err(format!("arena row {}: no tile is {:?}", y, other as char)),
            };
            if floor {
                layout.left = layout.left.min(tile.x);
                layout.right = layout.right.max(tile.x);
                layout.top = layout.top.min(tile.y);
                layout.bottom = layout.bottom.max(tile.y);
            }
        }
    }

    if prizes != 1 {
        return Err(format!("an arena needs one prize (*), this has {}", prizes));
    }
    while layout.start_count < MAX_STARTS && start_seen[layout.start_count] {
        layout.start_count += 1;
    }
    if layout.start_count == 0 {
        return Err("an arena needs starts (1, 2, 3...)".to_string());
    }
    for slot in layout.start_count..MAX_STARTS {
        if start_seen[slot] {
            return Err(format!("arena starts go 1, 2, 3...: {} without {}", slot + 1, layout.start_count + 1));
        }
    }
    for slot in 0..layout.start_count {
        let tile = layout.starts[slot].0;
        layout.starts[slot].1 = facing_towards(tile, layout.prize);
    }
    Ok(layout)
}

// The way from `from` that's most towards `to`: the longer way to it, up or down if even (up if it's there).
fn facing_towards(from : CoordPos, to : CoordPos) -> Input {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    if dx.abs() > dy.abs() {
        if dx > 0 { Input::Right } else { Input::Left }
    }
    else if dy > 0 {
        Input::Down
    }
    else {
        Input::Up
    }
}

#[cfg(test)]
mod tests;
