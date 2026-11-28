//! Slave data model.
//!
//! A [`DataStore`] is the memory map behind a slave: coils, discrete inputs,
//! holding registers and input registers, plus optional FIFO, server id,
//! device identification objects and file records.

use std::collections::BTreeMap;

use crate::error::ExceptionCode;

/// Memory map of a Modbus slave.
///
/// Implement this trait to expose real process data (PLC tags, GPIO, a
/// database, ...) through the built-in slaves. All addresses are 0-based.
///
/// Failures are reported as Modbus exception codes; the slave serializes them
/// into an exception response.
pub trait DataStore: Send {
    /// Reads `count` coils starting at `start` into `out[..count]`.
    fn read_coils(&mut self, start: u16, count: u16, out: &mut [bool])
        -> Result<(), ExceptionCode>;

    /// Reads `count` discrete inputs starting at `start` into `out[..count]`.
    fn read_discrete_inputs(
        &mut self,
        start: u16,
        count: u16,
        out: &mut [bool],
    ) -> Result<(), ExceptionCode>;

    /// Reads `count` holding registers starting at `start` into `out[..count]`.
    fn read_holding_registers(
        &mut self,
        start: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<(), ExceptionCode>;

    /// Reads `count` input registers starting at `start` into `out[..count]`.
    fn read_input_registers(
        &mut self,
        start: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<(), ExceptionCode>;

    /// Writes coils starting at `start`.
    fn write_coils(&mut self, start: u16, values: &[bool]) -> Result<(), ExceptionCode>;

    /// Writes holding registers starting at `start`.
    fn write_registers(&mut self, start: u16, values: &[u16]) -> Result<(), ExceptionCode>;

    /// Reads one holding register (used by mask-write and diagnostics).
    fn read_holding_register(&mut self, address: u16) -> Result<u16, ExceptionCode> {
        let mut value = [0u16; 1];
        self.read_holding_registers(address, 1, &mut value)?;
        Ok(value[0])
    }

    /// Writes one holding register.
    fn write_holding_register(&mut self, address: u16, value: u16) -> Result<(), ExceptionCode> {
        self.write_registers(address, &[value])
    }

    /// Returns the FIFO queue contents (function 0x18).
    fn fifo(&self) -> &[u16] {
        &[]
    }

    /// Returns the report-slave-id payload (function 0x11).
    fn server_id(&self) -> &[u8] {
        &[]
    }

    /// Returns a device identification object (function 0x2B / MEI 0x0E).
    fn device_id(&self, object_id: u8) -> Option<&[u8]> {
        let _ = object_id;
        None
    }

    /// Returns the available device identification object ids.
    fn device_id_object_ids(&self) -> Vec<u8> {
        Vec::new()
    }

    /// Returns the device identification conformity level.
    fn device_id_conformity(&self) -> u8 {
        0x01
    }

    /// Stores one file record (function 0x15). `data` holds whole 16-bit words.
    fn write_file_record(
        &mut self,
        file: u16,
        record: u16,
        data: &[u8],
    ) -> Result<(), ExceptionCode> {
        let _ = (file, record, data);
        Err(ExceptionCode::IllegalDataAddress)
    }
}

/// In-memory slave data store (the Rust counterpart of `SlaveDataStore` /
/// `DefaultSlaveDataStore`).
///
/// New stores expose the full 16-bit address space (65536 points per table),
/// like NModbus's lazy `DefaultPointSource`. Use [`MemoryStore::with_sizes`]
/// to model a smaller device.
#[derive(Debug, Clone)]
pub struct MemoryStore {
    coils: Vec<bool>,
    discrete_inputs: Vec<bool>,
    holding_registers: Vec<u16>,
    input_registers: Vec<u16>,
    fifo: Vec<u16>,
    server_id: Vec<u8>,
    device_id: BTreeMap<u8, Vec<u8>>,
    conformity_level: u8,
    file_records: BTreeMap<(u16, u16), Vec<u8>>,
}

impl MemoryStore {
    /// Creates a store with 65536 points in each of the four tables.
    pub fn new() -> Self {
        Self::with_sizes(0x1_0000, 0x1_0000, 0x1_0000, 0x1_0000)
    }

    /// Creates a store with explicit table sizes.
    pub fn with_sizes(
        coils: usize,
        discrete_inputs: usize,
        holding_registers: usize,
        input_registers: usize,
    ) -> Self {
        let mut device_id = BTreeMap::new();
        device_id.insert(0x00, b"nmodbus-rs".to_vec());
        device_id.insert(0x01, b"nmodbus-rs".to_vec());
        device_id.insert(0x02, env!("CARGO_PKG_VERSION").as_bytes().to_vec());

        Self {
            coils: vec![false; coils],
            discrete_inputs: vec![false; discrete_inputs],
            holding_registers: vec![0; holding_registers],
            input_registers: vec![0; input_registers],
            fifo: Vec::new(),
            server_id: b"nmodbus-rs".to_vec(),
            device_id,
            conformity_level: 0x01,
            file_records: BTreeMap::new(),
        }
    }

    /// Coils (read/write, function 0x01/0x05/0x0F).
    pub fn coils(&self) -> &[bool] {
        &self.coils
    }

    /// Coils, mutably.
    pub fn coils_mut(&mut self) -> &mut [bool] {
        &mut self.coils
    }

    /// Discrete inputs (read-only, function 0x02).
    pub fn discrete_inputs(&self) -> &[bool] {
        &self.discrete_inputs
    }

    /// Discrete inputs, mutably.
    pub fn discrete_inputs_mut(&mut self) -> &mut [bool] {
        &mut self.discrete_inputs
    }

    /// Holding registers (read/write, functions 0x03/0x06/0x10/0x16/0x17).
    pub fn holding_registers(&self) -> &[u16] {
        &self.holding_registers
    }

    /// Holding registers, mutably.
    pub fn holding_registers_mut(&mut self) -> &mut [u16] {
        &mut self.holding_registers
    }

    /// Input registers (read-only, function 0x04).
    pub fn input_registers(&self) -> &[u16] {
        &self.input_registers
    }

    /// Input registers, mutably.
    pub fn input_registers_mut(&mut self) -> &mut [u16] {
        &mut self.input_registers
    }

    /// FIFO queue, mutably.
    pub fn fifo_mut(&mut self) -> &mut Vec<u16> {
        &mut self.fifo
    }

    /// Report-slave-id payload, mutably.
    pub fn server_id_mut(&mut self) -> &mut Vec<u8> {
        &mut self.server_id
    }

    /// Device identification objects, mutably.
    pub fn device_id_mut(&mut self) -> &mut BTreeMap<u8, Vec<u8>> {
        &mut self.device_id
    }

    /// Sets one device identification object.
    pub fn set_device_id(&mut self, object_id: u8, value: impl Into<Vec<u8>>) {
        self.device_id.insert(object_id, value.into());
    }

    /// Device identification conformity level, mutably.
    pub fn conformity_level_mut(&mut self) -> &mut u8 {
        &mut self.conformity_level
    }

    /// Stored file records, keyed by `(file, record)`.
    pub fn file_records(&self) -> &BTreeMap<(u16, u16), Vec<u8>> {
        &self.file_records
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

fn checked_range(
    start: u16,
    count: u16,
    len: usize,
) -> Result<std::ops::Range<usize>, ExceptionCode> {
    let start = usize::from(start);
    let count = usize::from(count);
    if count == 0 || start + count > len {
        return Err(ExceptionCode::IllegalDataAddress);
    }
    Ok(start..start + count)
}

impl DataStore for MemoryStore {
    fn read_coils(
        &mut self,
        start: u16,
        count: u16,
        out: &mut [bool],
    ) -> Result<(), ExceptionCode> {
        let range = checked_range(start, count, self.coils.len())?;
        out[..usize::from(count)].copy_from_slice(&self.coils[range]);
        Ok(())
    }

    fn read_discrete_inputs(
        &mut self,
        start: u16,
        count: u16,
        out: &mut [bool],
    ) -> Result<(), ExceptionCode> {
        let range = checked_range(start, count, self.discrete_inputs.len())?;
        out[..usize::from(count)].copy_from_slice(&self.discrete_inputs[range]);
        Ok(())
    }

    fn read_holding_registers(
        &mut self,
        start: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<(), ExceptionCode> {
        let range = checked_range(start, count, self.holding_registers.len())?;
        out[..usize::from(count)].copy_from_slice(&self.holding_registers[range]);
        Ok(())
    }

    fn read_input_registers(
        &mut self,
        start: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<(), ExceptionCode> {
        let range = checked_range(start, count, self.input_registers.len())?;
        out[..usize::from(count)].copy_from_slice(&self.input_registers[range]);
        Ok(())
    }

    fn write_coils(&mut self, start: u16, values: &[bool]) -> Result<(), ExceptionCode> {
        let count = values.len() as u16;
        let range = checked_range(start, count, self.coils.len())?;
        self.coils[range].copy_from_slice(values);
        Ok(())
    }

    fn write_registers(&mut self, start: u16, values: &[u16]) -> Result<(), ExceptionCode> {
        let count = values.len() as u16;
        let range = checked_range(start, count, self.holding_registers.len())?;
        self.holding_registers[range].copy_from_slice(values);
        Ok(())
    }

    fn fifo(&self) -> &[u16] {
        &self.fifo
    }

    fn server_id(&self) -> &[u8] {
        &self.server_id
    }

    fn device_id(&self, object_id: u8) -> Option<&[u8]> {
        self.device_id.get(&object_id).map(Vec::as_slice)
    }

    fn device_id_object_ids(&self) -> Vec<u8> {
        self.device_id.keys().copied().collect()
    }

    fn device_id_conformity(&self) -> u8 {
        self.conformity_level
    }

    fn write_file_record(
        &mut self,
        file: u16,
        record: u16,
        data: &[u8],
    ) -> Result<(), ExceptionCode> {
        self.file_records.insert((file, record), data.to_vec());
        Ok(())
    }
}
