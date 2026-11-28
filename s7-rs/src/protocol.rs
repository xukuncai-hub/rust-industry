//! ISO-on-TCP (TPKT/COTP) and S7 PDU framing.

use std::io::{Read, Write};
use std::net::TcpStream;

use crate::address::{DataArea, Item};
use crate::error::{Error, Result, RwErrorCode};

/// Crate-internal maximum frame size accepted from the network.
const MAX_TPKT: usize = 8192;

/// Builds the COTP connection request (22 bytes).
pub(crate) fn connection_request(local: (u8, u8), remote: (u8, u8)) -> Vec<u8> {
    vec![
        3, 0, 0, 22, // TPKT
        17, 0xE0, // COTP length, connection request
        0, 0, // destination reference
        0, 0x2E, // source reference
        0,    // class/options
        0xC1, 2, local.0, local.1, // src TSAP
        0xC2, 2, remote.0, remote.1, // dst TSAP
        0xC0, 1, 10, // TPDU size 1024
    ]
}

/// Builds the S7 communication setup request (25 bytes, Job).
pub(crate) fn setup_request() -> Vec<u8> {
    let mut parameter = Vec::with_capacity(8);
    parameter.extend_from_slice(&[0xF0, 0x00, 0x00, 0x03, 0x00, 0x03, 0x03, 0xC0]);
    wrap_job(&parameter, &[])
}

/// Builds a read-variable Job request for the given items.
pub(crate) fn build_read_request(items: &[Item]) -> Result<Vec<u8>> {
    if items.is_empty() || items.len() > 255 {
        return Err(Error::InvalidArgument(
            "read request needs 1..=255 items".into(),
        ));
    }
    let mut parameter = Vec::with_capacity(2 + items.len() * 12);
    parameter.push(0x04);
    parameter.push(items.len() as u8);
    for item in items {
        append_read_item(&mut parameter, item)?;
    }
    Ok(wrap_job(&parameter, &[]))
}

fn append_read_item(parameter: &mut Vec<u8>, item: &Item) -> Result<()> {
    if item.count == 0 {
        return Err(Error::InvalidArgument("item count must be >= 1".into()));
    }
    parameter.extend_from_slice(&[0x12, 0x0A, 0x10]);
    match item.area {
        DataArea::Timer | DataArea::Counter => {
            parameter.push(item.area.code());
            parameter.extend_from_slice(&item.count.to_be_bytes());
            parameter.extend_from_slice(&item.db.to_be_bytes());
            parameter.push(item.area.code());
            parameter.extend_from_slice(&[0, (item.start >> 8) as u8, item.start as u8]);
        }
        _ => {
            // Like S7.Net, bit reads fetch the containing byte(s) and extract
            // the bit(s) locally: S7 bit-read responses are normalized to 0/1.
            let count = u16::try_from(item.byte_len())
                .map_err(|_| Error::InvalidArgument("item too large".into()))?;
            parameter.push(0x02);
            parameter.extend_from_slice(&count.to_be_bytes());
            parameter.extend_from_slice(&item.db.to_be_bytes());
            parameter.push(item.area.code());
            append_address(parameter, item.start, 0)?;
        }
    }
    Ok(())
}

/// Builds a write-variable Job request for `(item, data)` pairs.
pub(crate) fn build_write_request(items: &[(Item, Vec<u8>)]) -> Result<Vec<u8>> {
    if items.is_empty() || items.len() > 255 {
        return Err(Error::InvalidArgument(
            "write request needs 1..=255 items".into(),
        ));
    }
    let mut parameter = Vec::with_capacity(2 + items.len() * 12);
    let mut data = Vec::new();
    parameter.push(0x05);
    parameter.push(items.len() as u8);

    for (index, (item, value)) in items.iter().enumerate() {
        if item.count == 0 || value.is_empty() {
            return Err(Error::InvalidArgument("write item needs a value".into()));
        }
        if item.area == DataArea::Timer || item.area == DataArea::Counter {
            return Err(Error::InvalidArgument(
                "writing timer/counter areas is not supported".into(),
            ));
        }
        let is_bit = item.var_type.is_bit();
        if is_bit && (value.len() != 1 || item.count != 1) {
            return Err(Error::InvalidArgument(
                "bit items must carry exactly one byte".into(),
            ));
        }

        parameter.extend_from_slice(&[0x12, 0x0A, 0x10]);
        parameter.push(if is_bit { 0x01 } else { 0x02 });
        let count = if is_bit {
            1u16
        } else {
            u16::try_from(value.len())
                .map_err(|_| Error::InvalidArgument("item too large".into()))?
        };
        parameter.extend_from_slice(&count.to_be_bytes());
        parameter.extend_from_slice(&item.db.to_be_bytes());
        parameter.push(item.area.code());
        append_address(&mut parameter, item.start, item.bit)?;

        data.push(0x00);
        data.push(if is_bit { 0x03 } else { 0x04 });
        let bit_length = if is_bit {
            1u16
        } else {
            u16::try_from(value.len() * 8)
                .map_err(|_| Error::InvalidArgument("item too large".into()))?
        };
        data.extend_from_slice(&bit_length.to_be_bytes());
        data.extend_from_slice(value);
        if value.len() % 2 == 1 && index + 1 < items.len() {
            data.push(0);
        }
    }

    Ok(wrap_job(&parameter, &data))
}

