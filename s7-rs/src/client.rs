//! S7.Net-style PLC client (`Plc`).

use std::io::Write;
use std::net::TcpStream;
use std::time::Duration;

use crate::address::{DataArea, Item};
use crate::error::{Error, Result};
use crate::protocol;
use crate::types::{decode_value, encode_value, Value, VarType};

/// Transport service access point (TSAP), two bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tsap {
    /// First byte.
    pub first: u8,
    /// Second byte.
    pub second: u8,
}

impl Tsap {
    /// Creates a TSAP from two bytes.
    pub const fn new(first: u8, second: u8) -> Self {
        Self { first, second }
    }
}

/// CPU family, used to pick the default TSAP pair (S7.Net `CpuType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuType {
    /// S7-200.
    S7200,
    /// Siemens Logo 0BA8.
    Logo0Ba8,
    /// S7-200 Smart.
    S7200Smart,
    /// S7-300.
    S7300,
    /// S7-400.
    S7400,
    /// S7-1200.
    S71200,
    /// S7-1500.
    S71500,
}

/// A typed value to write as part of a multi-item request.
#[derive(Debug, Clone, PartialEq)]
pub struct WriteItem {
    /// Target item.
    pub item: Item,
    /// Encoded bytes.
    pub data: Vec<u8>,
}

impl WriteItem {
    /// Encodes a [`Value`] for the item's type.
    pub fn new(item: Item, value: Value) -> Result<Self> {
        let data = if item.var_type.is_bit() {
            let flag = value
                .as_bool()
                .ok_or_else(|| Error::InvalidData("bit items require Value::Bool".into()))?;
            vec![u8::from(flag)]
        } else {
            encode_value(item.var_type, item.count, &value)?
        };
        Ok(Self { item, data })
    }

    /// Uses pre-encoded bytes.
    pub fn raw(item: Item, data: Vec<u8>) -> Result<Self> {
        let expected = item.byte_len();
        if data.len() != expected {
            return Err(Error::InvalidData(format!(
                "item needs {expected} bytes, got {}",
                data.len()
            )));
        }
        Ok(Self { item, data })
    }
}

/// A synchronous Siemens S7 PLC client.
///
/// The API mirrors S7.Net's `Plc`: connect with [`open`](Self::open), then read
/// and write areas by [`DataArea`] / [`Item`] or by address string.
///
/// Timeouts default to 10 seconds.
pub struct Plc {
    ip: String,
    port: u16,
    rack: i16,
    slot: i16,
    local_tsap: Tsap,
    remote_tsap: Tsap,
    stream: Option<TcpStream>,
    pdu_size: u16,
    read_timeout: Duration,
    write_timeout: Duration,
}

impl Plc {
    /// Creates a client with the S7-300/400/1200/1500 default TSAP pair.
    ///
    /// Rack and slot must be in `0..=15`; use rack 0 / slot 1 for S7-1200 and
    /// S7-1500, rack 0 / slot 2 for S7-300 and S7-400.
    pub fn new(ip: impl Into<String>, rack: i16, slot: i16) -> Result<Self> {
        Self::with_port(ip, 102, rack, slot)
    }

    /// Creates a client for a custom TCP port.
    pub fn with_port(ip: impl Into<String>, port: u16, rack: i16, slot: i16) -> Result<Self> {
        validate_rack_slot(rack, slot)?;
        let remote = Tsap::new(0x03, ((rack << 5) | slot) as u8);
        Ok(Self::base(
            ip,
            port,
            rack,
            slot,
            Tsap::new(0x01, 0x00),
            remote,
        ))
    }

    /// Creates a client with the default TSAP pair of the given CPU family.
    pub fn with_cpu(cpu: CpuType, ip: impl Into<String>, rack: i16, slot: i16) -> Result<Self> {
        validate_rack_slot(rack, slot)?;
        let (local, remote) = default_tsap(cpu, rack, slot);
        Ok(Self::base(ip, 102, rack, slot, local, remote))
    }

    /// Creates a client with explicit TSAP addresses.
    pub fn with_tsap(
        ip: impl Into<String>,
        port: u16,
        rack: i16,
        slot: i16,
        local_tsap: Tsap,
        remote_tsap: Tsap,
    ) -> Result<Self> {
        validate_rack_slot(rack, slot)?;
        Ok(Self::base(ip, port, rack, slot, local_tsap, remote_tsap))
    }

