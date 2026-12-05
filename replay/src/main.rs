use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::ExitCode;

use crossy_multi_core::{
    timeline::{Timeline, TICK_INTERVAL_US},
    Input, PlayerId, PlayerInputs, Pos,
};
use roadtoads_replay::{Playback, Recorder, Replay, ReplayError, Result, Snapshot};

const USAGE: &str = "\
Usage:
  roadtoads_replay demo <new-file.json>
  roadtoads_replay verify <file.json> [--from-frame <frame>]

demo records a scripted two-frog core simulation, not a live Windows session.
verify compares every frame; --from-frame additionally restores and replays a suffix.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args
        .next()
        .ok_or_else(|| ReplayError::Invalid(USAGE.to_owned()))?;
    if command == OsStr::new("--help") || command == OsStr::new("-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let path = PathBuf::from(
        args.next()
            .ok_or_else(|| ReplayError::Invalid(USAGE.to_owned()))?,
    );
    match command.to_str() {
        Some("demo") => {
            if args.next().is_some() {
                return Err(ReplayError::Invalid(USAGE.to_owned()));
            }
            let replay = make_demo()?;
            replay.verify()?;
            replay.save(&path)?;
            println!(
                "Recorded {} scripted frames to {}",
                replay.frames.len(),
                path.display()
            );
        }
        Some("verify") => {
            let from_frame = match args.next() {
                None => None,
                Some(option) if option == OsStr::new("--from-frame") => {
                    let value = args
                        .next()
                        .ok_or_else(|| ReplayError::Invalid(USAGE.to_owned()))?;
                    Some(
                        value
                            .to_str()
                            .and_then(|text| text.parse::<u32>().ok())
                            .ok_or_else(|| {
                                ReplayError::Invalid(
                                    "--from-frame requires a u32 frame ID".to_owned(),
                                )
                            })?,
                    )
                }
                Some(_) => return Err(ReplayError::Invalid(USAGE.to_owned())),
            };
            if args.next().is_some() {
                return Err(ReplayError::Invalid(USAGE.to_owned()));
            }
            let replay = Replay::load(&path)?;
            replay.verify()?;
            if let Some(frame_id) = from_frame {
                let mut playback = Playback::new(&replay)?;
                playback.restore(frame_id)?;
                while playback.advance()? {}
                println!(
                    "Restored frame {frame_id} and replayed through {}",
                    replay.end.frame_id
                );
            }
            println!(
                "Verified {} frames ({}..={}) from {}",
                replay.frames.len(),
                replay.header.initial.state.frame_id,
                replay.end.frame_id,
                path.display()
            );
        }
        _ => return Err(ReplayError::Invalid(USAGE.to_owned())),
    }
    Ok(())
}

fn make_demo() -> Result<Replay> {
    let mut timeline = Timeline::from_seed(Default::default(), "replay-pushing-v1");
    timeline.add_player(PlayerId(1), Pos::new_coord(8, 10));
    timeline.add_player(PlayerId(2), Pos::new_coord(9, 10));
    let initial = Snapshot::capture(timeline.top_state(), &timeline.map);
    let mut recorder = Recorder::new(initial)?;
    for frame in 1..=24 {
        let mut inputs = PlayerInputs::new();
        match frame {
            1 => {
                inputs.set(PlayerId(1), Input::Right);
            }
            3 => {
                inputs.set(PlayerId(2), Input::Left);
            }
            13 => {
                inputs.set(PlayerId(2), Input::Up);
            }
            17 => {
                inputs.set(PlayerId(1), Input::Right);
            }
            _ => {}
        }
        let before = Snapshot::capture(timeline.top_state(), &timeline.map);
        timeline.tick(Some(inputs.clone()), TICK_INTERVAL_US);
        let after = Snapshot::capture(timeline.top_state(), &timeline.map);
        recorder.record(&before, inputs, &after)?;
    }
    Ok(recorder.finish())
}
