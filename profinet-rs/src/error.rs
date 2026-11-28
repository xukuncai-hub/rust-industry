//! Error type.

use std::fmt;
use std::io;

/// Errors produced by this crate.
#[derive(Debug)]
pub enum Error {
    /// Underlying I/O error.
    Io(io::Error),
    /// Malformed Ethernet frame.
    Frame(String),
    /// Malformed or unsupported DCP message.
    Dcp(String),
    /// Malformed or unsupported RT frame.
    Rt(String),
    /// Invalid configuration or state.
    Config(String),
    /// Receive timeout.
    Timeout,
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::Timeout,
            _ => Self::Io(error),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Frame(message) => write!(f, "Ethernet frame error: {message}"),
            Self::Dcp(message) => write!(f, "DCP error: {message}"),
            Self::Rt(message) => write!(f, "RT frame error: {message}"),
            Self::Config(message) => write!(f, "configuration error: {message}"),
            Self::Timeout => write!(f, "receive timeout"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

/// Result alias.
pub type Result<T> = std::result::Result<T, Error>;
