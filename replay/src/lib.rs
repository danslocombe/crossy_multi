mod error;
mod recording;
mod simulation;

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use crossy_multi_core::{timeline::TICK_INTERVAL_US, GameState, PlayerInputs};
use serde::{Deserialize, Serialize};

pub use error::{ReplayError, Result, StateDifference};
pub use recording::LiveRecording;
pub use simulation::{compare_states, Simulation, Snapshot};
use simulation::{next_frame_and_time, require_same_state, state_value};

pub const FORMAT_VERSION: u32 = 1;
/// Bump when core simulation semantics or its serialized state change.
pub const SIMULATION_VERSION: &str = "roadtoads-core-4505eed-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub format_version: u32,
    pub simulation_version: String,
    pub tick_interval_us: u32,
    pub initial: Snapshot,
}

/// Inputs for frame f transform state f-1 into expected_state at frame f.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub frame_id: u32,
    pub inputs: PlayerInputs,
    pub expected_state: GameState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct End {
    pub frame_id: u32,
    pub frame_count: u32,
    pub expected_state: GameState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replay {
    pub header: Header,
    pub frames: Vec<Frame>,
    pub end: End,
}

impl Replay {
    /// Parse and validate the recording structure. Use verify to execute playback.
    pub fn from_reader(reader: impl Read) -> Result<Self> {
        let replay: Self = serde_json::from_reader(reader)?;
        replay.validate()?;
        Ok(replay)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_reader(BufReader::new(File::open(path)?))
    }

    pub fn to_writer(&self, mut writer: impl Write) -> Result<()> {
        self.validate()?;
        serde_json::to_writer_pretty(&mut writer, self)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        Ok(())
    }

    /// Never overwrite an existing capture.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        self.validate()?;
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        self.to_writer(BufWriter::new(file))
    }

    pub fn validate(&self) -> Result<()> {
        if self.header.format_version != FORMAT_VERSION {
            return Err(ReplayError::Invalid(format!(
                "unsupported format version {}; expected {FORMAT_VERSION}",
                self.header.format_version
            )));
        }
        if self.header.simulation_version != SIMULATION_VERSION {
            return Err(ReplayError::Invalid(format!(
                "incompatible simulation version {:?}; expected {SIMULATION_VERSION:?}",
                self.header.simulation_version
            )));
        }
        if self.header.tick_interval_us != TICK_INTERVAL_US {
            return Err(ReplayError::Invalid(format!(
                "tick interval must be {TICK_INTERVAL_US} microseconds, got {}",
                self.header.tick_interval_us
            )));
        }
        state_value(&self.header.initial.state)?;
        let frame_count = u32::try_from(self.frames.len())
            .map_err(|_| ReplayError::Invalid("too many frames".to_owned()))?;
        if self.end.frame_count != frame_count {
            return Err(ReplayError::Invalid(format!(
                "end declares {} frames, but recording contains {frame_count}",
                self.end.frame_count
            )));
        }

        let mut previous = &self.header.initial.state;
        for frame in &self.frames {
            validate_frame(previous, frame)?;
            previous = &frame.expected_state;
        }
        if self.end.frame_id != previous.frame_id {
            return Err(ReplayError::Invalid(format!(
                "end frame is {}, expected {}",
                self.end.frame_id, previous.frame_id
            )));
        }
        require_same_state(
            previous,
            &self.end.expected_state,
            previous.frame_id,
            "end state differs from last recorded state",
        )
    }

    pub fn verify(&self) -> Result<Snapshot> {
        let mut playback = Playback::new(self)?;
        while playback.advance()? {}
        Ok(playback.save())
    }
}

/// Observes actual ticks, rather than re-simulating them to manufacture expectations.
pub struct Recorder {
    replay: Replay,
}

impl Recorder {
    pub fn new(initial: Snapshot) -> Result<Self> {
        state_value(&initial.state)?;
        let end = End {
            frame_id: initial.state.frame_id,
            frame_count: 0,
            expected_state: initial.state.clone(),
        };
        Ok(Self {
            replay: Replay {
                header: Header {
                    format_version: FORMAT_VERSION,
                    simulation_version: SIMULATION_VERSION.to_owned(),
                    tick_interval_us: TICK_INTERVAL_US,
                    initial,
                },
                frames: Vec::new(),
                end,
            },
        })
    }

