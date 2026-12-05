use std::fmt;

use serde_json::Value;

#[derive(Debug)]
pub struct StateDifference {
    pub path: String,
    pub expected: Option<Value>,
    pub actual: Option<Value>,
}

#[derive(Debug)]
pub enum ReplayError {
    Io(std::io::Error),
    Json(serde_json::Error),
    Invalid(String),
    StateMismatch {
        frame_id: u32,
        context: &'static str,
        difference: Box<StateDifference>,
    },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "replay I/O error: {error}"),
            Self::Json(error) => write!(f, "replay JSON error: {error}"),
            Self::Invalid(message) => write!(f, "invalid replay: {message}"),
            Self::StateMismatch {
                frame_id,
                context,
                difference,
            } => {
                let expected = difference
                    .expected
                    .as_ref()
                    .map(Value::to_string)
                    .unwrap_or_else(|| "<missing>".to_owned());
                let actual = difference
                    .actual
                    .as_ref()
                    .map(Value::to_string)
                    .unwrap_or_else(|| "<missing>".to_owned());
                write!(
                    f,
                    "frame {frame_id}: {context} at {}: expected {expected}, actual {actual}",
                    difference.path
                )
            }
        }
    }
}

impl std::error::Error for ReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ReplayError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for ReplayError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

pub type Result<T> = std::result::Result<T, ReplayError>;
