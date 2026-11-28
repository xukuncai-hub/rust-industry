//! Modbus RTU slave server over a generic `Read + Write` byte stream.

use std::io::{Read, Write};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::protocol::{MAX_PDU_LEN, MAX_RTU_ADU_LEN};
use crate::server::Slave;
use crate::transport::rtu::{build_rtu_adu, rtu_inter_frame_delay, rtu_pdu};

enum ReadStatus {
    Filled,
    Idle,
    PartialTimeout,
}

/// A Modbus RTU slave server.
///
/// Feed it a serial port (see [`open_serial`](crate::open_serial)) or any
/// full-duplex stream. The stream **must** have a read timeout configured:
/// RTU framing relies on the 3.5-character silent interval to end a frame and
/// to resynchronize after garbage.
pub struct RtuSlaveServer<S> {
    stream: S,
    slaves: Vec<Slave>,
    inter_frame_delay: Duration,
}

#[cfg(feature = "serial")]
impl RtuSlaveServer<serial2::SerialPort> {
    /// Opens a serial port (8N1) and creates an RTU server on it.
    ///
    /// The read timeout is set to four RTU silent intervals, which is used to
    /// delimit frames and resynchronize after noise.
    pub fn open_serial(path: impl AsRef<std::path::Path>, baud: u32) -> Result<Self> {
        Self::open_serial_with_timeout(path, baud, rtu_inter_frame_delay(baud) * 4)
    }

    /// Opens a serial port (8N1) with an explicit read/write timeout.
    pub fn open_serial_with_timeout(
        path: impl AsRef<std::path::Path>,
        baud: u32,
        timeout: Duration,
    ) -> Result<Self> {
        let mut port = serial2::SerialPort::open(path.as_ref(), baud)?;
        port.set_read_timeout(timeout)?;
        port.set_write_timeout(timeout)?;
        Ok(Self::new(port, baud))
    }
}

impl<S> RtuSlaveServer<S> {
    /// Creates a server, deriving the silent interval from `baud`.
    pub fn new(stream: S, baud: u32) -> Self {
        Self {
            stream,
            slaves: Vec::new(),
            inter_frame_delay: rtu_inter_frame_delay(baud),
        }
    }

    /// Creates a server with an explicit silent interval.
    pub fn with_inter_frame_delay(stream: S, delay: Duration) -> Self {
        Self {
            stream,
            slaves: Vec::new(),
            inter_frame_delay: delay,
        }
    }

    /// Adds a slave to the bus.
    pub fn add_slave(&mut self, slave: Slave) -> &mut Self {
        self.slaves.push(slave);
        self
    }

    /// Returns the slaves on this bus.
    pub fn slaves(&self) -> &[Slave] {
        &self.slaves
    }

    /// Returns the slaves mutably.
    pub fn slaves_mut(&mut self) -> &mut [Slave] {
        &mut self.slaves
    }

    /// Returns the underlying stream.
    pub fn stream(&self) -> &S {
        &self.stream
    }

    /// Returns the underlying stream mutably.
    pub fn stream_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    /// Consumes the server and returns the stream.
    pub fn into_inner(self) -> S {
        self.stream
    }
}

impl<S: Read + Write> RtuSlaveServer<S> {
    /// Runs forever, serving requests until the stream fails.
    pub fn run(&mut self) -> Result<()> {
        loop {
            self.run_once()?;
        }
    }

    /// Reads and handles one frame. Returns `false` when the read timed out
    /// without a complete frame (idle bus or discarded garbage).
    pub fn run_once(&mut self) -> Result<bool> {
        let mut frame = [0u8; MAX_RTU_ADU_LEN];
        let Some(len) = self.read_frame(&mut frame)? else {
            return Ok(false);
        };
        self.handle_frame(&frame[..len])?;
        Ok(true)
    }

    fn read_exact_soft(&mut self, buffer: &mut [u8]) -> Result<ReadStatus> {
        let mut filled = 0;
        while filled < buffer.len() {
            match self.stream.read(&mut buffer[filled..]) {
                Ok(0) => return Err(Error::TransportClosed),
                Ok(read) => filled += read,
                Err(error) => {
                    let error = Error::from(error);
                    if error.is_timeout() {
                        return Ok(if filled == 0 {
                            ReadStatus::Idle
                        } else {
                            ReadStatus::PartialTimeout
                        });
                    }
                    return Err(error);
                }
            }
        }
        Ok(ReadStatus::Filled)
    }

