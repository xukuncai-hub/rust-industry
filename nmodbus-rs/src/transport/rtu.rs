//! Modbus RTU transport over any `Read + Write` byte stream (serial port,
//! Unix socket pair, RFC 2217 bridge, ...).

use std::io::{Read, Write};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::protocol::{crc16, function, MAX_PDU_LEN, MAX_RTU_ADU_LEN};
use crate::transport::ClientTransport;

/// Splits a Modbus RTU frame into its PDU, validating the CRC.
pub(crate) fn rtu_pdu(frame: &[u8]) -> Result<&[u8]> {
    if frame.len() < 4 || frame.len() > MAX_RTU_ADU_LEN {
        return Err(Error::InvalidResponse(format!(
            "RTU frame length {} outside 4..={MAX_RTU_ADU_LEN}",
            frame.len()
        )));
    }
    let expected = crc16(&frame[..frame.len() - 2]);
    let actual = u16::from_le_bytes([frame[frame.len() - 2], frame[frame.len() - 1]]);
    if actual != expected {
        return Err(Error::BadCrc { actual, expected });
    }
    Ok(&frame[1..frame.len() - 2])
}

/// Builds `unit | PDU | CRC` into `out`, returning the frame length.
pub(crate) fn build_rtu_adu(unit: u8, pdu: &[u8], out: &mut [u8]) -> Result<usize> {
    if pdu.is_empty() || pdu.len() > MAX_PDU_LEN {
        return Err(Error::InvalidArgument(format!(
            "PDU length {} outside 1..={MAX_PDU_LEN}",
            pdu.len()
        )));
    }
    let len = 1 + pdu.len() + 2;
    if out.len() < len {
        return Err(Error::InvalidArgument(
            "output buffer smaller than the RTU frame".into(),
        ));
    }
    out[0] = unit;
    out[1..1 + pdu.len()].copy_from_slice(pdu);
    let crc = crc16(&out[..1 + pdu.len()]);
    out[len - 2..len].copy_from_slice(&crc.to_le_bytes());
    Ok(len)
}

/// Silent interval required before a new RTU frame starts.
///
/// Uses 3.5 character times (11 bits per character) with the 1.75 ms floor
/// mandated for baud rates above 19200.
pub(crate) fn rtu_inter_frame_delay(baud: u32) -> Duration {
    if baud == 0 {
        return Duration::from_millis(2);
    }
    let seconds = 3.5 * 11.0 / f64::from(baud);
    Duration::from_secs_f64(seconds.max(0.001_750))
}

/// A Modbus RTU client transport.
///
/// `S` is usually a serial port. Any full-duplex `Read + Write` works, which
/// makes it possible to test RTU framing over a socket pair.
///
/// The stream must have a read timeout configured, otherwise a lost response
/// blocks forever.
pub struct RtuTransport<S> {
    stream: S,
    inter_frame_delay: Duration,
}

impl<S> RtuTransport<S> {
    /// Creates a transport, deriving the RTU silent interval from `baud`.
    pub fn new(stream: S, baud: u32) -> Self {
        Self {
            stream,
            inter_frame_delay: rtu_inter_frame_delay(baud),
        }
    }

    /// Creates a transport with an explicit inter-frame delay.
    pub fn with_inter_frame_delay(stream: S, delay: Duration) -> Self {
        Self {
            stream,
            inter_frame_delay: delay,
        }
    }

    /// Returns the underlying stream.
    pub fn stream(&self) -> &S {
        &self.stream
    }

    /// Returns the underlying stream mutably.
    pub fn stream_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    /// Consumes the transport and returns the underlying stream.
    pub fn into_inner(self) -> S {
        self.stream
    }
}

