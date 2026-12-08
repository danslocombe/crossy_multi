use crossy_multi_core::GameState;

// The state as bytes (bincode): for checksums, and to send a joining peer the state to start from.
pub fn encode_state(state : &GameState) -> Vec<u8> {
    bincode::serialize(state).expect("GameState always encodes")
}

pub fn decode_state(bytes : &[u8]) -> Option<GameState> {
    match bincode::deserialize(bytes) {
        Ok(state) => Some(state),
        Err(_) => None,
    }
}

// The state's encoding, hashed (FNV-1a). Equal states give equal checksums on any machine running the same build.
pub fn checksum(state : &GameState) -> u64 {
    let bytes = encode_state(state);
    let mut hash : u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
