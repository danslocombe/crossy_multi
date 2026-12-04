// Command line arguments. Everything except --debug is dev only (ignored in publish builds).
//
//   --debug                    Debug mode (console log lines on screen).
//   --seed <seed>              Fixed map seed instead of a random one.
//   --screenshot <frames>      Run for <frames> frames then exit, capturing the last frame
//                              (or every --screenshot-interval frames). Windowed, muted.
//   --screenshot-interval <n>  Capture every n frames.
//   --screenshot-dir <dir>     Where captures go (created if missing), default '.'.
//   --screenshot-framebuffer   Also save the raw 160x160 framebuffer (before the screen shader).
//   --input-file <path>        Scripted presses, see scripted_input.rs.
//   -c <command>...            Console commands to run before the first frame, one per argument. Must be last.

#[cfg(feature = "publish")]
pub const PUBLISH: bool = true;
#[cfg(not(feature = "publish"))]
pub const PUBLISH: bool = false;

// Set for capture runs: clocks that would otherwise run in real time (the music) count frames instead,
// so the same seed, inputs and frame numbers give identical captures.
static mut g_deterministic_clock: bool = false;

pub fn deterministic_clock() -> bool {
    unsafe { g_deterministic_clock }
}

pub fn set_deterministic_clock(value: bool) {
    unsafe { g_deterministic_clock = value; }
}

#[derive(Default, Debug)]
pub struct LaunchArgs {
    pub debug: bool,
    pub seed: Option<String>,
    pub screenshot_frames: Option<i64>,
    pub screenshot_interval: Option<i64>,
    pub screenshot_dir: String,
    pub screenshot_framebuffer: bool,
    pub input_file: Option<String>,
    pub commands: Vec<String>,
}

impl LaunchArgs {
    pub fn parse(args: &[String]) -> Self {
        let mut parsed = LaunchArgs {
            screenshot_dir: ".".to_owned(),
            ..Default::default()
        };

        let mut i = 1;
        while i < args.len() {
            let arg = args[i].as_str();
            let next = args.get(i + 1);

            if arg.eq_ignore_ascii_case("--debug") {
                parsed.debug = true;
            }
            else if PUBLISH {
                // Dev flags are ignored in publish builds.
            }
            else if arg.eq_ignore_ascii_case("-c") {
                for command in &args[(i + 1)..] {
                    parsed.commands.push(command.clone());
                }
                break;
            }
            else if arg.eq_ignore_ascii_case("--screenshot-framebuffer") {
                parsed.screenshot_framebuffer = true;
            }
            else if arg.eq_ignore_ascii_case("--seed") && next.is_some() {
                parsed.seed = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--screenshot") && next.is_some() {
                parsed.screenshot_frames = parse_positive(arg, next.unwrap());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--screenshot-interval") && next.is_some() {
                parsed.screenshot_interval = parse_positive(arg, next.unwrap());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--screenshot-dir") && next.is_some() {
                parsed.screenshot_dir = next.unwrap().clone();
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--input-file") && next.is_some() {
                parsed.input_file = Some(next.unwrap().clone());
                i += 1;
            }
            else {
                println!("Ignoring unknown argument '{}'", arg);
            }

            i += 1;
        }

        parsed
    }

    pub fn should_capture(&self, frame: i64) -> bool {
        let Some(last) = self.screenshot_frames else {
            return false;
        };

        match self.screenshot_interval {
            Some(interval) => frame % interval == 0 || frame == last,
            None => frame == last,
        }
    }

    pub fn should_exit(&self, frame: i64) -> bool {
        match self.screenshot_frames {
            Some(last) => frame >= last,
            None => false,
        }
    }
}

fn parse_positive(flag: &str, value: &str) -> Option<i64> {
    match value.parse::<i64>() {
        Ok(x) if x > 0 => Some(x),
        _ => {
            println!("Expected a positive frame count after {}, got '{}'", flag, value);
            None
        }
    }
}
