//! Error types, including S7 item-level return codes.

use std::fmt;
use std::io;

/// Per-item return code in S7 read/write responses (S7.Net `ReadWriteErrorCode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RwErrorCode {
    /// 0x00 reserved.
    Reserved,
    /// 0x01 hardware fault.
    HardwareFault,
    /// 0x03 accessing the object is not allowed.
    AccessingObjectNotAllowed,
    /// 0x05 address out of range.
    AddressOutOfRange,
    /// 0x06 data type not supported.
    DataTypeNotSupported,
    /// 0x07 data type inconsistent.
    DataTypeInconsistent,
    /// 0x0A object does not exist.
    ObjectDoesNotExist,
    /// 0xFF success.
    Success,
    /// Any other code.
    Other(u8),
}

impl RwErrorCode {
    /// Maps a raw return code.
    pub fn from_u8(code: u8) -> Self {
        match code {
            0x00 => Self::Reserved,
            0x01 => Self::HardwareFault,
            0x03 => Self::AccessingObjectNotAllowed,
            0x05 => Self::AddressOutOfRange,
            0x06 => Self::DataTypeNotSupported,
            0x07 => Self::DataTypeInconsistent,
            0x0A => Self::ObjectDoesNotExist,
            0xFF => Self::Success,
            other => Self::Other(other),
        }
    }

    /// Returns the raw return code.
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Reserved => 0x00,
            Self::HardwareFault => 0x01,
            Self::AccessingObjectNotAllowed => 0x03,
            Self::AddressOutOfRange => 0x05,
            Self::DataTypeNotSupported => 0x06,
            Self::DataTypeInconsistent => 0x07,
            Self::ObjectDoesNotExist => 0x0A,
            Self::Success => 0xFF,
            Self::Other(code) => code,
        }
    }
}

impl fmt::Display for RwErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Reserved => "reserved error code",
            Self::HardwareFault => "hardware fault",
            Self::AccessingObjectNotAllowed => "accessing object not allowed",
            Self::AddressOutOfRange => "address out of range",
            Self::DataTypeNotSupported => "data type not supported",
            Self::DataTypeInconsistent => "data type inconsistent",
            Self::ObjectDoesNotExist => "object does not exist",
            Self::Success => "success",
            Self::Other(code) => return write!(f, "unknown return code 0x{code:02X}"),
        };
        write!(f, "{text} (0x{:02X})", self.as_u8())
    }
}

/// Errors produced by this crate.
#[derive(Debug)]
pub enum Error {
    /// Underlying I/O error.
    Io(io::Error),
    /// Socket timeout.
    Timeout,
    /// An operation was attempted before [`open`](crate::Plc::open).
    NotConnected,
    /// Connection handshake failed.
    Connection(String),
    /// Malformed or unexpected response.
    Protocol(String),
    /// S7 header error class/code (non-zero means the request failed globally).
    S7 {
        /// S7 error class.
        error_class: u8,
        /// S7 error code.
        error_code: u8,
    },
    /// A single item in a multi-variable request failed.
    Item {
        /// Item index.
        index: usize,
        /// Item return code.
        code: RwErrorCode,
    },
    /// Address string cannot be parsed.
    InvalidAddress(String),
    /// Data does not match the expected type or length.
    InvalidData(String),
    /// Invalid argument or unsupported combination.
    InvalidArgument(String),
    /// The request or response exceeds the negotiated PDU size.
    PduLimit(String),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::Timeout,
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe => Self::Connection("connection closed by peer".into()),
            _ => Self::Io(error),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Timeout => write!(f, "S7 timeout"),
            Self::NotConnected => write!(f, "PLC is not connected"),
            Self::Connection(message) => write!(f, "connection error: {message}"),
            Self::Protocol(message) => write!(f, "protocol error: {message}"),
            Self::S7 {
                error_class,
                error_code,
            } => write!(
                f,
                "S7 error class 0x{error_class:02X}, code 0x{error_code:02X}"
            ),
            Self::Item { index, code } => {
                write!(f, "item {index} failed: {code}")
            }
            Self::InvalidAddress(message) => write!(f, "invalid S7 address: {message}"),
            Self::InvalidData(message) => write!(f, "invalid S7 data: {message}"),
            Self::InvalidArgument(message) => write!(f, "invalid argument: {message}"),
            Self::PduLimit(message) => write!(f, "PDU limit: {message}"),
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

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_code_roundtrip() {
        for code in [0u8, 1, 3, 5, 6, 7, 10, 0xFF, 0x42] {
            assert_eq!(RwErrorCode::from_u8(code).as_u8(), code);
        }
    }
}
