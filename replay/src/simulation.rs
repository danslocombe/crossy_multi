use crossy_multi_core::{map::Map, timeline::TICK_INTERVAL_US, GameState, PlayerInputs};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ReplayError, Result, StateDifference};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub map_seed: u32,
    pub state: GameState,
}

impl Snapshot {
    pub fn capture(state: &GameState, map: &Map) -> Self {
        Self {
            map_seed: map.get_seed(),
            state: state.clone(),
        }
    }
}

/// A headless adapter over the existing game transition, not a second simulation.
pub struct Simulation {
    state: GameState,
    map: Map,
}

impl Simulation {
    pub fn from_snapshot(snapshot: &Snapshot) -> Result<Self> {
        state_value(&snapshot.state)?;
        Ok(Self {
            state: snapshot.state.clone(),
            map: Map::exact_seed(snapshot.map_seed),
        })
    }

    pub fn state(&self) -> &GameState {
        &self.state
    }

    pub fn map(&self) -> &Map {
        &self.map
    }

    pub fn save(&self) -> Snapshot {
        Snapshot::capture(&self.state, &self.map)
    }

    pub fn restore(&mut self, snapshot: &Snapshot) -> Result<()> {
        *self = Self::from_snapshot(snapshot)?;
        Ok(())
    }

    pub fn advance(&mut self, inputs: PlayerInputs) -> Result<()> {
        next_frame_and_time(&self.state)?;
        self.state = self
            .state
            .simulate(Some(inputs), TICK_INTERVAL_US, &self.map);
        Ok(())
    }
}

pub(crate) fn next_frame_and_time(state: &GameState) -> Result<(u32, u32)> {
    let frame_id = state
        .frame_id
        .checked_add(1)
        .ok_or_else(|| ReplayError::Invalid("simulation frame ID would overflow".to_owned()))?;
    let time_us = state
        .time_us
        .checked_add(TICK_INTERVAL_US)
        .ok_or_else(|| ReplayError::Invalid("simulation time would overflow".to_owned()))?;
    Ok((frame_id, time_us))
}

pub(crate) fn state_value(state: &GameState) -> Result<Value> {
    let value = serde_json::to_value(state)?;
    // JSON turns non-finite floats into null. Reject states that cannot round-trip.
    let _: GameState = serde_json::from_value(value.clone())?;
    Ok(value)
}

pub fn compare_states(expected: &GameState, actual: &GameState) -> Result<Option<StateDifference>> {
    let expected = state_value(expected)?;
    let actual = state_value(actual)?;
    Ok(first_difference(Some(&expected), Some(&actual), "$"))
}

pub(crate) fn require_same_state(
    expected: &GameState,
    actual: &GameState,
    frame_id: u32,
    context: &'static str,
) -> Result<()> {
    if let Some(difference) = compare_states(expected, actual)? {
        return Err(ReplayError::StateMismatch {
            frame_id,
            context,
            difference: Box::new(difference),
        });
    }
    Ok(())
}

fn first_difference(
    expected: Option<&Value>,
    actual: Option<&Value>,
    path: &str,
) -> Option<StateDifference> {
    match (expected, actual) {
        (Some(Value::Object(expected)), Some(Value::Object(actual))) => {
            for key in expected
                .keys()
                .chain(actual.keys().filter(|key| !expected.contains_key(*key)))
            {
                if let Some(difference) =
                    first_difference(expected.get(key), actual.get(key), &format!("{path}.{key}"))
                {
                    return Some(difference);
                }
            }
            None
        }
        (Some(Value::Array(expected)), Some(Value::Array(actual))) => {
            for index in 0..expected.len().max(actual.len()) {
                if let Some(difference) = first_difference(
                    expected.get(index),
                    actual.get(index),
                    &format!("{path}[{index}]"),
                ) {
                    return Some(difference);
                }
            }
            None
        }
        (Some(Value::Number(expected)), Some(Value::Number(actual)))
            if expected.to_string() == actual.to_string() =>
        {
            None
        }
        (Some(Value::Number(_)), Some(Value::Number(_))) => Some(StateDifference {
            path: path.to_owned(),
            expected: expected.cloned(),
            actual: actual.cloned(),
        }),
        _ if expected == actual => None,
        _ => Some(StateDifference {
            path: path.to_owned(),
            expected: expected.cloned(),
            actual: actual.cloned(),
        }),
    }
}
