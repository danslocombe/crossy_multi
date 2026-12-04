// Finds the resources directory: next to the exe (shipped builds), up from target/<profile> (cargo run),
// then relative to the working directory. Ported from Crunda's client/src/resource_dir.rs.
//
// A resource dir must contain roadtoads.resource_info starting with "ROADTOADS_RESOURCE_DIR".

use std::mem::MaybeUninit;

static mut g_resource_dir: MaybeUninit<String> = MaybeUninit::uninit();

pub fn init() {
    if try_init() {
        info!("Resource dir '{}'", get());
    }
    else {
        err!("Could not find resource dir");
        panic!("Could not find resource dir");
    }
}

pub fn get() -> &'static str {
    unsafe {
        g_resource_dir.assume_init_ref()
    }
}

fn try_init() -> bool {
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            let exe_dir = exe_dir.to_string_lossy();

            // Shipped build: builds/roadtoads.exe next to builds/resources.
            if try_set(&format!("{}/resources", exe_dir)) {
                return true;
            }

            // cargo run: windows/target/<profile>/roadtoads.exe.
            if try_set(&format!("{}/../../resources", exe_dir)) {
                return true;
            }
        }
    }

    if try_set("./resources") {
        return true;
    }

    // Running from the repo root.
    if try_set("./windows/resources") {
        return true;
    }

    false
}

fn try_set(dir: &str) -> bool {
    let marker_path = format!("{}/roadtoads.resource_info", dir);
    let Ok(contents) = std::fs::read_to_string(&marker_path) else {
        return false;
    };

    if !contents.starts_with("ROADTOADS_RESOURCE_DIR") {
        err!("Unexpected resource info file contents at {}", marker_path);
        return false;
    }

    let normalized = match std::fs::canonicalize(dir) {
        Ok(path) => strip_verbatim_prefix(path.to_string_lossy().into_owned()),
        Err(_) => dir.to_owned(),
    };

    unsafe {
        g_resource_dir = MaybeUninit::new(normalized);
    }

    true
}

// canonicalize on Windows returns \\?\C:\... which raylib's file loading doesn't like.
fn strip_verbatim_prefix(path: String) -> String {
    match path.strip_prefix(r"\\?\") {
        Some(stripped) => stripped.to_owned(),
        None => path,
    }
}
