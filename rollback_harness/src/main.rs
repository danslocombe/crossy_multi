use rollback_harness::{run, rng, Report, Scenario};

const USAGE : &str = "rollback_harness: rollback sessions over a fake network, checked against a reference run.

  rollback_harness run [FILE] [key=value ...]
      One scenario: the defaults, then FILE's lines, then the key=values. Prints the report.
  rollback_harness soak [runs=N] [FILE] [key=value | key=LO..HI ...]
      N scenarios (default 50), each with its own net_seed and map_seed (unless set), and each LO..HI drawn from
      its range (whole numbers if both ends are, else decimals; also inside values: \"join=2 3000..20000\").
      Prints a line per run. Runs are named soak_N, or NAME_N with name=NAME.
      Joins and leaves can wait for a phase of the game: \"join=2 winner 500\" (500ms into the first winner screen).
  rollback_harness defaults
      The default scenario, as a file.

A failing scenario is written to tmp/rollback/<name>.scenario: `run` it to reproduce the failure exactly.
Keys: see rollback_harness/src/scenario.rs. Exit code 1 if anything failed, 2 for bad arguments.";

fn main() {
    let args : Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        println!("{}", USAGE);
        std::process::exit(2);
    }

    let code = match args[0].as_str() {
        "run" => command_run(&args[1..]),
        "soak" => command_soak(&args[1..]),
        "defaults" => {
            print!("{}", Scenario::default().to_text());
            0
        }
        _ => {
            println!("{}", USAGE);
            2
        }
    };
    std::process::exit(code);
}

// FILE arguments and key=value arguments, in order, onto `scenario`. Values with a LO..HI in them go to `ranges`
// instead, as (key, value).
fn apply_args(scenario : &mut Scenario, args : &[String], ranges : &mut Vec<(String, String)>) -> Result<(), String> {
    for arg in args {
        match arg.split_once('=') {
            Some((key, value)) => {
                if value.contains("..") {
                    ranges.push((key.to_owned(), value.to_owned()));
                }
                else {
                    scenario.set(key, value)?;
                }
            }
            None => {
                let text = match std::fs::read_to_string(arg) {
                    Ok(text) => text,
                    Err(e) => return Err(format!("can't read {}: {}", arg, e)),
                };
                if let Err(e) = scenario.parse_into(&text) {
                    return Err(format!("{}: {}", arg, e));
                }
                if scenario.name == "default" {
                    if let Some(stem) = std::path::Path::new(arg).file_stem() {
                        scenario.name = stem.to_string_lossy().to_string();
                    }
                }
            }
        }
    }
    scenario.validate()
}

fn save_failure(scenario : &Scenario, report_text : &str) -> String {
    let dir = std::path::Path::new("tmp").join("rollback");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{}.scenario", scenario.name));
    let mut text = String::new();
    for line in report_text.lines() {
        text.push_str("# ");
        text.push_str(line);
        text.push('\n');
    }
    text.push_str(&scenario.to_text());
    let _ = std::fs::write(&path, text);
    path.to_string_lossy().to_string()
}

fn command_run(args : &[String]) -> i32 {
    let mut scenario = Scenario::default();
    let mut ranges = Vec::new();
    if let Err(e) = apply_args(&mut scenario, args, &mut ranges) {
        println!("{}", e);
        return 2;
    }
    if !ranges.is_empty() {
        println!("LO..HI ranges are for soak");
        return 2;
    }

    let (report, text) = run_catching_panics(&scenario);
    print!("{}", text);
    if report.passed() {
        0
    }
    else {
        println!("  repro: {}", save_failure(&scenario, &text));
        1
    }
}

