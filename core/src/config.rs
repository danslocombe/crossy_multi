// Core's configs: tunable values in structs the client reads from its ini files (windows/config) and hot reloads, as
// Crunda's core/src/config.rs. The client takes core_registrations() and adds its own (windows/src/config.rs);
// register_config! and ConfigRegistration are here so both crates use them.
//
// Configs here are simulation values: edit them only in local games (two machines with different ones play different
// games).

use std::mem::MaybeUninit;

use fields_iter::FieldsInspect;

// A config struct the ConfigManager fills from the `[name]` section of an ini file.
pub struct ConfigRegistration {
    pub name: String,
    pub data: &'static mut dyn FieldsInspect,
}

#[macro_export]
macro_rules! register_config {
    ($registrations:expr, $name:ident, $global:expr) => {
        $global = MaybeUninit::new(Default::default());
        $registrations.push(
            $crate::config::ConfigRegistration {
                name: stringify!($name).to_owned(),
                data: $global.assume_init_mut(),
            }
        )
    };
}

pub unsafe fn core_registrations() -> Vec<ConfigRegistration> {
    let mut registrations = Vec::new();
    unsafe {
        register_config!(registrations, FliesConfig, crate::flies::g_flies_config);
    }
    registrations
}
