// Sounds. Each is mixed on a bus (raylib's, in our fork: SetAudioStreamBus): the game's, which the music's on too, or
// the UX one, for the menu's own. While the menu's open the game's bus goes through a low pass, so the game's heard
// muffled behind it and the menu's sounds stay crisp.

use std::{collections::BTreeMap, mem::{MaybeUninit}};

use crate::client::music_config;

pub static mut g_muted: bool = false;
pub static mut g_sfx_volume: f32 = 0.2;
pub static mut g_music_volume: f32 = 0.6;

static mut SFX: MaybeUninit<BTreeMap<String, Sound>> = MaybeUninit::uninit();

// raylib's bus numbers. Everything's on 0 unless told otherwise.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Game = 0,
    Ux = 1,
}

// The game bus's low pass: its cutoff, eased in tick and read on the audio thread, and the filter's memory, which
// only the audio thread touches.
static mut G_GAME_LOW_PASS_HZ: f32 = f32::MAX;
static mut G_GAME_LOW_PASS_ON: bool = false;
static mut G_GAME_LOW_PASS_STATE: [f32; 2] = [0.0, 0.0];

pub fn init_audio() {
    unsafe {
        let settings = crate::settings::get();
        g_sfx_volume = settings.sfx_volume;
        g_music_volume = settings.music_volume;

        let map = BTreeMap::new();
        SFX = MaybeUninit::new(map);

        load_sfx("snd_join.wav", 1.0, Bus::Game);
        load_sfx("snd_car.wav", 1.0, Bus::Game);
        load_sfx("snd_countdown.wav", 1.0, Bus::Game);
        load_sfx("snd_countdown_go.wav", 1.0, Bus::Game);
        load_sfx("snd_drown.wav", 1.0, Bus::Game);
        load_sfx("snd_drown_bubbles.wav", 1.0, Bus::Game);

        load_sfx("snd_move_alt.wav", 1.0, Bus::Game);
        load_sfx("snd_move1.wav", 1.0, Bus::Game);
        load_sfx("snd_move2.wav", 1.0, Bus::Game);
        load_sfx("snd_move3.wav", 1.0, Bus::Game);
        load_sfx("snd_move4.wav", 1.0, Bus::Game);

        load_sfx("snd_push.wav", 1.0, Bus::Game);

        load_sfx("snd_frog_win.wav", 1.0, Bus::Game);
        load_sfx("snd_frog_win_2.wav", 1.0, Bus::Game);
        load_sfx("snd_bird_win.wav", 1.0, Bus::Game);
        load_sfx("snd_mouse_win.wav", 1.0, Bus::Game);
        load_sfx("snd_mouse_win_2.wav", 1.0, Bus::Game);
        load_sfx("snd_win.wav", 1.0, Bus::Game);
        load_sfx("snd_viper.mp3", 1.0, Bus::Game);

        load_sfx("snd_menu_move.wav", 1.0, Bus::Ux);
        load_sfx("snd_menu_click.wav", 1.0, Bus::Ux);
        //load_music("mus_jump_at_sun_3.mp3", 1.0);

        // The menu's click, but it's the game's (muffled behind the menu).
        load_sfx_as("snd_menu_click.wav", "fly_caught", 1.0, Bus::Game);

        raylib_sys::AttachAudioBusProcessor(Bus::Game as i32, Some(game_low_pass));
    }
}

// Once a tick: the game's sound closes down while the menu's open, and opens up again after.
pub fn tick(menu_open: bool) {
    let cfg = music_config();
    let target = if menu_open { cfg.menu_lowpass_hz } else { cfg.open_lowpass_hz };
    unsafe {
        G_GAME_LOW_PASS_HZ = ease_cutoff(G_GAME_LOW_PASS_HZ, target, cfg.open_lowpass_hz, cfg.menu_lowpass_k);
        G_GAME_LOW_PASS_ON = G_GAME_LOW_PASS_HZ < cfg.open_lowpass_hz;
    }
}