    fn base(
        ip: impl Into<String>,
        port: u16,
        rack: i16,
        slot: i16,
        local_tsap: Tsap,
        remote_tsap: Tsap,
    ) -> Self {
        Self {
            ip: ip.into(),
            port,
            rack,
            slot,
            local_tsap,
            remote_tsap,
            stream: None,
            pdu_size: 240,
            read_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(10),
        }
    }

    /// PLC IP address.
    pub fn ip(&self) -> &str {
        &self.ip
    }

    /// TCP port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Configured rack.
    pub fn rack(&self) -> i16 {
        self.rack
    }

    /// Configured slot.
    pub fn slot(&self) -> i16 {
        self.slot
    }

    /// Negotiated S7 PDU size (240 before connecting).
    pub fn max_pdu_size(&self) -> u16 {
        self.pdu_size
    }

    /// Returns whether [`open`](Self::open) succeeded and the socket is kept.
    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    /// Sets the socket read timeout.
    pub fn set_read_timeout(&mut self, timeout: Duration) -> Result<()> {
        self.read_timeout = timeout;
        if let Some(stream) = self.stream.as_mut() {
            stream.set_read_timeout(Some(timeout))?;
        }
        Ok(())
    }

    /// Sets the socket write timeout.
    pub fn set_write_timeout(&mut self, timeout: Duration) -> Result<()> {
        self.write_timeout = timeout;
        if let Some(stream) = self.stream.as_mut() {
            stream.set_write_timeout(Some(timeout))?;
        }
        Ok(())
    }

    /// Connects to the PLC: TCP connect, COTP connection request, S7 setup.
    pub fn open(&mut self) -> Result<()> {
        self.close();
        let stream = TcpStream::connect((self.ip.as_str(), self.port)).map_err(|error| {
            Error::Connection(format!(
                "could not connect to {}:{}: {error}",
                self.ip, self.port
            ))
        })?;
        stream.set_read_timeout(Some(self.read_timeout))?;
        stream.set_write_timeout(Some(self.write_timeout))?;
        let _ = stream.set_nodelay(true);
        self.stream = Some(stream);

        let result = self.handshake();
        if result.is_err() {
            self.close();
        }
        result
    }

    fn handshake(&mut self) -> Result<()> {
        let request = protocol::connection_request(
            (self.local_tsap.first, self.local_tsap.second),
            (self.remote_tsap.first, self.remote_tsap.second),
        );
        {
            let stream = self.stream.as_mut().ok_or(Error::NotConnected)?;
            stream.write_all(&request)?;
            stream.flush()?;
            protocol::read_connection_confirm(stream)?;
        }

        let setup = protocol::setup_request();
        let response = {
            let stream = self.stream.as_mut().ok_or(Error::NotConnected)?;
            protocol::exchange(stream, &setup)?
        };
        self.pdu_size = protocol::parse_setup_response(&response)?;
        Ok(())
    }

