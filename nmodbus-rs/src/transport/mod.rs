//! Pluggable client transports: Modbus TCP, Modbus RTU (generic byte stream or serial port).

pub(crate) mod rtu;
mod tcp;

#[cfg(feature = "serial")]
mod serial;

pub use rtu::RtuTransport;
pub use tcp::TcpTransport;

#[cfg(feature = "serial")]
pub use serial::{open_serial, open_serial_with_timeout};

use crate::Result;

/// A synchronous client-side transport that carries Modbus PDUs.
///
/// Implement this trait to run the master over a custom link (e.g. a radio
/// modem or an in-process test double).
pub trait ClientTransport {
    /// Sends a request PDU to `unit` and waits for the response PDU.
    ///
    /// The response PDU is written into `response`, and its length is returned.
    /// Implementations must verify framing (CRC / MBAP header) and the unit id.
    fn transact(&mut self, unit: u8, request: &[u8], response: &mut [u8]) -> Result<usize>;

    /// Sends a broadcast PDU (unit id 0) without waiting for a response.
    fn send(&mut self, unit: u8, request: &[u8]) -> Result<()>;
}