impl<S: Read + Write> RtuTransport<S> {
    fn read_frame(
        &mut self,
        expected_unit: u8,
        expected_fc: u8,
        response: &mut [u8],
    ) -> Result<usize> {
        let mut frame = [0u8; MAX_RTU_ADU_LEN];
        self.stream.read_exact(&mut frame[..2])?;

        let unit = frame[0];
        let fc = frame[1];
        let len;

        if fc & function::EXCEPTION_FLAG != 0 {
            self.stream.read_exact(&mut frame[2..5])?;
            len = 5;
        } else {
            match fc {
                function::READ_COILS
                | function::READ_DISCRETE_INPUTS
                | function::READ_HOLDING_REGISTERS
                | function::READ_INPUT_REGISTERS
                | function::GET_COMM_EVENT_LOG
                | function::REPORT_SLAVE_ID
                | function::READ_WRITE_MULTIPLE_REGISTERS
                | function::WRITE_FILE_RECORD => {
                    self.stream.read_exact(&mut frame[2..3])?;
                    let byte_count = frame[2] as usize;
                    if byte_count > MAX_PDU_LEN - 2 {
                        return Err(Error::InvalidResponse(format!(
                            "byte count {byte_count} exceeds the PDU limit"
                        )));
                    }
                    self.stream.read_exact(&mut frame[3..3 + byte_count + 2])?;
                    len = 3 + byte_count + 2;
                }
                function::READ_EXCEPTION_STATUS => {
                    self.stream.read_exact(&mut frame[2..5])?;
                    len = 5;
                }
                function::WRITE_SINGLE_COIL
                | function::WRITE_SINGLE_REGISTER
                | function::DIAGNOSTICS
                | function::GET_COMM_EVENT_COUNTER
                | function::WRITE_MULTIPLE_COILS
                | function::WRITE_MULTIPLE_REGISTERS => {
                    self.stream.read_exact(&mut frame[2..8])?;
                    len = 8;
                }
                function::MASK_WRITE_REGISTER => {
                    self.stream.read_exact(&mut frame[2..10])?;
                    len = 10;
                }
                function::READ_FIFO_QUEUE => {
                    self.stream.read_exact(&mut frame[2..4])?;
                    let byte_count = usize::from(u16::from_be_bytes([frame[2], frame[3]]));
                    if byte_count > MAX_PDU_LEN - 3 {
                        return Err(Error::InvalidResponse(format!(
                            "FIFO byte count {byte_count} exceeds the PDU limit"
                        )));
                    }
                    self.stream.read_exact(&mut frame[4..4 + byte_count + 2])?;
                    len = 4 + byte_count + 2;
                }
                function::ENCAPSULATED_INTERFACE => {
                    self.stream.read_exact(&mut frame[2..8])?;
                    let objects = frame[7] as usize;
                    if objects > 128 {
                        return Err(Error::InvalidResponse(format!(
                            "device identification object count {objects} exceeds 128"
                        )));
                    }
                    let mut pos = 8;
                    for _ in 0..objects {
                        if pos + 2 > MAX_RTU_ADU_LEN {
                            return Err(Error::InvalidResponse(
                                "device identification frame overflow".into(),
                            ));
                        }
                        self.stream.read_exact(&mut frame[pos..pos + 2])?;
                        let object_len = frame[pos + 1] as usize;
                        pos += 2;
                        if pos + object_len > MAX_RTU_ADU_LEN {
                            return Err(Error::InvalidResponse(
                                "device identification object overflow".into(),
                            ));
                        }
                        self.stream.read_exact(&mut frame[pos..pos + object_len])?;
                        pos += object_len;
                    }
                    if pos + 2 > MAX_RTU_ADU_LEN {
                        return Err(Error::InvalidResponse(
                            "device identification frame overflow".into(),
                        ));
                    }
                    self.stream.read_exact(&mut frame[pos..pos + 2])?;
                    len = pos + 2;
                }
                other => {
                    return Err(Error::Unsupported(format!(
                        "RTU response function code 0x{other:02X}"
                    )))
                }
            }
        }

        let pdu = rtu_pdu(&frame[..len])?;
        if unit != expected_unit {
            return Err(Error::InvalidResponse(format!(
                "unit id mismatch (expected {expected_unit}, got {unit})"
            )));
        }
        if pdu[0] != expected_fc && pdu[0] != expected_fc | function::EXCEPTION_FLAG {
            return Err(Error::InvalidResponse(format!(
                "function code 0x{:02X} does not match request 0x{expected_fc:02X}",
                pdu[0]
            )));
        }
        if response.len() < pdu.len() {
            return Err(Error::InvalidArgument(
                "response buffer smaller than the incoming PDU".into(),
            ));
        }
        response[..pdu.len()].copy_from_slice(pdu);
        Ok(pdu.len())
    }
}

impl<S: Read + Write> ClientTransport for RtuTransport<S> {
    fn transact(&mut self, unit: u8, request: &[u8], response: &mut [u8]) -> Result<usize> {
        if unit == 0 {
            return Err(Error::InvalidArgument(
                "unicast transactions require a non-zero unit id".into(),
            ));
        }
        std::thread::sleep(self.inter_frame_delay);
        let mut frame = [0u8; MAX_RTU_ADU_LEN];
        let len = build_rtu_adu(unit, request, &mut frame)?;
        self.stream.write_all(&frame[..len])?;
        self.stream.flush()?;
        self.read_frame(unit, request[0], response)
    }

    fn send(&mut self, unit: u8, request: &[u8]) -> Result<()> {
        std::thread::sleep(self.inter_frame_delay);
        let mut frame = [0u8; MAX_RTU_ADU_LEN];
        let len = build_rtu_adu(unit, request, &mut frame)?;
        self.stream.write_all(&frame[..len])?;
        self.stream.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adu_matches_known_frame() {
        let pdu = [0x03, 0x00, 0x00, 0x00, 0x0A];
        let mut frame = [0u8; 8];
        let len = build_rtu_adu(1, &pdu, &mut frame).unwrap();
        assert_eq!(len, 8);
        assert_eq!(frame, [0x01, 0x03, 0x00, 0x00, 0x00, 0x0A, 0xC5, 0xCD]);
        assert_eq!(rtu_pdu(&frame[..len]).unwrap(), &pdu);
    }

    #[test]
    fn crc_corruption_is_detected() {
        let mut frame = [0x01u8, 0x03, 0x00, 0x00, 0x00, 0x0A, 0xC5, 0xCD];
        frame[2] ^= 0xFF;
        assert!(matches!(rtu_pdu(&frame), Err(Error::BadCrc { .. })));
    }

    #[test]
    fn inter_frame_delay_limits() {
        assert_eq!(rtu_inter_frame_delay(115_200), Duration::from_micros(1_750));
        let at_9600 = rtu_inter_frame_delay(9_600);
        assert!(at_9600 > Duration::from_millis(4));
    }
}
