//! Minimal in-process S7 server for integration tests and demos.
//!
//! It speaks enough ISO-on-TCP/COTP/S7 to serve DB, input, output, marker,
//! timer and counter areas, including multi-variable read/write requests. It
//! is not hardened for production use.

use std::collections::HashMap;
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::address::DataArea;
use crate::error::{Error, Result, RwErrorCode};
use crate::protocol;

struct Memory {
    dbs: HashMap<u16, Vec<u8>>,
    inputs: Vec<u8>,
    outputs: Vec<u8>,
    markers: Vec<u8>,
    timers: Vec<u16>,
    counters: Vec<u16>,
    pdu_size: u16,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            dbs: HashMap::new(),
            inputs: vec![0; 512],
            outputs: vec![0; 512],
            markers: vec![0; 1024],
            timers: vec![0; 512],
            counters: vec![0; 512],
            pdu_size: 960,
        }
    }
}

/// Handle for preloading and inspecting simulator memory from another thread.
#[derive(Clone)]
pub struct MemoryHandle {
    memory: Arc<Mutex<Memory>>,
}

impl MemoryHandle {
    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Replaces a data block (creating it if needed).
    pub fn set_db(&self, db: u16, data: Vec<u8>) {
        self.lock().dbs.insert(db, data);
    }

    /// Copies a DB out.
    pub fn db(&self, db: u16) -> Option<Vec<u8>> {
        self.lock().dbs.get(&db).cloned()
    }

    /// Writes bytes into a DB, returning `false` if the range is invalid.
    pub fn write_db(&self, db: u16, start: usize, data: &[u8]) -> bool {
        let mut memory = self.lock();
        let Some(block) = memory.dbs.get_mut(&db) else {
            return false;
        };
        if start + data.len() > block.len() {
            return false;
        }
        block[start..start + data.len()].copy_from_slice(data);
        true
    }

    /// Replaces the process-input image.
    pub fn set_inputs(&self, data: Vec<u8>) {
        self.lock().inputs = data;
    }

    /// Copies the process-input image out.
    pub fn inputs(&self) -> Vec<u8> {
        self.lock().inputs.clone()
    }

    /// Replaces the process-output image.
    pub fn set_outputs(&self, data: Vec<u8>) {
        self.lock().outputs = data;
    }

    /// Copies the process-output image out.
    pub fn outputs(&self) -> Vec<u8> {
        self.lock().outputs.clone()
    }

    /// Replaces the marker (M) area.
    pub fn set_markers(&self, data: Vec<u8>) {
        self.lock().markers = data;
    }

    /// Copies the marker (M) area out.
    pub fn markers(&self) -> Vec<u8> {
        self.lock().markers.clone()
    }

    /// Sets one raw timer value (S5TIME encoded word).
    pub fn set_timer(&self, index: u16, value: u16) {
        let mut memory = self.lock();
        if let Some(slot) = memory.timers.get_mut(usize::from(index)) {
            *slot = value;
        }
    }

    /// Reads one raw timer value.
    pub fn timer(&self, index: u16) -> Option<u16> {
        self.lock().timers.get(usize::from(index)).copied()
    }

    /// Sets one counter value.
    pub fn set_counter(&self, index: u16, value: u16) {
        let mut memory = self.lock();
        if let Some(slot) = memory.counters.get_mut(usize::from(index)) {
            *slot = value;
        }
    }

    /// Reads one counter value.
    pub fn counter(&self, index: u16) -> Option<u16> {
        self.lock().counters.get(usize::from(index)).copied()
    }
}

/// Handle to stop an [`S7Server`] accept loop.
#[derive(Clone, Debug)]
pub struct ShutdownHandle {
    flag: Arc<AtomicBool>,
}

