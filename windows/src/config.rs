// Config files and the one ConfigManager. Ported from Crunda's core/src/config.rs (register_config!,
// the bundled file list) and client/src/config.rs (init, watching, variants).
//
// Each config is a struct deriving Default and FieldsInspect, held in a `g_` static, with a `[StructName]`
// section in one of the ini files in windows/config. Dev builds read the files from disk and reload them
// when they change; publish builds embed them.

use std::mem::MaybeUninit;

use crate::config_manager::ConfigManager;
use crate::file_watcher::FileWatcher;

// register_config! is core's (core/src/config.rs), so core can register its own configs, as in Crunda.
use crossy_multi_core::register_config;

#[cfg(feature = "publish")]
macro_rules! config_entry {
    ($x: expr) => {
        ($x, include_bytes!(concat!("../config/", $x, ".ini")) as &[u8])
    };
}

#[cfg(not(feature = "publish"))]
macro_rules! config_entry {
    ($x: expr) => {
        // Don't embed on non-publish, we read from config
        ($x, &[] as &[u8])
    };
}

// Load order, which is also the order values are applied in.
const CONFIGS: &[(&str, &[u8])] = &[
    config_entry!("rendering"),
    config_entry!("style"),
    config_entry!("effects"),
    config_entry!("entities"),
    config_entry!("audio"),
    config_entry!("ui"),
    config_entry!("bots"),
    config_entry!("minigames"),
];

static mut g_config_manager: MaybeUninit<ConfigManager> = MaybeUninit::uninit();
static mut g_file_watchers: MaybeUninit<Vec<FileWatcher>> = MaybeUninit::uninit();

// windows/config, next to windows/resources.
pub fn config_directory() -> String {
    format!("{}/../config", crate::resource_dir())
}

pub fn init_config_watcher() {
    unsafe {
        // Core's (the flies minigame's numbers), then the client's.
        let mut registrations = crossy_multi_core::config::core_registrations();

        register_config!(registrations, ScreenShaderConfig, crate::screen_shader::g_screen_shader_config);
        register_config!(registrations, ColorGradeConfig, crate::screen_shader::g_color_grade_config);
        register_config!(registrations, RowColorsConfig, crate::client::g_row_colors_config);
        register_config!(registrations, FireBiomeColorsConfig, crate::fire_biome::g_fire_biome_colors_config);
        register_config!(registrations, FireBiomeFoliageConfig, crate::fire_biome::g_fire_biome_foliage_config);
        register_config!(registrations, FireBiomeAirConfig, crate::fire_air::g_fire_biome_air_config);
        register_config!(registrations, RoadMarkingsConfig, crate::client::g_road_markings_config);
        register_config!(registrations, ReflectionConfig, crate::reflection::g_reflection_config);
        register_config!(registrations, CameraConfig, crate::client::g_camera_config);
        register_config!(registrations, VisualEffectsConfig, crate::client::g_visual_effects_config);
        register_config!(registrations, MusicConfig, crate::client::g_music_config);
        register_config!(registrations, ParticlesConfig, crate::entities::g_particles_config);
        register_config!(registrations, PropsConfig, crate::entities::g_props_config);
        register_config!(registrations, BigTextConfig, crate::bigtext::g_big_text_config);
        register_config!(registrations, RopeConfig, crate::rope::g_rope_config);
        register_config!(registrations, OutlineConfig, crate::sprites::g_outline_config);
        register_config!(registrations, BloomConfig, crate::bloom::g_bloom_config);
        register_config!(registrations, WaterConfig, crate::water::g_water_config);
        register_config!(registrations, RiverLifeConfig, crate::river_life::g_river_life_config);
        register_config!(registrations, GrassConfig, crate::grass::g_grass_config);
        register_config!(registrations, WearConfig, crate::wear::g_wear_config);
        register_config!(registrations, DrawAnalysisConfig, crate::draw_analysis::g_draw_analysis_config);
        register_config!(registrations, SnowConfig, crate::snow::g_snow_config);
        register_config!(registrations, RoadAirConfig, crate::road_air::g_road_air_config);
        register_config!(registrations, BotConfig, crate::bot_config::g_bot_config);
        register_config!(registrations, AntennaConfig, crate::antenna::g_antenna_config);
        register_config!(registrations, OffscreenConfig, crate::offscreen::g_offscreen_config);
        register_config!(registrations, FliesHudConfig, crate::client::g_flies_hud_config);
        register_config!(registrations, MenuConfig, crate::pause::g_menu_config);

        let config_directory = config_directory();
        let mut manager = ConfigManager::init(registrations);
        for (stem, bundled) in CONFIGS {
            let name = format!("{}.ini", stem);
            if crate::launch_args::PUBLISH {
                manager.add_file(&name, None, bundled);
            }
            else {
                manager.add_file_from_disk(&name, &format!("{}/{}", config_directory, name));
            }
        }
        manager.apply_all();

        let watch_for_updates = !crate::launch_args::PUBLISH;
        let mut watchers = Vec::new();
        if watch_for_updates {
            watchers.push(FileWatcher::new(&config_directory, true));
        }
        g_file_watchers = MaybeUninit::new(watchers);

        g_config_manager = MaybeUninit::new(manager);
    }
}

// After every apply (ConfigManager::apply_all): values that parse but would break something (a panic, say) are
// logged and put back to the last good value. One line per value that needs it; most need nothing.
pub fn check_values() {
    crate::offscreen::check_config();
}

// Once per frame: reloads changed files.
pub fn tick() {
    unsafe {
        let watchers = g_file_watchers.assume_init_mut();
        let mut any_changed = false;
        for w in watchers.iter_mut() {
            if w.check_for_changes() {
                any_changed = true;
            }
        }
        if any_changed {
            info!("[Config] Reloading");
            g_config_manager.assume_init_mut().refresh_all();
        }
    }
}

pub fn manager() -> &'static mut ConfigManager {
    unsafe {
        g_config_manager.assume_init_mut()
    }
}

pub fn dump_variants() {
    unsafe {
        let manager = g_config_manager.assume_init_ref();
        for (k, v) in manager.variants.iter() {
            info!("{} = {}", k, v);
        }
    }
}

pub fn try_get_variant(key: &str) -> Option<&'static str> {
    unsafe {
        let manager = g_config_manager.assume_init_ref();
        match manager.variants.get(key) {
            Some(value) => Some(value.as_str()),
            None => None,
        }
    }
}

pub fn set_variant(key: &str, value: &str, refresh: bool) {
    unsafe {
        let manager = g_config_manager.assume_init_mut();
        _ = manager.variants.insert(key.to_owned(), value.to_owned());
        if (refresh) {
            manager.refresh_all();
        }
    }
}

pub fn clear_variant(key: &str, refresh: bool) {
    unsafe {
        let manager = g_config_manager.assume_init_mut();
        _ = manager.variants.remove(key);
        if (refresh) {
            manager.refresh_all();
        }
    }
}
