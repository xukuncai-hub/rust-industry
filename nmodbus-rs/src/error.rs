//! Error and Modbus exception types.

use std::fmt;
use std::io;

/// Modbus exception codes returned by a slave (NModbus `SlaveExceptionCodes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ExceptionCode {
    /// 0x01 – function code not supported by the slave.
    IllegalFunction = 0x01,
    /// 0x02 – data address is not available on the slave.
    IllegalDataAddress = 0x02,
    /// 0x03 – a value in the request is out of range.
    IllegalDataValue = 0x03,
    /// 0x04 – unrecoverable error while processing the request.
    SlaveDeviceFailure = 0x04,
    /// 0x05 – request accepted, processing takes a long time.
    Acknowledge = 0x05,
    /// 0x06 – slave is busy processing another request.
    SlaveDeviceBusy = 0x06,
    /// 0x08 – parity error while reading extended memory.
    MemoryParityError = 0x08,
    /// 0x0A – gateway path unavailable.
    GatewayPathUnavailable = 0x0A,
    /// 0x0B – gateway target device failed to respond.
    GatewayTargetFailedToRespond = 0x0B,
}

impl ExceptionCode {
    /// Maps a raw exception byte to an `ExceptionCode`.
    pub fn from_u8(code: u8) -> Option<Self> {
        Some(match code {
            0x01 => Self::IllegalFunction,
            0x02 => Self::IllegalDataAddress,
            0x03 => Self::IllegalDataValue,
            0x04 => Self::SlaveDeviceFailure,
            0x05 => Self::Acknowledge,
            0x06 => Self::SlaveDeviceBusy,
            0x08 => Self::MemoryParityError,
            0x0A => Self::GatewayPathUnavailable,
            0x0B => Self::GatewayTargetFailedToRespond,
            _ => return None,
        })
    }

    /// Returns the raw exception byte.
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

impl fmt::Display for ExceptionCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::IllegalFunction => "illegal function",
            Self::IllegalDataAddress => "illegal data address",
            Self::IllegalDataValue => "illegal data value",
            Self::SlaveDeviceFailure => "slave device failure",
            Self::Acknowledge => "acknowledge",
            Self::SlaveDeviceBusy => "slave device busy",
            Self::MemoryParityError => "memory parity error",
            Self::GatewayPathUnavailable => "gateway path unavailable",
            Self::GatewayTargetFailedToRespond => "gateway target failed to respond",
        };
        write!(f, "{text} (0x{:02X})", self.as_u8())
    }
}

/// Errors produced by this crate.
#[derive(Debug)]
pub enum Error {
    /// Underlying I/O failure (socket, serial port, ...).
    Io(io::Error),
    /// No (complete) response arrived before the transport timeout.
    Timeout,
    /// The RTU frame checksum did not match.
    BadCrc {
        /// CRC received on the wire.
        actual: u16,
        /// CRC computed over the received bytes.
        expected: u16,
    },
    /// The peer answered, but the frame is not a valid reply to the request.
    InvalidResponse(String),
    /// The slave answered with a Modbus exception.
    Exception {
        /// Unit id that produced the exception.
        unit: u8,
        /// Function code of the request.
        function: u8,
        /// Exception code returned by the slave.
        code: ExceptionCode,
    },
    /// A request parameter is outside the Modbus limits.
    InvalidArgument(String),
    /// The function code or transport feature is not implemented.
    Unsupported(String),
    /// The connection was closed by the peer.
    TransportClosed,
}

impl Error {
    /// Returns `true` for timeouts (including I/O timeouts).
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::Timeout,
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe => Self::TransportClosed,
            _ => Self::Io(error),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Timeout => write!(f, "Modbus transport timeout"),
            Self::BadCrc { actual, expected } => {
                write!(
                    f,
                    "CRC mismatch: received 0x{actual:04X}, computed 0x{expected:04X}"
                )
            }
            Self::InvalidResponse(msg) => write!(f, "invalid Modbus response: {msg}"),
            Self::Exception {
                unit,
                function,
                code,
            } => write!(
                f,
                "Modbus exception from unit {unit}, function 0x{function:02X}: {code}"
            ),
            Self::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported: {msg}"),
            Self::TransportClosed => write!(f, "transport closed by peer"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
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
    fn exception_code_roundtrip() {
        for code in [1u8, 2, 3, 4, 5, 6, 8, 10, 11] {
            assert_eq!(ExceptionCode::from_u8(code).unwrap().as_u8(), code);
        }
        assert!(ExceptionCode::from_u8(0x07).is_none());
    }

    #[test]
    fn io_timeouts_map_to_timeout() {
        let e = Error::from(io::Error::new(io::ErrorKind::TimedOut, "t"));
        assert!(e.is_timeout());
        let e = Error::from(io::Error::new(io::ErrorKind::WouldBlock, "w"));
        assert!(e.is_timeout());
    }
}