    /// Closes the connection.
    pub fn close(&mut self) {
        if let Some(stream) = self.stream.take() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Reads 1..=2000 bytes from an area, splitting large reads to fit the
    /// negotiated PDU size.
    pub fn read_bytes(
        &mut self,
        area: DataArea,
        db: u16,
        start: u32,
        buffer: &mut [u8],
    ) -> Result<()> {
        if matches!(area, DataArea::Timer | DataArea::Counter) {
            return Err(Error::InvalidArgument(
                "use read()/read_item() for timer and counter areas".into(),
            ));
        }
        self.ensure_connected()?;
        let chunk_size = self.read_chunk_size();
        let mut offset = 0usize;
        while offset < buffer.len() {
            let length = chunk_size.min(buffer.len() - offset);
            let item = Item::new(area, db, add_start(start, offset)?, VarType::Byte)
                .with_count(length as u16);
            let value = self.read_item(&item)?;
            match value {
                Value::U8(byte) => buffer[offset] = byte,
                Value::Bytes(bytes) => buffer[offset..offset + length].copy_from_slice(&bytes),
                other => {
                    return Err(Error::InvalidData(format!(
                        "unexpected byte read result: {other:?}"
                    )))
                }
            }
            offset += length;
        }
        Ok(())
    }

    /// Writes bytes to an area, splitting large writes to fit the PDU size.
    pub fn write_bytes(&mut self, area: DataArea, db: u16, start: u32, data: &[u8]) -> Result<()> {
        if matches!(area, DataArea::Timer | DataArea::Counter) {
            return Err(Error::InvalidArgument(
                "use write()/write_item() for timer and counter areas".into(),
            ));
        }
        if data.is_empty() {
            return Ok(());
        }
        self.ensure_connected()?;
        let chunk_size = self.write_chunk_size();
        let mut offset = 0usize;
        while offset < data.len() {
            let length = chunk_size.min(data.len() - offset);
            let item = Item::new(area, db, add_start(start, offset)?, VarType::Byte)
                .with_count(length as u16);
            self.write_raw(&item, data[offset..offset + length].to_vec())?;
            offset += length;
        }
        Ok(())
    }

    /// Reads several items in a single request.
    ///
    /// The request and response must fit the negotiated PDU size; otherwise
    /// [`Error::PduLimit`] is returned (like S7.Net's `AssertPduSizeForRead`).
    pub fn read_items(&mut self, items: &[Item]) -> Result<Vec<Value>> {
        self.ensure_connected()?;
        if items.is_empty() {
            return Err(Error::InvalidArgument(
                "at least one item is required".into(),
            ));
        }
        let request_size = 19 + items.len() * 12;
        if request_size > usize::from(self.pdu_size) {
            return Err(Error::PduLimit(format!(
                "read request needs {request_size} bytes, PDU is {}",
                self.pdu_size
            )));
        }

        let mut expected = Vec::with_capacity(items.len());
        for item in items {
            if item.count == 0 {
                return Err(Error::InvalidArgument("item count must be >= 1".into()));
            }
            expected.push(item.byte_len());
        }
        let response_size = 14
            + expected
                .iter()
                .map(|length| 4 + length + (length & 1))
                .sum::<usize>();
        if response_size > usize::from(self.pdu_size) {
            return Err(Error::PduLimit(format!(
                "read response needs {response_size} bytes, PDU is {}",
                self.pdu_size
            )));
        }

        let request = protocol::build_read_request(items)?;
        let response = {
            let stream = self.stream.as_mut().ok_or(Error::NotConnected)?;
            protocol::exchange(stream, &request)?
        };
        let raw = protocol::parse_read_response(&response, &expected)?;

        raw.iter()
            .enumerate()
            .map(|(index, data)| {
                decode_value(
                    items[index].var_type,
                    items[index].count,
                    items[index].bit,
                    data,
                )
            })
            .collect()
    }

    /// Reads a single item.
    pub fn read_item(&mut self, item: &Item) -> Result<Value> {
        let mut values = self.read_items(std::slice::from_ref(item))?;
        values
            .pop()
            .ok_or_else(|| Error::Protocol("no value returned".into()))
    }

    /// Reads a variable by area and type (S7.Net `Read`).
    pub fn read(
        &mut self,
        area: DataArea,
        db: u16,
        start: u32,
        var_type: VarType,
        count: u16,
    ) -> Result<Value> {
        self.read_item(&Item::new(area, db, start, var_type).with_count(count))
    }

    /// Reads a bit.
    pub fn read_bit(&mut self, area: DataArea, db: u16, start: u32, bit: u8) -> Result<bool> {
        let item = Item::bit(area, db, start, bit)?;
        self.read_item(&item)?
            .as_bool()
            .ok_or_else(|| Error::Protocol("expected a boolean value".into()))
    }

    /// Reads an address string (`DB1.DBW0`, `M10.0`, ...).
    pub fn read_address(&mut self, address: &str) -> Result<Value> {
        self.read_item(&Item::from_address(address)?)
    }

    /// Writes a single item.
    pub fn write_item(&mut self, item: &Item, value: Value) -> Result<()> {
        if item.var_type.is_bit() {
            let flag = value
                .as_bool()
                .ok_or_else(|| Error::InvalidData("bit items require Value::Bool".into()))?;
            return self.write_raw(item, vec![u8::from(flag)]);
        }
        let data = encode_value(item.var_type, item.count, &value)?;
        self.write_raw(item, data)
    }

    /// Writes a variable by area and type (S7.Net `Write`).
    pub fn write(
        &mut self,
        area: DataArea,
        db: u16,
        start: u32,
        var_type: VarType,
        value: Value,
    ) -> Result<()> {
        self.write_item(&Item::new(area, db, start, var_type), value)
    }

    /// Writes a bit.
    pub fn write_bit(
        &mut self,
        area: DataArea,
        db: u16,
        start: u32,
        bit: u8,
        value: bool,
    ) -> Result<()> {
        let item = Item::bit(area, db, start, bit)?;
        self.write_item(&item, Value::Bool(value))
    }

    /// Writes an address string (`DB1.DBW0`, `M10.0`, ...).
    pub fn write_address(&mut self, address: &str, value: Value) -> Result<()> {
        self.write_item(&Item::from_address(address)?, value)
    }

    /// Writes several items in a single request (S7.Net `Write(DataItem[])`).
    pub fn write_items(&mut self, items: &[WriteItem]) -> Result<()> {
        self.ensure_connected()?;
        if items.is_empty() {
            return Err(Error::InvalidArgument(
                "at least one item is required".into(),
            ));
        }
        let pairs: Vec<(Item, Vec<u8>)> = items
            .iter()
            .map(|item| (item.item, item.data.clone()))
            .collect();
        let request = protocol::build_write_request(&pairs)?;
        if request.len() > usize::from(self.pdu_size) {
            return Err(Error::PduLimit(format!(
                "write request needs {} bytes, PDU is {}",
                request.len(),
                self.pdu_size
            )));
        }
        let response = {
            let stream = self.stream.as_mut().ok_or(Error::NotConnected)?;
            protocol::exchange(stream, &request)?
        };
        protocol::parse_write_response(&response, items.len())
    }

    fn write_raw(&mut self, item: &Item, data: Vec<u8>) -> Result<()> {
        self.ensure_connected()?;
        let expected = item.byte_len();
        if item.var_type.is_bit() {
            if item.count != 1 || data.len() != 1 {
                return Err(Error::InvalidArgument(
                    "bit item must have count 1 and one byte".into(),
                ));
            }
        } else if data.len() != expected {
            return Err(Error::InvalidData(format!(
                "item needs {expected} bytes, got {}",
                data.len()
            )));
        }
        let request = protocol::build_write_request(&[(item.to_owned(), data)])?;
        if request.len() > usize::from(self.pdu_size) {
            return Err(Error::PduLimit(format!(
                "write request needs {} bytes, PDU is {}",
                request.len(),
                self.pdu_size
            )));
        }
        let response = {
            let stream = self.stream.as_mut().ok_or(Error::NotConnected)?;
            protocol::exchange(stream, &request)?
        };
        protocol::parse_write_response(&response, 1)
    }

    fn ensure_connected(&self) -> Result<()> {
        if self.stream.is_none() {
            return Err(Error::NotConnected);
        }
        Ok(())
    }

    fn read_chunk_size(&self) -> usize {
        (usize::from(self.pdu_size).saturating_sub(18)).max(1)
    }

    fn write_chunk_size(&self) -> usize {
        (usize::from(self.pdu_size).saturating_sub(35)).max(1)
    }

    /// Reads one unsigned word (S7.Net `Word`).
    pub fn read_u16(&mut self, area: DataArea, db: u16, start: u32) -> Result<u16> {
        self.read(area, db, start, VarType::Word, 1)?
            .as_u16()
            .ok_or_else(|| Error::Protocol("expected a word".into()))
    }

    /// Reads one signed integer.
    pub fn read_i16(&mut self, area: DataArea, db: u16, start: u32) -> Result<i16> {
        self.read(area, db, start, VarType::Int, 1)?
            .as_i16()
            .ok_or_else(|| Error::Protocol("expected an int".into()))
    }

    /// Reads one unsigned double word.
    pub fn read_u32(&mut self, area: DataArea, db: u16, start: u32) -> Result<u32> {
        self.read(area, db, start, VarType::DWord, 1)?
            .as_u32()
            .ok_or_else(|| Error::Protocol("expected a dword".into()))
    }

    /// Reads one signed double integer.
    pub fn read_i32(&mut self, area: DataArea, db: u16, start: u32) -> Result<i32> {
        self.read(area, db, start, VarType::DInt, 1)?
            .as_i32()
            .ok_or_else(|| Error::Protocol("expected a dint".into()))
    }

    /// Reads one 32-bit real.
    pub fn read_f32(&mut self, area: DataArea, db: u16, start: u32) -> Result<f32> {
        self.read(area, db, start, VarType::Real, 1)?
            .as_f32()
            .ok_or_else(|| Error::Protocol("expected a real".into()))
    }

    /// Reads one 64-bit lreal.
    pub fn read_f64(&mut self, area: DataArea, db: u16, start: u32) -> Result<f64> {
        self.read(area, db, start, VarType::LReal, 1)?
            .as_f64()
            .ok_or_else(|| Error::Protocol("expected an lreal".into()))
    }

    /// Writes one unsigned word.
    pub fn write_u16(&mut self, area: DataArea, db: u16, start: u32, value: u16) -> Result<()> {
        self.write(area, db, start, VarType::Word, Value::U16(value))
    }

    /// Writes one signed integer.
    pub fn write_i16(&mut self, area: DataArea, db: u16, start: u32, value: i16) -> Result<()> {
        self.write(area, db, start, VarType::Int, Value::I16(value))
    }

    /// Writes one unsigned double word.
    pub fn write_u32(&mut self, area: DataArea, db: u16, start: u32, value: u32) -> Result<()> {
        self.write(area, db, start, VarType::DWord, Value::U32(value))
    }

    /// Writes one signed double integer.
    pub fn write_i32(&mut self, area: DataArea, db: u16, start: u32, value: i32) -> Result<()> {
        self.write(area, db, start, VarType::DInt, Value::I32(value))
    }

    /// Writes one 32-bit real.
    pub fn write_f32(&mut self, area: DataArea, db: u16, start: u32, value: f32) -> Result<()> {
        self.write(area, db, start, VarType::Real, Value::F32(value))
    }

    /// Writes one 64-bit lreal.
    pub fn write_f64(&mut self, area: DataArea, db: u16, start: u32, value: f64) -> Result<()> {
        self.write(area, db, start, VarType::LReal, Value::F64(value))
    }
}

impl Drop for Plc {
    fn drop(&mut self) {
        self.close();
    }
}

fn validate_rack_slot(rack: i16, slot: i16) -> Result<()> {
    if !(0..=15).contains(&rack) {
        return Err(Error::InvalidArgument("rack must be 0..=15".into()));
    }
    if !(0..=15).contains(&slot) {
        return Err(Error::InvalidArgument("slot must be 0..=15".into()));
    }
    Ok(())
}

fn add_start(start: u32, offset: usize) -> Result<u32> {
    start
        .checked_add(offset as u32)
        .ok_or_else(|| Error::InvalidArgument("start address overflow".into()))
}

fn default_tsap(cpu: CpuType, rack: i16, slot: i16) -> (Tsap, Tsap) {
    match cpu {
        CpuType::S7200 => (Tsap::new(0x10, 0x00), Tsap::new(0x10, 0x01)),
        CpuType::Logo0Ba8 => (Tsap::new(0x01, 0x00), Tsap::new(0x01, 0x02)),
        _ => (
            Tsap::new(0x01, 0x00),
            Tsap::new(0x03, ((rack << 5) | slot) as u8),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_tsap_matches_s7net() {
        let (local, remote) = default_tsap(CpuType::S7300, 0, 2);
        assert_eq!(local, Tsap::new(0x01, 0x00));
        assert_eq!(remote, Tsap::new(0x03, 0x02));

        let (local, remote) = default_tsap(CpuType::S7200, 0, 0);
        assert_eq!(local, Tsap::new(0x10, 0x00));
        assert_eq!(remote, Tsap::new(0x10, 0x01));
    }

    #[test]
    fn rack_slot_validation() {
        assert!(Plc::new("127.0.0.1", 16, 0).is_err());
        assert!(Plc::new("127.0.0.1", 0, -1).is_err());
        assert!(Plc::new("127.0.0.1", 0, 1).is_ok());
    }

    #[test]
    fn write_item_encodes_words() {
        let item = Item::new(DataArea::DataBlock, 1, 0, VarType::Word);
        let write = WriteItem::new(item, Value::U16(0x1234)).unwrap();
        assert_eq!(write.data, vec![0x12, 0x34]);
    }
}