fn command_soak(args : &[String]) -> i32 {
    let mut runs = 50;
    let mut rest = Vec::new();
    for arg in args {
        if let Some(n) = arg.strip_prefix("runs=") {
            match n.parse() {
                Ok(n) => runs = n,
                Err(_) => {
                    println!("runs: can't read '{}'", n);
                    return 2;
                }
            }
        }
        else {
            rest.push(arg.clone());
        }
    }

    let mut base = Scenario::default();
    let mut ranges = Vec::new();
    if let Err(e) = apply_args(&mut base, &rest, &mut ranges) {
        println!("{}", e);
        return 2;
    }
    let mut seeds_given = (false, false);
    for arg in rest.iter() {
        if arg.starts_with("net_seed=") {
            seeds_given.0 = true;
        }
        if arg.starts_with("map_seed=") {
            seeds_given.1 = true;
        }
    }

    let mut failures = 0;
    for i in 0..runs {
        let mut scenario = base.clone();
        // Runs are soak_N, or NAME_N given a name (so soaks run side by side don't overwrite each other's repros).
        scenario.name = if base.name == "default" { format!("soak_{}", i) } else { format!("{}_{}", base.name, i) };
        if !seeds_given.0 {
            scenario.net_seed = i as u64 + 1;
        }
        if !seeds_given.1 {
            scenario.map_seed = rng::hash(i as u64, 0x6d61_70, 0) as u32;
        }
        for (r, (key, template)) in ranges.iter().enumerate() {
            let value = match sample_ranges(template, i as u64, key_hash(key) ^ r as u64) {
                Ok(value) => value,
                Err(e) => {
                    println!("{}: {}", key, e);
                    return 2;
                }
            };
            if let Err(e) = scenario.set(key, &value) {
                println!("{}", e);
                return 2;
            }
        }
        if let Err(e) = scenario.validate() {
            println!("{}: {}", scenario.name, e);
            return 2;
        }

        let (report, text) = run_catching_panics(&scenario);
        let first_line = text.lines().next().unwrap_or("");
        let mut stalls = 0;
        let mut rollbacks = 0;
        for peer in report.peers.iter() {
            stalls += peer.stats.stalled;
            rollbacks += peer.stats.rollbacks;
        }
        println!("{}  [frames {}, rollbacks {}, stalls {}, deaths {}, pushes {}, games {}, joins {}, refused {}, drowned {}, left {}; joined in {}; left in {}{}]", first_line, report.checked_frames, rollbacks, stalls, report.deaths, report.pushes,
            report.games, report.joins, report.refused, report.drowned, report.leaves,
            rollback_harness::run::phase_counts(&report.joins_in), rollback_harness::run::phase_counts(&report.leaves_in),
            if report.missed.is_empty() { String::new() } else { format!("; never happened: {}", report.missed.join(", ")) });
        if !report.passed() {
            failures += 1;
            println!("{}", text);
            println!("  repro: {}", save_failure(&scenario, &text));
        }
    }

    println!("{} of {} runs failed", failures, runs);
    if failures > 0 { 1 } else { 0 }
}

// A panic (an assert in the session, say) is a failure like any other: reported, with a repro, and a soak goes on.
fn run_catching_panics(scenario : &Scenario) -> (Report, String) {
    // catch_unwind needs a closure.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(scenario))) {
        Ok(report) => {
            let text = report.format();
            (report, text)
        }
        Err(panic) => {
            let message = if let Some(s) = panic.downcast_ref::<String>() {
                s.clone()
            }
            else if let Some(s) = panic.downcast_ref::<&str>() {
                s.to_string()
            }
            else {
                "(no message)".to_owned()
            };
            let report = Report::panicked(scenario, message);
            let text = report.format();
            (report, text)
        }
    }
}

// Each LO..HI word of a value drawn from its range for this run (whole numbers if both ends are, else decimals):
// "2 3000..20000" might give "2 11873".
fn sample_ranges(template : &str, run : u64, key : u64) -> Result<String, String> {
    let mut words = Vec::new();
    for (w, word) in template.split_whitespace().enumerate() {
        let (lo, hi) = match word.split_once("..") {
            Some(range) => range,
            None => {
                words.push(word.to_owned());
                continue;
            }
        };
        let t = rng::hash_unit(run, key, 0x7261_6e67_65 + w as u64);
        let value = match (lo.parse::<i64>(), hi.parse::<i64>()) {
            (Ok(lo), Ok(hi)) => (lo + ((hi - lo + 1) as f64 * t) as i64).min(hi).to_string(),
            _ => match (lo.parse::<f64>(), hi.parse::<f64>()) {
                (Ok(lo), Ok(hi)) => format!("{:.4}", lo + (hi - lo) * t),
                _ => return Err(format!("can't read range {}", word)),
            },
        };
        words.push(value);
    }
    Ok(words.join(" "))
}

fn key_hash(key : &str) -> u64 {
    let mut hash : u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
