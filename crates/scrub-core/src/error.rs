use thiserror::Error;

/// Errors the engine sends back. `code()` and `exit_code()` follow the table
/// in docs/spec/08-protocol.md.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("{0}")]
    BadArgs(String),
    #[error("{0}")]
    BadTime(String),
    #[error("{0}")]
    OutOfRange(String),
    #[error("{0}")]
    NotFound(String),
    #[error("project is at rev {actual}, not {expected}")]
    RevConflict { expected: u64, actual: u64 },
    #[error("{0}")]
    Io(String),
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::BadArgs(_) => "bad_args",
            Error::BadTime(_) => "bad_time",
            Error::OutOfRange(_) => "out_of_range",
            Error::NotFound(_) => "not_found",
            Error::RevConflict { .. } => "rev_conflict",
            Error::Io(_) => "io",
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Exit code the CLI uses for an error code from the engine.
pub fn exit_code(code: &str) -> u8 {
    match code {
        "bad_args" | "bad_time" | "out_of_range" | "ambiguous_project" => 2,
        "rev_conflict" => 3,
        "not_found" | "no_project" => 4,
        "engine_unavailable" => 5,
        "timeout" => 6,
        _ => 1,
    }
}