fn append_address(buffer: &mut Vec<u8>, start: u32, bit: u8) -> Result<()> {
    let bit_address = start
        .checked_mul(8)
        .and_then(|value| value.checked_add(u32::from(bit)))
        .ok_or_else(|| Error::InvalidArgument("address overflow".into()))?;
    if bit_address > 0xFF_FFFF {
        return Err(Error::InvalidArgument(
            "address exceeds the 24-bit S7 address space".into(),
        ));
    }
    buffer.extend_from_slice(&[
        (bit_address >> 16) as u8,
        (bit_address >> 8) as u8,
        bit_address as u8,
    ]);
    Ok(())
}

/// Wraps an S7 PDU in COTP DT + TPKT (Job/Ack framing).
pub(crate) fn wrap_job(parameter: &[u8], data: &[u8]) -> Vec<u8> {
    wrap_with_header(0x01, parameter, data, false)
}

/// Wraps an S7 Ack_Data PDU (12-byte header with error class/code).
pub(crate) fn wrap_ack_ok(parameter: &[u8], data: &[u8], reference: [u8; 2]) -> Vec<u8> {
    let mut s7 = Vec::with_capacity(16 + parameter.len() + data.len());
    s7.extend_from_slice(&[0x32, 0x03, 0x00, 0x00]);
    s7.extend_from_slice(&reference);
    s7.extend_from_slice(&(parameter.len() as u16).to_be_bytes());
    s7.extend_from_slice(&(data.len() as u16).to_be_bytes());
    s7.extend_from_slice(&[0x00, 0x00]);
    s7.extend_from_slice(parameter);
    s7.extend_from_slice(data);
    wrap_cotp_dt(&s7)
}

fn wrap_with_header(message_type: u8, parameter: &[u8], data: &[u8], ack: bool) -> Vec<u8> {
    let header_len = if ack { 12 } else { 10 };
    let mut s7 = Vec::with_capacity(header_len + parameter.len() + data.len());
    s7.extend_from_slice(&[0x32, message_type, 0x00, 0x00, 0x00, 0x00]);
    s7.extend_from_slice(&(parameter.len() as u16).to_be_bytes());
    s7.extend_from_slice(&(data.len() as u16).to_be_bytes());
    if ack {
        s7.extend_from_slice(&[0x00, 0x00]);
    }
    s7.extend_from_slice(parameter);
    s7.extend_from_slice(data);
    wrap_cotp_dt(&s7)
}

/// Wraps a payload in COTP DT + TPKT.
pub(crate) fn wrap_cotp_dt(payload: &[u8]) -> Vec<u8> {
    let length = 4 + 3 + payload.len();
    let mut frame = Vec::with_capacity(length);
    frame.extend_from_slice(&[0x03, 0x00, (length >> 8) as u8, length as u8]);
    frame.extend_from_slice(&[0x02, 0xF0, 0x80]);
    frame.extend_from_slice(payload);
    frame
}

