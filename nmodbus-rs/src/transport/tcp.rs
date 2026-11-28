//! Modbus TCP transport (MBAP framing).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::protocol::MAX_PDU_LEN;
use crate::transport::ClientTransport;

const MBAP_HEADER_LEN: usize = 7;
const PROTOCOL_ID: u16 = 0;

/// A Modbus TCP client transport around a [`TcpStream`].
///
/// TCP_NODELAY is enabled by default so small request frames are not delayed by
/// Nagle's algorithm. Set a read timeout before issuing requests, otherwise a
/// missing response blocks forever (mirrors `TcpClient` in NModbus).
pub struct TcpTransport {
    stream: TcpStream,
    transaction_id: u16,
}

impl TcpTransport {
    /// Connects to a Modbus TCP server.
    pub fn connect(address: impl ToSocketAddrs) -> Result<Self> {
        Self::from_stream(TcpStream::connect(address)?)
    }

    /// Wraps an already connected stream.
    pub fn from_stream(stream: TcpStream) -> Result<Self> {
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            transaction_id: 0,
        })
    }

    /// Sets the read timeout applied to every socket read.
    pub fn set_read_timeout(&mut self, timeout: Option<Duration>) -> Result<()> {
        self.stream.set_read_timeout(timeout)?;
        Ok(())
    }

    /// Sets the write timeout applied to every socket write.
    pub fn set_write_timeout(&mut self, timeout: Option<Duration>) -> Result<()> {
        self.stream.set_write_timeout(timeout)?;
        Ok(())
    }

    /// Returns the peer address.
    pub fn peer_addr(&self) -> std::io::Result<SocketAddr> {
        self.stream.peer_addr()
    }

    /// Returns the underlying stream.
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    /// Returns the underlying stream mutably.
    pub fn stream_mut(&mut self) -> &mut TcpStream {
        &mut self.stream
    }

    fn next_transaction_id(&mut self) -> u16 {
        self.transaction_id = self.transaction_id.wrapping_add(1);
        self.transaction_id
    }

    fn write_frame(&mut self, transaction_id: u16, unit: u8, pdu: &[u8]) -> Result<()> {
        let mut frame = [0u8; MBAP_HEADER_LEN + MAX_PDU_LEN];
        frame[0..2].copy_from_slice(&transaction_id.to_be_bytes());
        frame[2..4].copy_from_slice(&PROTOCOL_ID.to_be_bytes());
        frame[4..6].copy_from_slice(&((pdu.len() + 1) as u16).to_be_bytes());
        frame[6] = unit;
        frame[MBAP_HEADER_LEN..MBAP_HEADER_LEN + pdu.len()].copy_from_slice(pdu);
        self.stream
            .write_all(&frame[..MBAP_HEADER_LEN + pdu.len()])?;
        Ok(())
    }
}

impl ClientTransport for TcpTransport {
    fn transact(&mut self, unit: u8, request: &[u8], response: &mut [u8]) -> Result<usize> {
        validate_pdu(request)?;
        if unit == 0 {
            return Err(Error::InvalidArgument(
                "unicast transactions require a non-zero unit id".into(),
            ));
        }
        let transaction_id = self.next_transaction_id();
        self.write_frame(transaction_id, unit, request)?;

        let mut header = [0u8; MBAP_HEADER_LEN];
        self.stream.read_exact(&mut header)?;

        let received_tid = u16::from_be_bytes([header[0], header[1]]);
        let protocol = u16::from_be_bytes([header[2], header[3]]);
        let length = u16::from_be_bytes([header[4], header[5]]) as usize;
        let received_unit = header[6];

        if protocol != PROTOCOL_ID {
            return Err(Error::InvalidResponse(format!(
                "unexpected protocol id {protocol}"
            )));
        }
        if received_tid != transaction_id {
            return Err(Error::InvalidResponse(format!(
                "transaction id mismatch (expected {transaction_id}, got {received_tid})"
            )));
        }
        if received_unit != unit {
            return Err(Error::InvalidResponse(format!(
                "unit id mismatch (expected {unit}, got {received_unit})"
            )));
        }
        if length < 2 || length - 1 > MAX_PDU_LEN {
            return Err(Error::InvalidResponse(format!(
                "invalid MBAP length {length}"
            )));
        }

        let pdu_len = length - 1;
        if response.len() < pdu_len {
            return Err(Error::InvalidArgument(
                "response buffer smaller than the incoming PDU".into(),
            ));
        }
        self.stream.read_exact(&mut response[..pdu_len])?;

        let function = response[0];
        if function != request[0] && function != request[0] | 0x80 {
            return Err(Error::InvalidResponse(format!(
                "function code 0x{function:02X} does not match request 0x{:02X}",
                request[0]
            )));
        }
        Ok(pdu_len)
    }

    fn send(&mut self, unit: u8, request: &[u8]) -> Result<()> {
        validate_pdu(request)?;
        let transaction_id = self.next_transaction_id();
        self.write_frame(transaction_id, unit, request)
    }
}

fn validate_pdu(pdu: &[u8]) -> Result<()> {
    if pdu.is_empty() || pdu.len() > MAX_PDU_LEN {
        return Err(Error::InvalidArgument(format!(
            "PDU length {} outside 1..={MAX_PDU_LEN}",
            pdu.len()
        )));
    }
    Ok(())
}
