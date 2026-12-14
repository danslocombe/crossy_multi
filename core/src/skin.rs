use serde::{Deserialize, Serialize};

// How a player looks. Game state: the simulation picks it when a player joins, so every machine agrees.
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlayerSkin {
    #[default]
    Frog,
    Bird,
    Snake,
    Duck,
    Mouse,
    Wosh,
    FrogAlt,
    Frog3,
    Sausage,
}

pub const ALL_SKINS : [PlayerSkin; 9] = [
    PlayerSkin::Frog,
    PlayerSkin::Bird,
    PlayerSkin::Snake,
    PlayerSkin::Duck,
    PlayerSkin::Mouse,
    PlayerSkin::Wosh,
    PlayerSkin::FrogAlt,
    PlayerSkin::Frog3,
    PlayerSkin::Sausage,
];