    pub fn check_snapshot(&self, snapshot: &Snapshot) -> Result<()> {
        let seed = self.replay.header.initial.map_seed;
        if snapshot.map_seed != seed {
            return Err(ReplayError::Invalid(format!(
                "map seed changed during recording: expected {seed}, got {}",
                snapshot.map_seed
            )));
        }
        require_same_state(
            &self.replay.end.expected_state,
            &snapshot.state,
            snapshot.state.frame_id,
            "unrecorded mutation before tick",
        )
    }

    pub fn record(
        &mut self,
        before: &Snapshot,
        inputs: PlayerInputs,
        after: &Snapshot,
    ) -> Result<()> {
        self.check_snapshot(before)?;
        if after.map_seed != before.map_seed {
            return Err(ReplayError::Invalid(format!(
                "map seed changed during tick: before {}, after {}",
                before.map_seed, after.map_seed
            )));
        }
        let frame = Frame {
            frame_id: after.state.frame_id,
            inputs,
            expected_state: after.state.clone(),
        };
        validate_frame(&before.state, &frame)?;
        let frame_count = self
            .replay
            .end
            .frame_count
            .checked_add(1)
            .ok_or_else(|| ReplayError::Invalid("too many frames".to_owned()))?;
        self.replay.end = End {
            frame_id: frame.frame_id,
            frame_count,
            expected_state: frame.expected_state.clone(),
        };
        self.replay.frames.push(frame);
        Ok(())
    }

    pub fn finish(self) -> Replay {
        self.replay
    }
}

pub struct Playback<'a> {
    replay: &'a Replay,
    simulation: Simulation,
    next_index: usize,
}

impl<'a> Playback<'a> {
    pub fn new(replay: &'a Replay) -> Result<Self> {
        replay.validate()?;
        Ok(Self {
            replay,
            simulation: Simulation::from_snapshot(&replay.header.initial)?,
            next_index: 0,
        })
    }

    pub fn state(&self) -> &GameState {
        self.simulation.state()
    }

    pub fn save(&self) -> Snapshot {
        self.simulation.save()
    }

    /// Advances one recorded frame; false means the recording is complete.
    pub fn advance(&mut self) -> Result<bool> {
        let Some(frame) = self.replay.frames.get(self.next_index) else {
            return Ok(false);
        };
        self.simulation.advance(frame.inputs.clone())?;
        require_same_state(
            &frame.expected_state,
            self.simulation.state(),
            frame.frame_id,
            "replay diverged",
        )?;
        self.next_index += 1;
        Ok(true)
    }

    /// Restores state after this frame; the next advance applies frame+1's inputs.
    /// This checks the suffix only. Verify the full replay before trusting its checkpoints.
    pub fn restore(&mut self, frame_id: u32) -> Result<()> {
        let initial_frame = self.replay.header.initial.state.frame_id;
        if frame_id < initial_frame || frame_id > self.replay.end.frame_id {
            return Err(ReplayError::Invalid(format!(
                "cannot restore frame {frame_id}; recorded range is {initial_frame}..={}",
                self.replay.end.frame_id
            )));
        }
        let offset = usize::try_from(frame_id - initial_frame)
            .map_err(|_| ReplayError::Invalid("checkpoint offset is too large".to_owned()))?;
        let state = if offset == 0 {
            &self.replay.header.initial.state
        } else {
            &self.replay.frames[offset - 1].expected_state
        };
        self.simulation.restore(&Snapshot {
            map_seed: self.replay.header.initial.map_seed,
            state: state.clone(),
        })?;
        self.next_index = offset;
        Ok(())
    }
}

fn validate_frame(previous: &GameState, frame: &Frame) -> Result<()> {
    let (expected_frame, expected_time) = next_frame_and_time(previous)?;
    if frame.frame_id != expected_frame {
        return Err(ReplayError::Invalid(format!(
            "expected frame {expected_frame}, got {}; frames must be contiguous",
            frame.frame_id
        )));
    }
    if frame.expected_state.frame_id != frame.frame_id
        || frame.expected_state.time_us != expected_time
    {
        return Err(ReplayError::Invalid(format!(
            "frame {} has state frame/time {}/{}, expected {expected_frame}/{expected_time}",
            frame.frame_id, frame.expected_state.frame_id, frame.expected_state.time_us
        )));
    }
    if frame.inputs != frame.expected_state.player_inputs {
        return Err(ReplayError::Invalid(format!(
            "frame {} commands differ from its state's player_inputs",
            frame.frame_id
        )));
    }
    state_value(&frame.expected_state)?;
    Ok(())
}
