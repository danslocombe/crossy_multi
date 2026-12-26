// Long-lived GPU/render resources: shaders, render targets and textures that survive scene and game changes.
// Per-scene state that gets drawn through them lives in SceneWorld (world.rs).

use crate::bloom::Bloom;
use crate::reflection::Reflection;
use crate::road_air::RoadAir;
use crate::fire_air::FireBiomeAir;
use crate::screen_shader::{GlitchShader, ScreenShader};
use crate::snow::Snow;
use crate::water::Water;

pub struct GfxResources {
    pub screen_shader: ScreenShader,
    pub glitch: GlitchShader,
    pub reflection: Reflection,
    pub bloom: Bloom,
    pub water: Water,
    pub snow: Snow,
    pub road_air: RoadAir,
    pub fire_air: FireBiomeAir,
}

impl GfxResources {
    pub fn load() -> Self {
        Self {
            screen_shader: ScreenShader::load(),
            glitch: GlitchShader::load(),
            reflection: Reflection::load(),
            bloom: Bloom::load(),
            water: Water::load(),
            snow: Snow::new(),
            road_air: RoadAir::load(),
            fire_air: FireBiomeAir::load(),
        }
    }
}