/// Reads a TPKT and returns the bytes after the 4-byte header.
pub(crate) fn read_tpkt(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header)?;
    if header[0] != 0x03 {
        return Err(Error::Protocol(format!(
            "unexpected TPKT version {}",
            header[0]
        )));
    }
    let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
    if !(4..=MAX_TPKT).contains(&length) {
        return Err(Error::Protocol(format!("invalid TPKT length {length}")));
    }
    let mut body = vec![0u8; length - 4];
    stream.read_exact(&mut body)?;
    Ok(body)
}

/// Reads a full COTP TSDU (reassembling segmented DT PDUs) and returns the
/// S7 payload.
pub(crate) fn read_cotp_tsdu(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut payload = Vec::new();
    loop {
        let body = read_tpkt(stream)?;
        if body.len() < 3 || body[1] != 0xF0 {
            return Err(Error::Protocol(format!(
                "expected COTP DT, got PDU type 0x{:02X}",
                body.get(1).copied().unwrap_or(0)
            )));
        }
        let header_length = usize::from(body[0]);
        if header_length < 2 || body.len() < header_length + 1 {
            return Err(Error::Protocol("invalid COTP header".into()));
        }
        let flags = body[2];
        payload.extend_from_slice(&body[header_length + 1..]);
        if payload.len() > 1_048_576 {
            return Err(Error::Protocol("COTP payload too large".into()));
        }
        if flags & 0x80 != 0 {
            return Ok(payload);
        }
    }
}

/// Reads and validates a COTP connection confirm.
pub(crate) fn read_connection_confirm(stream: &mut TcpStream) -> Result<()> {
    let body = read_tpkt(stream)?;
    if body.len() < 2 || body[1] != 0xD0 {
        return Err(Error::Connection(format!(
            "connection request denied (COTP type 0x{:02X})",
            body.get(1).copied().unwrap_or(0)
        )));
    }
    Ok(())
}

/// Sends a request and reads the response S7 PDU.
pub(crate) fn exchange(stream: &mut TcpStream, request: &[u8]) -> Result<Vec<u8>> {
    stream.write_all(request)?;
    stream.flush()?;
    read_cotp_tsdu(stream)
}

/// Parses the setup communication response and returns the negotiated PDU size.
pub(crate) fn parse_setup_response(s7: &[u8]) -> Result<u16> {
    require_ack(s7, 0xF0)?;
    if s7.len() < 20 {
        return Err(Error::Protocol("setup response too short".into()));
    }
    let pdu_size = u16::from_be_bytes([s7[18], s7[19]]);
    if pdu_size < 32 {
        return Err(Error::Protocol(format!(
            "PLC negotiated an invalid PDU size {pdu_size}"
        )));
    }
    Ok(pdu_size)
}

fn require_ack(s7: &[u8], function: u8) -> Result<()> {
    if s7.len() < 14 {
        return Err(Error::Protocol("S7 response too short".into()));
    }
    if s7[0] != 0x32 {
        return Err(Error::Protocol("missing S7 protocol id".into()));
    }
    if s7[1] != 0x03 {
        return Err(Error::Protocol(format!(
            "expected Ack_Data, got message type 0x{:02X}",
            s7[1]
        )));
    }
    let error_class = s7[10];
    let error_code = s7[11];
    if error_class != 0 || error_code != 0 {
        return Err(Error::S7 {
            error_class,
            error_code,
        });
    }
    if s7[12] != function {
        return Err(Error::Protocol(format!(
            "unexpected function 0x{:02X} in response (expected 0x{function:02X})",
            s7[12]
        )));
    }
    Ok(())
}

/// Parses a read response, returning the raw data of each item.
pub(crate) fn parse_read_response(s7: &[u8], expected: &[usize]) -> Result<Vec<Vec<u8>>> {
    require_ack(s7, 0x04)?;
    if s7.len() < 14 {
        return Err(Error::Protocol("read response too short".into()));
    }
    let count = usize::from(s7[13]);
    if count != expected.len() {
        return Err(Error::Protocol(format!(
            "read response item count {count} != {}",
            expected.len()
        )));
    }

    let mut position = 14;
    let mut values = Vec::with_capacity(expected.len());
    for (index, expected_len) in expected.iter().enumerate() {
        if position + 4 > s7.len() {
            return Err(Error::Protocol("read item header truncated".into()));
        }
        let return_code = RwErrorCode::from_u8(s7[position]);
        if return_code != RwErrorCode::Success {
            return Err(Error::Item {
                index,
                code: return_code,
            });
        }
        // The length field is in bits for most transport sizes and in bytes
        // for octet strings. Like S7.Net, use the requested byte count (the
        // PLC always returns exactly what was asked for) and skip 4-byte item
        // headers plus even padding.
        position += 4;
        if position + *expected_len > s7.len() {
            return Err(Error::Protocol("read item data truncated".into()));
        }
        values.push(s7[position..position + *expected_len].to_vec());
        position += *expected_len;
        if *expected_len % 2 == 1 {
            position += 1;
        }
    }
    Ok(values)
}

