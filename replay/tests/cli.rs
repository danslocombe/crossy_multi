use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crossy_multi_core::{timeline::Timeline, Input, PlayerId, PlayerInputs, Pos};
use roadtoads_replay::{LiveRecording, Replay};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "roadtoads-replay-{}-{nonce}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!(
                "Could not remove replay test directory {}: {error}",
                self.0.display()
            );
        }
    }
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_roadtoads_replay"))
}

#[test]
fn demo_verify_and_restore_work_without_overwriting_captures() {
    let directory = TestDirectory::new();
    let path = directory.0.join("two frogs.json");
    let result = cli().arg("demo").arg(&path).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(Replay::load(&path).unwrap().end.frame_count, 24);
    let original = std::fs::read(&path).unwrap();

    let result = cli()
        .arg("verify")
        .arg(&path)
        .args(["--from-frame", "3"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("Restored frame 3 and replayed through 24"));
    assert!(stdout.contains("Verified 24 frames"));

    let result = cli().arg("demo").arg(&path).output().unwrap();
    assert!(!result.status.success());
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn requesting_a_later_checkpoint_does_not_hide_earlier_divergence() {
    let directory = TestDirectory::new();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("pushing.replay.json");
    let mut replay = Replay::load(fixture).unwrap();
    replay.frames[4]
        .expected_state
        .get_player_mut(PlayerId(1))
        .unwrap()
        .pos = Pos::new_coord(12, 10);
    let path = directory.0.join("divergent.json");
    replay.save(&path).unwrap();
    let result = cli()
        .arg("verify")
        .arg(path)
        .args(["--from-frame", "12"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(stderr.contains("frame 5: replay diverged"), "{stderr}");
    assert!(stderr.contains("$.player_states.inner[1].pos.Coord.x"));
}

#[test]
fn invalid_files_and_arguments_exit_with_errors() {
    let directory = TestDirectory::new();
    let path = directory.0.join("truncated.json");
    std::fs::write(&path, b"{").unwrap();
    let result = cli().arg("verify").arg(&path).output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("replay JSON error"));
    let result = cli()
        .arg("verify")
        .arg(&path)
        .args(["--from-frame", "-1"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("requires a u32 frame ID"));
    assert!(!cli().output().unwrap().status.success());
    assert!(cli().arg("--help").output().unwrap().status.success());
}

#[test]
fn live_capture_save_failures_are_retryable_and_the_cli_can_replay_the_result() {
    let directory = TestDirectory::new();
    let path = directory.0.join("live gameplay.json");
    let mut timeline = Timeline::from_seed(Default::default(), "live-save");
    timeline.add_player(PlayerId(1), Pos::new_coord(8, 10));
    timeline.add_player(PlayerId(2), Pos::new_coord(9, 10));
    let mut recording = LiveRecording::default();
    assert!(recording.save(&path).is_err());
    assert!(!path.exists());
    recording.start(&timeline).unwrap();
    let mut inputs = PlayerInputs::new();
    inputs.set(PlayerId(1), Input::Right);
    recording.tick(&mut timeline, inputs).unwrap();
    assert!(recording.save(&path).is_err());
    assert!(recording.is_recording());
    recording.stop().unwrap();

    let missing_parent = directory.0.join("missing").join("capture.json");
    assert!(recording.save(&missing_parent).is_err());
    assert!(recording.has_unsaved_capture());
    assert!(recording.start(&timeline).is_err());
    std::fs::write(&path, b"existing capture").unwrap();
    assert!(recording.save(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing capture");
    assert!(recording.has_unsaved_capture());

    let saved = directory.0.join("retry.json");
    recording.save(&saved).unwrap();
    assert!(!recording.has_unsaved_capture());
    let result = cli()
        .arg("verify")
        .arg(&saved)
        .args(["--from-frame", "0"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(recording.start(&Timeline::new(Default::default())).is_err());
    assert_eq!(recording.replay().unwrap().end.frame_count, 1);
    recording.start(&timeline).unwrap();
    assert_eq!(recording.replay().unwrap().end.frame_count, 0);
    assert!(recording.has_unsaved_capture());
    assert_eq!(Replay::load(&saved).unwrap().end.frame_count, 1);
}
