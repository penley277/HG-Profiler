use std::fmt;

use crate::transport::TransportError;

/// CLI-level failures. Each variant maps to a stable exit code:
/// 2 usage, 3 target unreachable, 4 tool/collector unavailable, 5 profiling failed.
#[derive(Debug)]
pub enum Error {
    Usage(String),
    Transport(String),
    Collector(String),
    Tool(String),
    Profiling(String),
    Io(String),
    Interrupted,
}

impl Error {
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Usage(_) => 2,
            Error::Transport(_) => 3,
            Error::Collector(_) | Error::Tool(_) => 4,
            Error::Profiling(_) | Error::Io(_) => 5,
            Error::Interrupted => 130,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Usage(message) => write!(f, "{message}"),
            Error::Transport(message) => write!(f, "target unreachable: {message}"),
            Error::Collector(message) => write!(f, "collector unavailable: {message}"),
            Error::Tool(message) => write!(f, "tool unavailable: {message}"),
            Error::Profiling(message) => write!(f, "profiling failed: {message}"),
            Error::Io(message) => write!(f, "I/O error: {message}"),
            Error::Interrupted => write!(f, "interrupted"),
        }
    }
}

impl From<TransportError> for Error {
    fn from(error: TransportError) -> Self {
        if error.interrupted {
            Error::Interrupted
        } else {
            Error::Transport(error.message)
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Error::Io(format!("JSON: {error}"))
    }
}