/// Parses a write response and validates the per-item return codes.
pub(crate) fn parse_write_response(s7: &[u8], items: usize) -> Result<()> {
    require_ack(s7, 0x05)?;
    if s7.len() < 14 + items {
        return Err(Error::Protocol("write response too short".into()));
    }
    let count = usize::from(s7[13]);
    if count != items {
        return Err(Error::Protocol(format!(
            "write response item count {count} != {items}"
        )));
    }
    for (index, &code) in s7[14..14 + items].iter().enumerate() {
        let code = RwErrorCode::from_u8(code);
        if code != RwErrorCode::Success {
            return Err(Error::Item { index, code });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::Item;
    use crate::types::VarType;

    #[test]
    fn setup_request_is_25_bytes() {
        let request = setup_request();
        assert_eq!(request.len(), 25);
        assert_eq!(&request[..7], &[0x03, 0x00, 0x00, 0x19, 0x02, 0xF0, 0x80]);
        assert_eq!(&request[7..17], &[0x32, 0x01, 0, 0, 0, 0, 0, 8, 0, 0]);
        assert_eq!(
            &request[17..],
            &[0xF0, 0x00, 0x00, 0x03, 0x00, 0x03, 0x03, 0xC0]
        );
    }

    #[test]
    fn read_request_layout() {
        let item = Item::new(DataArea::DataBlock, 1, 0, VarType::Word);
        let request = build_read_request(&[item]).unwrap();
        assert_eq!(request.len(), 31);
        assert_eq!(
            &request[7..17],
            &[0x32, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0E, 0x00, 0x00]
        );
        assert_eq!(
            &request[17..],
            &[0x04, 0x01, 0x12, 0x0A, 0x10, 0x02, 0x00, 0x02, 0x00, 0x01, 0x84, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn read_response_parses_item() {
        let s7 = [
            0x32, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x06, 0x00, 0x00, 0x04, 0x01,
            0xFF, 0x04, 0x00, 0x10, 0x12, 0x34,
        ];
        let values = parse_read_response(&s7, &[2]).unwrap();
        assert_eq!(values, vec![vec![0x12, 0x34]]);
    }

    #[test]
    fn read_response_maps_item_error() {
        let s7 = [
            0x32, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x04, 0x00, 0x00, 0x04, 0x01,
            0x0A, 0x00, 0x00, 0x00,
        ];
        let error = parse_read_response(&s7, &[1]).unwrap_err();
        assert!(matches!(
            error,
            Error::Item {
                code: RwErrorCode::ObjectDoesNotExist,
                ..
            }
        ));
    }

    #[test]
    fn write_response_validation() {
        let good = [
            0x32, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0x00, 0x00, 0x05, 0x01,
            0xFF,
        ];
        parse_write_response(&good, 1).unwrap();

        let mut bad = good;
        bad[14] = 0x05;
        assert!(matches!(
            parse_write_response(&bad, 1),
            Err(Error::Item { .. })
        ));
    }

    #[test]
    fn global_error_is_reported() {
        let s7 = [
            0x32, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x81, 0x04, 0x04, 0x01,
        ];
        assert!(matches!(
            parse_read_response(&s7, &[1]),
            Err(Error::S7 {
                error_class: 0x81,
                error_code: 0x04
            })
        ));
    }

    #[test]
    fn cotp_connection_request_layout() {
        let frame = connection_request((0x01, 0x00), (0x03, 0x01));
        assert_eq!(frame.len(), 22);
        assert_eq!(&frame[..7], &[0x03, 0x00, 0x00, 0x16, 0x11, 0xE0, 0x00]);
        assert_eq!(&frame[15..], &[0xC2, 0x02, 0x03, 0x01, 0xC0, 0x01, 0x0A]);
    }
}