impl ShutdownHandle {
    /// Requests shutdown.
    pub fn shutdown(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Returns whether shutdown was requested.
    pub fn is_shutdown(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// A minimal S7 PLC simulator.
pub struct S7Server {
    listener: TcpListener,
    memory: Arc<Mutex<Memory>>,
    shutdown: Arc<AtomicBool>,
}

impl S7Server {
    /// Binds the simulator. Use port 0 for an ephemeral port.
    pub fn bind(address: impl ToSocketAddrs) -> std::io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            memory: Arc::new(Mutex::new(Memory::default())),
            shutdown: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Returns the bound address.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Registers a data block with the given size in bytes.
    pub fn add_db(&mut self, db: u16, size: usize) -> &mut Self {
        self.memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .dbs
            .insert(db, vec![0; size]);
        self
    }

    /// Sets the PDU size advertised during communication setup (default 960).
    pub fn set_pdu_size(&mut self, pdu_size: u16) {
        self.memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pdu_size = pdu_size;
    }

    /// Returns a handle for preloading/inspecting memory.
    pub fn memory_handle(&self) -> MemoryHandle {
        MemoryHandle {
            memory: Arc::clone(&self.memory),
        }
    }

    /// Returns a handle that stops the accept loop.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle {
            flag: Arc::clone(&self.shutdown),
        }
    }

    /// Runs the accept loop until shutdown is requested.
    pub fn serve(self) -> Result<()> {
        while !self.shutdown.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _peer)) => {
                    let memory = Arc::clone(&self.memory);
                    std::thread::spawn(move || {
                        let _ = handle_connection(stream, memory);
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Serves on a background thread.
    pub fn serve_in_background(self) -> std::io::Result<std::thread::JoinHandle<Result<()>>> {
        std::thread::Builder::new()
            .name("s7-simulator".into())
            .spawn(move || self.serve())
    }
}

fn handle_connection(mut stream: TcpStream, memory: Arc<Mutex<Memory>>) -> Result<()> {
    let _ = stream.set_nodelay(true);
    loop {
        let body = match protocol::read_tpkt(&mut stream) {
            Ok(body) => body,
            Err(Error::Connection(_)) | Err(Error::Timeout) => return Ok(()),
            Err(error) => return Err(error),
        };
        if body.len() < 2 {
            continue;
        }
        match body[1] {
            0xE0 => write_connection_confirm(&mut stream)?,
            0xF0 => {
                if body.len() < 3 {
                    return Err(Error::Protocol("short COTP DT".into()));
                }
                let s7 = &body[3..];
                if s7.len() < 10 || s7[0] != 0x32 {
                    return Err(Error::Protocol("invalid S7 job".into()));
                }
                match s7[10] {
                    0xF0 => handle_setup(&mut stream, s7, &memory)?,
                    0x04 => handle_read(&mut stream, s7, &memory)?,
                    0x05 => handle_write(&mut stream, s7, &memory)?,
                    function => {
                        write_ack_error(&mut stream, pdu_reference(s7), 0x81, 0x04, function)?
                    }
                }
            }
            0x80 => return Ok(()),
            _ => return Ok(()),
        }
    }
}

fn write_connection_confirm(stream: &mut TcpStream) -> Result<()> {
    let frame = [
        0x03, 0x00, 0x00, 0x16, // TPKT, 22 bytes total
        0x11, 0xD0, 0x00, 0x01, 0x00, 0x2E, 0x00, // COTP CC
        0xC0, 0x01, 0x0A, 0xC1, 0x02, 0x01, 0x00, 0xC2, 0x02, 0x03, 0x01,
    ];
    stream.write_all(&frame)?;
    stream.flush()?;
    Ok(())
}

fn pdu_reference(s7: &[u8]) -> [u8; 2] {
    [s7[4], s7[5]]
}

fn handle_setup(stream: &mut TcpStream, s7: &[u8], memory: &Arc<Mutex<Memory>>) -> Result<()> {
    let pdu_size = memory
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .pdu_size;
    let mut parameter = Vec::with_capacity(8);
    parameter.extend_from_slice(&[0xF0, 0x00, 0x00, 0x03, 0x00, 0x03]);
    parameter.extend_from_slice(&pdu_size.to_be_bytes());
    let response = protocol::wrap_ack_ok(&parameter, &[], pdu_reference(s7));
    stream.write_all(&response)?;
    stream.flush()?;
    Ok(())
}

fn handle_read(stream: &mut TcpStream, s7: &[u8], memory: &Arc<Mutex<Memory>>) -> Result<()> {
    if s7.len() < 12 || s7[10] != 0x04 {
        return Err(Error::Protocol("invalid read request".into()));
    }
    let count = usize::from(s7[11]);
    let mut parameter = Vec::with_capacity(2);
    parameter.extend_from_slice(&[0x04, count as u8]);
    let mut data = Vec::new();
    let mut position = 12;

    for _ in 0..count {
        if position + 12 > s7.len() {
            return Err(Error::Protocol("read item truncated".into()));
        }
        let spec = &s7[position..position + 12];
        position += 12;
        if spec[0] != 0x12 || spec[1] != 0x0A || spec[2] != 0x10 {
            return Err(Error::Protocol("unsupported read item".into()));
        }
        let transport = spec[3];
        let item_count = u16::from_be_bytes([spec[4], spec[5]]);
        let db = u16::from_be_bytes([spec[6], spec[7]]);
        let area_code = spec[8];
        let address = [spec[9], spec[10], spec[11]];

        let result = read_item(memory, area_code, db, address, transport, item_count);
        match result {
            Ok((bytes, is_bit)) => {
                data.push(0xFF);
                data.push(if is_bit { 0x03 } else { 0x04 });
                let bit_length = if is_bit {
                    1u16
                } else {
                    (bytes.len() * 8) as u16
                };
                data.extend_from_slice(&bit_length.to_be_bytes());
                data.extend_from_slice(&bytes);
                if bytes.len() % 2 == 1 {
                    data.push(0);
                }
            }
            Err(code) => {
                data.extend_from_slice(&[code.as_u8(), 0x00, 0x00, 0x00]);
            }
        }
    }

    let response = protocol::wrap_ack_ok(&parameter, &data, pdu_reference(s7));
    stream.write_all(&response)?;
    stream.flush()?;
    Ok(())
}

fn read_item(
    memory: &Arc<Mutex<Memory>>,
    area_code: u8,
    db: u16,
    address: [u8; 3],
    transport: u8,
    count: u16,
) -> std::result::Result<(Vec<u8>, bool), RwErrorCode> {
    let Some(area) = DataArea::from_code(area_code) else {
        return Err(RwErrorCode::ObjectDoesNotExist);
    };
    let memory = memory.lock().unwrap_or_else(|error| error.into_inner());

    match area {
        DataArea::Timer | DataArea::Counter => {
            let element = u16::from_be_bytes([address[1], address[2]]);
            let start = usize::from(element);
            let count = usize::from(count);
            let values = if area == DataArea::Timer {
                &memory.timers
            } else {
                &memory.counters
            };
            if start + count > values.len() {
                return Err(RwErrorCode::AddressOutOfRange);
            }
            let mut bytes = Vec::with_capacity(count * 2);
            for value in &values[start..start + count] {
                bytes.extend_from_slice(&value.to_be_bytes());
            }
            Ok((bytes, false))
        }
        _ => {
            let bit_address = (u32::from(address[0]) << 16)
                | (u32::from(address[1]) << 8)
                | u32::from(address[2]);
            if transport == 0x01 {
                let byte_address = bit_address as usize / 8;
                let bit = (bit_address % 8) as u8;
                let byte = memory_byte(&memory, area, db, byte_address)?;
                Ok((vec![u8::from(byte & (1 << bit) != 0)], true))
            } else {
                let byte_address = bit_address as usize / 8;
                let length = usize::from(count);
                let bytes = read_memory(&memory, area, db, byte_address, length)?;
                Ok((bytes, false))
            }
        }
    }
}

fn read_memory(
    memory: &Memory,
    area: DataArea,
    db: u16,
    start: usize,
    length: usize,
) -> std::result::Result<Vec<u8>, RwErrorCode> {
    let slice: &[u8] = match area {
        DataArea::DataBlock => memory.dbs.get(&db).ok_or(RwErrorCode::ObjectDoesNotExist)?,
        DataArea::Input => &memory.inputs,
        DataArea::Output => &memory.outputs,
        DataArea::Memory => &memory.markers,
        DataArea::Timer | DataArea::Counter => return Err(RwErrorCode::ObjectDoesNotExist),
    };
    if start + length > slice.len() {
        return Err(RwErrorCode::AddressOutOfRange);
    }
    Ok(slice[start..start + length].to_vec())
}

fn memory_byte(
    memory: &Memory,
    area: DataArea,
    db: u16,
    start: usize,
) -> std::result::Result<u8, RwErrorCode> {
    Ok(read_memory(memory, area, db, start, 1)?[0])
}

fn handle_write(stream: &mut TcpStream, s7: &[u8], memory: &Arc<Mutex<Memory>>) -> Result<()> {
    if s7.len() < 12 || s7[10] != 0x05 {
        return Err(Error::Protocol("invalid write request".into()));
    }
    let count = usize::from(s7[11]);
    let mut parameter = Vec::with_capacity(2);
    parameter.extend_from_slice(&[0x05, count as u8]);
    let mut position = 12;
    let mut data_position = 12 + count * 12;
    let mut results = Vec::with_capacity(count);

    for index in 0..count {
        if position + 12 > s7.len() || data_position + 4 > s7.len() {
            return Err(Error::Protocol("write item truncated".into()));
        }
        let spec = &s7[position..position + 12];
        position += 12;
        let transport = spec[3];
        let item_count = u16::from_be_bytes([spec[4], spec[5]]);
        let db = u16::from_be_bytes([spec[6], spec[7]]);
        let area_code = spec[8];
        let address = [spec[9], spec[10], spec[11]];

        let data_header = &s7[data_position..data_position + 4];
        let bit_length = usize::from(u16::from_be_bytes([data_header[2], data_header[3]]));
        let data_length = (bit_length + 7) / 8;
        data_position += 4;
        if data_position + data_length > s7.len() {
            return Err(Error::Protocol("write data truncated".into()));
        }
        let value = &s7[data_position..data_position + data_length];
        data_position += data_length;
        if data_length % 2 == 1 && index + 1 < count {
            data_position += 1;
        }

        let result = write_item(
            memory,
            area_code,
            db,
            address,
            transport,
            item_count,
            data_header[1],
            value,
        );
        results.push(result.unwrap_or_else(|code| code));
    }

    let data: Vec<u8> = results.iter().map(|code| code.as_u8()).collect();
    let response = protocol::wrap_ack_ok(&parameter, &data, pdu_reference(s7));
    stream.write_all(&response)?;
    stream.flush()?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_item(
    memory: &Arc<Mutex<Memory>>,
    area_code: u8,
    db: u16,
    address: [u8; 3],
    _transport: u8,
    count: u16,
    data_transport: u8,
    value: &[u8],
) -> std::result::Result<RwErrorCode, RwErrorCode> {
    let Some(area) = DataArea::from_code(area_code) else {
        return Err(RwErrorCode::ObjectDoesNotExist);
    };
    let mut memory = memory.lock().unwrap_or_else(|error| error.into_inner());

    match area {
        DataArea::Timer | DataArea::Counter => {
            let element = u16::from_be_bytes([address[1], address[2]]);
            let start = usize::from(element);
            let count = usize::from(count);
            if value.len() < count * 2 {
                return Err(RwErrorCode::DataTypeInconsistent);
            }
            let values = if area == DataArea::Timer {
                &mut memory.timers
            } else {
                &mut memory.counters
            };
            if start + count > values.len() {
                return Err(RwErrorCode::AddressOutOfRange);
            }
            for index in 0..count {
                values[start + index] =
                    u16::from_be_bytes([value[index * 2], value[index * 2 + 1]]);
            }
            Ok(RwErrorCode::Success)
        }
        _ => {
            let bit_address = (u32::from(address[0]) << 16)
                | (u32::from(address[1]) << 8)
                | u32::from(address[2]);
            if data_transport == 0x03 {
                let byte_address = bit_address as usize / 8;
                let bit = (bit_address % 8) as u8;
                let flag = value.first().copied().unwrap_or(0) != 0;
                let slice = write_slice(&mut memory, area, db)?;
                if byte_address >= slice.len() {
                    return Err(RwErrorCode::AddressOutOfRange);
                }
                if flag {
                    slice[byte_address] |= 1 << bit;
                } else {
                    slice[byte_address] &= !(1 << bit);
                }
            } else {
                let byte_address = bit_address as usize / 8;
                let slice = write_slice(&mut memory, area, db)?;
                if byte_address + value.len() > slice.len() {
                    return Err(RwErrorCode::AddressOutOfRange);
                }
                slice[byte_address..byte_address + value.len()].copy_from_slice(value);
            }
            Ok(RwErrorCode::Success)
        }
    }
}

fn write_slice(
    memory: &mut Memory,
    area: DataArea,
    db: u16,
) -> std::result::Result<&mut [u8], RwErrorCode> {
    match area {
        DataArea::DataBlock => memory
            .dbs
            .get_mut(&db)
            .map(Vec::as_mut_slice)
            .ok_or(RwErrorCode::ObjectDoesNotExist),
        DataArea::Input => Ok(&mut memory.inputs),
        DataArea::Output => Ok(&mut memory.outputs),
        DataArea::Memory => Ok(&mut memory.markers),
        DataArea::Timer | DataArea::Counter => Err(RwErrorCode::ObjectDoesNotExist),
    }
}

fn write_ack_error(
    stream: &mut TcpStream,
    reference: [u8; 2],
    error_class: u8,
    error_code: u8,
    _function: u8,
) -> Result<()> {
    let mut s7 = Vec::with_capacity(12);
    s7.extend_from_slice(&[0x32, 0x03, 0x00, 0x00]);
    s7.extend_from_slice(&reference);
    s7.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, error_class, error_code]);
    let frame = protocol::wrap_cotp_dt(&s7);
    stream.write_all(&frame)?;
    stream.flush()?;
    Ok(())
}