// A tick's step of the cutoff, in octaves (as it's heard) rather than hz. Ends exactly at the target.
fn ease_cutoff(hz: f32, target: f32, open: f32, k: f32) -> f32 {
    let target = target.clamp(1.0, open.max(1.0));
    let from = hz.clamp(1.0, open.max(1.0));
    let eased = crate::dan_lerp(from.ln(), target.ln(), k.max(1.0)).exp();
    if (eased / target - 1.0).abs() < 0.01 { target } else { eased }
}

unsafe extern "C" fn game_low_pass(buffer: *mut std::os::raw::c_void, frames: std::os::raw::c_uint) { unsafe {
    let samples = std::slice::from_raw_parts_mut(buffer.cast::<f32>(), frames as usize * 2);
    let state = &mut *std::ptr::addr_of_mut!(G_GAME_LOW_PASS_STATE);
    if !G_GAME_LOW_PASS_ON {
        // Open: left exactly as it is. (Even at 50khz the filter takes a little off the top.)
        if let [.., l, r] = samples {
            *state = [*l, *r];
        }
        return;
    }
    low_pass(samples, G_GAME_LOW_PASS_HZ, state);
}}

// Stereo samples through an RC filter with this cutoff. state: its memory, from one buffer to the next.
pub fn low_pass(samples: &mut [f32], hz: f32, state: &mut [f32; 2]) {
    let cutoff = hz / 44100.0;
    let k = cutoff / (cutoff + 0.1591549431); // RC filter formula
    for frame in samples.chunks_exact_mut(2) {
        state[0] += k * (frame[0] - state[0]);
        state[1] += k * (frame[1] - state[1]);
        frame[0] = state[0];
        frame[1] = state[1];
    }
}

// Named after the file: snd_push.wav is "push".
fn load_sfx(filename: &str, base_volume: f32, bus: Bus) {
    let mut name = std::path::Path::new(filename).file_stem().unwrap().to_str().unwrap();
    if name.starts_with("snd_") {
        name = &name["snd_".len()..];
    }
    load_sfx_as(filename, name, base_volume, bus);
}

fn load_sfx_as(filename: &str, name: &str, base_volume: f32, bus: Bus) {
    let path = format!("{}/sounds/{}", crate::resource_dir(), filename);
    println!("Loading {}", path);

    unsafe {
        let filename_c = crate::c_str_temp(&path);
        let sound = raylib_sys::LoadSound(filename_c);

        raylib_sys::SetSoundVolume(sound, base_volume * g_sfx_volume);
        raylib_sys::SetAudioStreamBus(sound.stream, bus as i32);

        SFX.assume_init_mut().insert(name.to_owned(), Sound {
            sound,
            base_volume,
        });
    }
}

pub fn update_volumes() {
    unsafe {
        for (_k, v) in SFX.assume_init_ref() {
            raylib_sys::SetSoundVolume(v.sound, v.base_volume * g_sfx_volume);
        }
    }
}

pub fn play(name: &str) {
    unsafe {
        if (g_muted) {
            return;
        }

        if let Some(sound) = SFX.assume_init_ref().get(name) {
            raylib_sys::PlaySound(sound.sound);
        }
        else {
            crate::console::err(&format!("Could not find SFX {}", name));
        }
    }
}

pub fn ensure_playing_with_volume(name: &str, volume_mult: f32) {
    unsafe {
        if (g_muted) {
            return;
        }

        if let Some(sound) = SFX.assume_init_ref().get(name) {
            raylib_sys::SetSoundVolume(sound.sound, sound.base_volume * g_sfx_volume * volume_mult);
            if (!raylib_sys::IsSoundPlaying(sound.sound)) {
                raylib_sys::PlaySound(sound.sound);
            }
        }
        else {
            crate::console::err(&format!("Could not find SFX {}", name));
        }
    }
}

pub fn stop(name: &str) {
    unsafe {
        if let Some(sound) = SFX.assume_init_ref().get(name) {
            raylib_sys::StopSound(sound.sound);
        }
        else {
            crate::console::err(&format!("Could not find SFX {}", name));
        }
    }
}

struct Sound {
    sound: raylib_sys::Sound,
    base_volume: f32,
}

#[cfg(test)]
mod tests;