    fn read_frame(&mut self, frame: &mut [u8; MAX_RTU_ADU_LEN]) -> Result<Option<usize>> {
        match self.read_exact_soft(&mut frame[..2])? {
            ReadStatus::Filled => {}
            ReadStatus::Idle => return Ok(None),
            ReadStatus::PartialTimeout => {
                self.drain();
                return Ok(None);
            }
        }

        let fc = frame[1];
        let fixed_total = match fc {
            0x01..=0x06 | 0x08 => Some(8),
            0x07 | 0x0B | 0x0C | 0x11 => Some(4),
            0x16 => Some(10),
            0x18 => Some(6),
            0x2B => Some(7),
            0x0F | 0x10 | 0x14 | 0x15 | 0x17 => None,
            _ => {
                return self.read_until_silence(frame);
            }
        };

        let total = match fixed_total {
            Some(total) => {
                if !self.fill_or_drop(&mut frame[2..total])? {
                    return Ok(None);
                }
                total
            }
            None => match fc {
                0x0F | 0x10 => {
                    if !self.fill_or_drop(&mut frame[2..7])? {
                        return Ok(None);
                    }
                    let byte_count = usize::from(frame[6]);
                    let total = 9 + byte_count;
                    if total > MAX_RTU_ADU_LEN {
                        self.drain();
                        return Ok(None);
                    }
                    if !self.fill_or_drop(&mut frame[7..total])? {
                        return Ok(None);
                    }
                    total
                }
                0x14 | 0x15 => {
                    if !self.fill_or_drop(&mut frame[2..3])? {
                        return Ok(None);
                    }
                    let byte_count = usize::from(frame[2]);
                    let total = 5 + byte_count;
                    if total > MAX_RTU_ADU_LEN {
                        self.drain();
                        return Ok(None);
                    }
                    if !self.fill_or_drop(&mut frame[3..total])? {
                        return Ok(None);
                    }
                    total
                }
                0x17 => {
                    if !self.fill_or_drop(&mut frame[2..11])? {
                        return Ok(None);
                    }
                    let byte_count = usize::from(frame[10]);
                    let total = 13 + byte_count;
                    if total > MAX_RTU_ADU_LEN {
                        self.drain();
                        return Ok(None);
                    }
                    if !self.fill_or_drop(&mut frame[11..total])? {
                        return Ok(None);
                    }
                    total
                }
                _ => unreachable!(),
            },
        };

        Ok(Some(total))
    }

    /// Reads the remaining bytes of a frame with no known length, using the
    /// silent interval as the delimiter. Used for custom function codes.
    fn read_until_silence(&mut self, frame: &mut [u8; MAX_RTU_ADU_LEN]) -> Result<Option<usize>> {
        let mut len = 2;
        let mut byte = [0u8; 1];
        while len < MAX_RTU_ADU_LEN {
            match self.read_exact_soft(&mut byte)? {
                ReadStatus::Filled => {
                    frame[len] = byte[0];
                    len += 1;
                }
                ReadStatus::Idle | ReadStatus::PartialTimeout => break,
            }
        }
        if len < 4 {
            return Ok(None);
        }
        Ok(Some(len))
    }

    fn fill_or_drop(&mut self, buffer: &mut [u8]) -> Result<bool> {
        match self.read_exact_soft(buffer)? {
            ReadStatus::Filled => Ok(true),
            ReadStatus::Idle => Ok(false),
            ReadStatus::PartialTimeout => {
                self.drain();
                Ok(false)
            }
        }
    }

    fn drain(&mut self) {
        let mut byte = [0u8; 1];
        for _ in 0..MAX_RTU_ADU_LEN {
            match self.read_exact_soft(&mut byte) {
                Ok(ReadStatus::Filled) => {}
                _ => return,
            }
        }
    }

    fn handle_frame(&mut self, frame: &[u8]) -> Result<()> {
        let pdu = match rtu_pdu(frame) {
            Ok(pdu) => pdu,
            Err(Error::BadCrc { .. }) => {
                self.note_comm_error(frame[0]);
                return Ok(());
            }
            Err(_) => return Ok(()),
        };

        let unit = frame[0];
        let mut response = [0u8; MAX_PDU_LEN];

        if unit == 0 {
            for slave in &mut self.slaves {
                let _ = slave.process_pdu(pdu, true, &mut response);
            }
            return Ok(());
        }

        let Some(slave) = self.slaves.iter_mut().find(|slave| slave.unit_id() == unit) else {
            return Ok(());
        };
        let Some(response_len) = slave.process_pdu(pdu, false, &mut response) else {
            return Ok(());
        };

        std::thread::sleep(self.inter_frame_delay);
        let mut adu = [0u8; MAX_RTU_ADU_LEN];
        let adu_len = build_rtu_adu(unit, &response[..response_len], &mut adu)?;
        self.stream.write_all(&adu[..adu_len])?;
        self.stream.flush()?;
        Ok(())
    }

    fn note_comm_error(&mut self, unit: u8) {
        if let Some(slave) = self.slaves.iter_mut().find(|slave| slave.unit_id() == unit) {
            slave.note_comm_error();
        }
    }
}
