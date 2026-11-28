//! Serial port helpers built on the optional `serial` feature.

use std::path::Path;
use std::time::Duration;

use serial2::SerialPort;

use crate::error::Result;
use crate::transport::rtu::RtuTransport;

/// Opens a serial port (8N1, no flow control) and wraps it as an RTU transport.
///
/// The read timeout defaults to 500 ms or the time needed for a maximum-size
/// frame at the configured baud rate, whichever is longer.
pub fn open_serial(path: impl AsRef<Path>, baud: u32) -> Result<RtuTransport<SerialPort>> {
    let timeout = if baud == 0 {
        Duration::from_millis(500)
    } else {
        Duration::from_secs_f64((256.0 * 11.0 / f64::from(baud)).max(0.5) + 0.1)
    };
    open_serial_with_timeout(path, baud, timeout)
}

/// Opens a serial port with an explicit read/write timeout.
pub fn open_serial_with_timeout(
    path: impl AsRef<Path>,
    baud: u32,
    timeout: Duration,
) -> Result<RtuTransport<SerialPort>> {
    let mut port = SerialPort::open(path.as_ref(), baud)?;
    port.set_read_timeout(timeout)?;
    port.set_write_timeout(timeout)?;
    Ok(RtuTransport::new(port, baud))
}
