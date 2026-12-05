use std::path::Path;

use crossy_multi_core::{
    timeline::{Timeline, TICK_INTERVAL_US},
    PlayerInputs,
};

use crate::{Recorder, Replay, ReplayError, Result, Snapshot};

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Recording(Recorder),
    Stopped {
        replay: Replay,
        saved: bool,
    },
}

/// Developer capture lifecycle, shared by the native client and headless tests.
#[derive(Default)]
pub struct LiveRecording {
    state: State,
}

impl LiveRecording {
    pub fn is_recording(&self) -> bool {
        matches!(self.state, State::Recording(_))
    }

    pub fn has_unsaved_capture(&self) -> bool {
        matches!(
            self.state,
            State::Recording(_) | State::Stopped { saved: false, .. }
        )
    }

    pub fn replay(&self) -> Option<&Replay> {
        match &self.state {
            State::Idle => None,
            State::Recording(recorder) => Some(&recorder.replay),
            State::Stopped { replay, .. } => Some(replay),
        }
    }

    pub fn start(&mut self, timeline: &Timeline) -> Result<()> {
        if self.has_unsaved_capture() {
            return Err(ReplayError::Invalid(
                "stop and save or discard the current capture before starting another".to_owned(),
            ));
        }
        if timeline.top_state().player_states.count_populated() == 0 {
            return Err(ReplayError::Invalid(
                "join the intended players before starting a recording".to_owned(),
            ));
        }
        let recorder = Recorder::new(Snapshot::capture(timeline.top_state(), &timeline.map))?;
        self.state = State::Recording(recorder);
        Ok(())
    }

    pub fn stop(&mut self) -> Result<()> {
        match std::mem::take(&mut self.state) {
            State::Recording(recorder) => {
                self.state = State::Stopped {
                    replay: recorder.finish(),
                    saved: false,
                };
                Ok(())
            }
            state => {
                self.state = state;
                Err(ReplayError::Invalid("no recording is running".to_owned()))
            }
        }
    }

    pub fn save(&mut self, path: impl AsRef<Path>) -> Result<()> {
        match &mut self.state {
            State::Stopped { replay, saved } => {
                replay.save(path)?;
                *saved = true;
                Ok(())
            }
            _ => Err(ReplayError::Invalid(
                "stop a recording before saving it".to_owned(),
            )),
        }
    }

    pub fn discard(&mut self) -> Result<()> {
        if !matches!(self.state, State::Stopped { .. }) {
            return Err(ReplayError::Invalid(
                "stop a recording before discarding it".to_owned(),
            ));
        }
        self.state = State::Idle;
        Ok(())
    }

    /// Also call while paused, so console edits cannot silently invalidate a capture.
    pub fn check_current(&mut self, timeline: &Timeline) -> Result<()> {
        let result = match &self.state {
            State::Recording(recorder) => {
                recorder.check_snapshot(&Snapshot::capture(timeline.top_state(), &timeline.map))
            }
            _ => Ok(()),
        };
        if result.is_err() {
            self.stop()?;
        }
        result
    }

    /// Advance the real timeline exactly once, even if recording fails.
    /// Inputs are the already-buffered commands; presentation is not run here.
    pub fn tick(&mut self, timeline: &mut Timeline, inputs: PlayerInputs) -> Result<()> {
        let result = match &mut self.state {
            State::Recording(recorder) => {
                let before = Snapshot::capture(timeline.top_state(), &timeline.map);
                timeline.tick(Some(inputs.clone()), TICK_INTERVAL_US);
                let after = Snapshot::capture(timeline.top_state(), &timeline.map);
                recorder.record(&before, inputs, &after)
            }
            _ => {
                timeline.tick(Some(inputs), TICK_INTERVAL_US);
                Ok(())
            }
        };
        if result.is_err() {
            self.stop()?;
        }
        result
    }
}
