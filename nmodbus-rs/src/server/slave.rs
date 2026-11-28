//! Modbus slave: request processing over a [`DataStore`].

use crate::error::ExceptionCode;
use crate::protocol::{
    address_fits, function, limits, pack_coils, read_be16, unpack_coils, write_be16,
    DeviceIdCategory, MAX_PDU_LEN,
};
use crate::server::data_store::DataStore;

type StoreResult<T> = std::result::Result<T, ExceptionCode>;

/// Modbus communications counters exposed through diagnostics (FC 0x08) and
/// the communications event log (FC 0x0B / 0x0C).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlaveCounters {
    /// Bus message count (sub-function 0x000B).
    pub bus_message_count: u16,
    /// Bus communication error count (0x000C).
    pub bus_comm_error_count: u16,
    /// Slave exception error count (0x000D).
    pub slave_exception_error_count: u16,
    /// Slave message count (0x000E).
    pub slave_message_count: u16,
    /// Slave no-response count (0x000F).
    pub slave_no_response_count: u16,
    /// Slave NAK count (0x0010).
    pub slave_nak_count: u16,
    /// Slave busy count (0x0011).
    pub slave_busy_count: u16,
    /// Bus character overrun count (0x0012).
    pub bus_char_overrun_count: u16,
    /// Communications event count.
    pub event_count: u16,
    /// Diagnostic register (0x0002).
    pub diagnostic_register: u16,
}

/// Handles function codes that the slave does not implement natively.
pub trait CustomPduHandler: Send {
    /// Processes `request`, writes the response PDU into `response` and
    /// returns its length. Return an [`ExceptionCode`] to produce a Modbus
    /// exception response.
    fn handle(&mut self, request: &[u8], response: &mut [u8]) -> StoreResult<usize>;
}

/// A Modbus slave (server-side unit).
///
/// The slave owns a data store and the diagnostic counters; transport/servers
/// (TCP, RTU) feed it request PDUs and send back the returned response.
pub struct Slave {
    unit_id: u8,
    store: Box<dyn DataStore>,
    counters: SlaveCounters,
    custom: Option<Box<dyn CustomPduHandler>>,
    listen_only: bool,
}

enum Dispatch {
    Response(usize),
    Silent,
}

impl Slave {
    /// Creates a slave with a concrete data store.
    pub fn new(unit_id: u8, store: impl DataStore + 'static) -> Self {
        Self::with_store(unit_id, Box::new(store))
    }

    /// Creates a slave with a boxed data store.
    pub fn with_store(unit_id: u8, store: Box<dyn DataStore>) -> Self {
        Self {
            unit_id,
            store,
            counters: SlaveCounters::default(),
            custom: None,
            listen_only: false,
        }
    }

    /// Unit (slave) id.
    pub fn unit_id(&self) -> u8 {
        self.unit_id
    }

    /// Returns the data store.
    pub fn store(&self) -> &dyn DataStore {
        &*self.store
    }

    /// Returns the data store mutably.
    pub fn store_mut(&mut self) -> &mut dyn DataStore {
        &mut *self.store
    }

    /// Returns the diagnostic counters.
    pub fn counters(&self) -> SlaveCounters {
        self.counters
    }

    /// Resets all diagnostic counters.
    pub fn reset_counters(&mut self) {
        self.counters = SlaveCounters::default();
    }

    /// Registers a handler for unsupported function codes.
    pub fn set_custom_handler(&mut self, handler: impl CustomPduHandler + 'static) {
        self.custom = Some(Box::new(handler));
    }

    /// Returns whether the slave is in listen-only mode.
    pub fn is_listen_only(&self) -> bool {
        self.listen_only
    }

    /// Sets listen-only mode (function 0x08 / sub-function 0x0004).
    pub fn set_listen_only(&mut self, listen_only: bool) {
        self.listen_only = listen_only;
    }

    /// Records a framing error detected before the PDU was decoded.
    pub fn note_comm_error(&mut self) {
        self.counters.bus_comm_error_count = self.counters.bus_comm_error_count.saturating_add(1);
    }

    /// Processes one PDU and returns the response PDU.
    ///
    /// Convenience wrapper that allocates; use [`Self::process_pdu`] in hot
    /// paths. Returns an empty vector when the slave stays silent (broadcast,
    /// listen-only mode or force-listen-only).
    pub fn apply_request(&mut self, request: &[u8]) -> Vec<u8> {
        let mut response = vec![0u8; MAX_PDU_LEN];
        match self.process_pdu(request, false, &mut response) {
            Some(len) => {
                response.truncate(len);
                response
            }
            None => Vec::new(),
        }
    }

    /// Processes one request PDU.
    ///
    /// `response` must hold at least [`MAX_PDU_LEN`] bytes. Returns the response
    /// length, or `None` when no response may be
    /// sent (broadcast, listen-only).
    pub fn process_pdu(
        &mut self,
        request: &[u8],
        broadcast: bool,
        response: &mut [u8],
    ) -> Option<usize> {
        if response.len() < MAX_PDU_LEN {
            return None;
        }
        if request.is_empty() || request.len() > MAX_PDU_LEN {
            self.note_comm_error();
            return None;
        }
        let fc = request[0];

        let restart =
            fc == function::DIAGNOSTICS && request.len() == 5 && read_be16(request, 1) == 0x0001;
        if self.listen_only && !restart {
            return None;
        }

        self.counters.bus_message_count = self.counters.bus_message_count.saturating_add(1);

        if broadcast {
            let writable = matches!(
                fc,
                function::WRITE_SINGLE_COIL
                    | function::WRITE_SINGLE_REGISTER
                    | function::DIAGNOSTICS
                    | function::WRITE_MULTIPLE_COILS
                    | function::WRITE_MULTIPLE_REGISTERS
                    | function::WRITE_FILE_RECORD
                    | function::MASK_WRITE_REGISTER
            );
            if writable {
                let _ = self.dispatch(request, response);
            }
            return None;
        }

        self.counters.slave_message_count = self.counters.slave_message_count.saturating_add(1);

        match self.dispatch(request, response) {
            Ok(Dispatch::Response(len)) => {
                self.counters.event_count = self.counters.event_count.saturating_add(1);
                Some(len)
            }
            Ok(Dispatch::Silent) => None,
            Err(code) => {
                self.counters.slave_exception_error_count =
                    self.counters.slave_exception_error_count.saturating_add(1);
                response[0] = fc | function::EXCEPTION_FLAG;
                response[1] = code.as_u8();
                Some(2)
            }
        }
    }

    fn dispatch(&mut self, request: &[u8], response: &mut [u8]) -> StoreResult<Dispatch> {
        match request[0] {
            function::READ_COILS | function::READ_DISCRETE_INPUTS => {
                self.read_bits(request[0], request, response)
            }
            function::READ_HOLDING_REGISTERS | function::READ_INPUT_REGISTERS => {
                self.read_registers(request[0], request, response)
            }
            function::WRITE_SINGLE_COIL => self.write_single_coil(request, response),
            function::WRITE_SINGLE_REGISTER => self.write_single_register(request, response),
            function::READ_EXCEPTION_STATUS => {
                ensure_len(request, 1)?;
                response[0] = function::READ_EXCEPTION_STATUS;
                response[1] = 0;
                Ok(Dispatch::Response(2))
            }
            function::DIAGNOSTICS => self.diagnostics(request, response),
            function::GET_COMM_EVENT_COUNTER => {
                ensure_len(request, 1)?;
                response[0] = function::GET_COMM_EVENT_COUNTER;
                write_be16(response, 1, 0x0000);
                write_be16(response, 3, self.counters.event_count);
                Ok(Dispatch::Response(5))
            }
            function::GET_COMM_EVENT_LOG => {
                ensure_len(request, 1)?;
                response[0] = function::GET_COMM_EVENT_LOG;
                response[1] = 6;
                write_be16(response, 2, 0x0000);
                write_be16(response, 4, self.counters.event_count);
                write_be16(response, 6, self.counters.slave_message_count);
                Ok(Dispatch::Response(8))
            }
            function::WRITE_MULTIPLE_COILS => self.write_multiple_coils(request, response),
            function::WRITE_MULTIPLE_REGISTERS => self.write_multiple_registers(request, response),
            function::REPORT_SLAVE_ID => {
                ensure_len(request, 1)?;
                let server_id = self.store.server_id();
                let length = server_id.len().min(251);
                response[0] = function::REPORT_SLAVE_ID;
                response[1] = length as u8;
                response[2..2 + length].copy_from_slice(&server_id[..length]);
                Ok(Dispatch::Response(2 + length))
            }
            function::WRITE_FILE_RECORD => self.write_file_record(request, response),
            function::MASK_WRITE_REGISTER => self.mask_write_register(request, response),
            function::READ_WRITE_MULTIPLE_REGISTERS => {
                self.read_write_multiple_registers(request, response)
            }
            function::READ_FIFO_QUEUE => self.read_fifo_queue(request, response),
            function::ENCAPSULATED_INTERFACE => self.read_device_identification(request, response),
            _ => {
                if let Some(handler) = self.custom.as_mut() {
                    match handler.handle(request, response) {
                        Ok(len) if len <= MAX_PDU_LEN => Ok(Dispatch::Response(len)),
                        Ok(_) => Err(ExceptionCode::SlaveDeviceFailure),
                        Err(code) => Err(code),
                    }
                } else {
                    Err(ExceptionCode::IllegalFunction)
                }
            }
        }
    }

    fn read_bits(&mut self, fc: u8, request: &[u8], response: &mut [u8]) -> StoreResult<Dispatch> {
        ensure_len(request, 5)?;
        let start = read_be16(request, 1);
        let count = read_be16(request, 3);
        if count == 0 || count > limits::MAX_READ_BITS {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if !address_fits(start, count) {
            return Err(ExceptionCode::IllegalDataAddress);
        }

        let mut values = [false; 2000];
        let points = usize::from(count);
        match fc {
            function::READ_COILS => self.store.read_coils(start, count, &mut values[..points])?,
            _ => self
                .store
                .read_discrete_inputs(start, count, &mut values[..points])?,
        }

        let byte_count = (points + 7) / 8;
        response[0] = fc;
        response[1] = byte_count as u8;
        pack_coils(&values[..points], &mut response[2..2 + byte_count]);
        Ok(Dispatch::Response(2 + byte_count))
    }

    fn read_registers(
        &mut self,
        fc: u8,
        request: &[u8],
        response: &mut [u8],
    ) -> StoreResult<Dispatch> {
        ensure_len(request, 5)?;
        let start = read_be16(request, 1);
        let count = read_be16(request, 3);
        if count == 0 || count > limits::MAX_READ_REGISTERS {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if !address_fits(start, count) {
            return Err(ExceptionCode::IllegalDataAddress);
        }

        let mut values = [0u16; 125];
        let points = usize::from(count);
        match fc {
            function::READ_HOLDING_REGISTERS => {
                self.store
                    .read_holding_registers(start, count, &mut values[..points])?
            }
            _ => self
                .store
                .read_input_registers(start, count, &mut values[..points])?,
        }

        response[0] = fc;
        response[1] = (points * 2) as u8;
        for (index, &value) in values[..points].iter().enumerate() {
            write_be16(response, 2 + index * 2, value);
        }
        Ok(Dispatch::Response(2 + points * 2))
    }

    fn write_single_coil(&mut self, request: &[u8], response: &mut [u8]) -> StoreResult<Dispatch> {
        ensure_len(request, 5)?;
        let address = read_be16(request, 1);
        let raw = read_be16(request, 3);
        let value = match raw {
            0xFF00 => true,
            0x0000 => false,
            _ => return Err(ExceptionCode::IllegalDataValue),
        };
        self.store.write_coils(address, &[value])?;
        response[..5].copy_from_slice(request);
        Ok(Dispatch::Response(5))
    }

    fn write_single_register(
        &mut self,
        request: &[u8],
        response: &mut [u8],
    ) -> StoreResult<Dispatch> {
        ensure_len(request, 5)?;
        let address = read_be16(request, 1);
        let value = read_be16(request, 3);
        self.store.write_holding_register(address, value)?;
        response[..5].copy_from_slice(request);
        Ok(Dispatch::Response(5))
    }

    fn write_multiple_coils(
        &mut self,
        request: &[u8],
        response: &mut [u8],
    ) -> StoreResult<Dispatch> {
        if request.len() < 6 {
            return Err(ExceptionCode::IllegalDataValue);
        }
        let start = read_be16(request, 1);
        let count = read_be16(request, 3);
        let byte_count = usize::from(request[5]);
        if count == 0 || count > limits::MAX_WRITE_BITS {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if byte_count != (usize::from(count) + 7) / 8 || request.len() != 6 + byte_count {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if !address_fits(start, count) {
            return Err(ExceptionCode::IllegalDataAddress);
        }

        let mut values = [false; 1968];
        let points = usize::from(count);
        unpack_coils(&request[6..], points, &mut values[..points]);
        self.store.write_coils(start, &values[..points])?;

        response[0] = function::WRITE_MULTIPLE_COILS;
        write_be16(response, 1, start);
        write_be16(response, 3, count);
        Ok(Dispatch::Response(5))
    }

    fn write_multiple_registers(
        &mut self,
        request: &[u8],
        response: &mut [u8],
    ) -> StoreResult<Dispatch> {
        if request.len() < 6 {
            return Err(ExceptionCode::IllegalDataValue);
        }
        let start = read_be16(request, 1);
        let count = read_be16(request, 3);
        let byte_count = usize::from(request[5]);
        if count == 0 || count > limits::MAX_WRITE_REGISTERS {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if byte_count != usize::from(count) * 2 || request.len() != 6 + byte_count {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if !address_fits(start, count) {
            return Err(ExceptionCode::IllegalDataAddress);
        }

        let mut values = [0u16; 123];
        let points = usize::from(count);
        for (index, slot) in values[..points].iter_mut().enumerate() {
            *slot = read_be16(request, 6 + index * 2);
        }
        self.store.write_registers(start, &values[..points])?;

        response[0] = function::WRITE_MULTIPLE_REGISTERS;
        write_be16(response, 1, start);
        write_be16(response, 3, count);
        Ok(Dispatch::Response(5))
    }

    fn read_write_multiple_registers(
        &mut self,
        request: &[u8],
        response: &mut [u8],
    ) -> StoreResult<Dispatch> {
        if request.len() < 10 {
            return Err(ExceptionCode::IllegalDataValue);
        }
        let read_start = read_be16(request, 1);
        let read_count = read_be16(request, 3);
        let write_start = read_be16(request, 5);
        let write_count = read_be16(request, 7);
        let byte_count = usize::from(request[9]);

        if read_count == 0 || read_count > limits::MAX_RW_READ_REGISTERS {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if write_count == 0 || write_count > limits::MAX_RW_WRITE_REGISTERS {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if byte_count != usize::from(write_count) * 2 || request.len() != 10 + byte_count {
            return Err(ExceptionCode::IllegalDataValue);
        }
        if !address_fits(read_start, read_count) || !address_fits(write_start, write_count) {
            return Err(ExceptionCode::IllegalDataAddress);
        }

        let mut write_values = [0u16; 121];
        let write_points = usize::from(write_count);
        for (index, slot) in write_values[..write_points].iter_mut().enumerate() {
            *slot = read_be16(request, 10 + index * 2);
        }
        self.store
            .write_registers(write_start, &write_values[..write_points])?;

        let mut read_values = [0u16; 125];
        let read_points = usize::from(read_count);
        self.store.read_holding_registers(
            read_start,
            read_count,
            &mut read_values[..read_points],
        )?;

        response[0] = function::READ_WRITE_MULTIPLE_REGISTERS;
        response[1] = (read_points * 2) as u8;
        for (index, &value) in read_values[..read_points].iter().enumerate() {
            write_be16(response, 2 + index * 2, value);
        }
        Ok(Dispatch::Response(2 + read_points * 2))
    }

    fn mask_write_register(
        &mut self,
        request: &[u8],
        response: &mut [u8],
    ) -> StoreResult<Dispatch> {
        ensure_len(request, 7)?;
        let address = read_be16(request, 1);
        let and_mask = read_be16(request, 3);
        let or_mask = read_be16(request, 5);

        let current = self.store.read_holding_register(address)?;
        let value = (current & and_mask) | (or_mask & !and_mask);
        self.store.write_holding_register(address, value)?;

        response[..7].copy_from_slice(request);
        Ok(Dispatch::Response(7))
    }

    fn diagnostics(&mut self, request: &[u8], response: &mut [u8]) -> StoreResult<Dispatch> {
        ensure_len(request, 5)?;
        let sub_function = read_be16(request, 1);
        let data = read_be16(request, 3);

        let value = match sub_function {
            0x0000 => data,
            0x0001 => {
                if data == 0xFF00 {
                    self.listen_only = false;
                }
                data
            }
            0x0002 => self.counters.diagnostic_register,
            0x0004 => {
                self.listen_only = true;
                return Ok(Dispatch::Silent);
            }
            0x000A => {
                let diagnostic = self.counters.diagnostic_register;
                self.counters = SlaveCounters {
                    diagnostic_register: diagnostic,
                    ..SlaveCounters::default()
                };
                data
            }
            0x000B => self.counters.bus_message_count,
            0x000C => self.counters.bus_comm_error_count,
            0x000D => self.counters.slave_exception_error_count,
            0x000E => self.counters.slave_message_count,
            0x000F => self.counters.slave_no_response_count,
            0x0010 => self.counters.slave_nak_count,
            0x0011 => self.counters.slave_busy_count,
            0x0012 => self.counters.bus_char_overrun_count,
            0x0014 => {
                self.counters.bus_char_overrun_count = 0;
                data
            }
            _ => data,
        };

        response[0] = function::DIAGNOSTICS;
        write_be16(response, 1, sub_function);
        write_be16(response, 3, value);
        Ok(Dispatch::Response(5))
    }

    fn write_file_record(&mut self, request: &[u8], response: &mut [u8]) -> StoreResult<Dispatch> {
        if request.len() < 3 {
            return Err(ExceptionCode::IllegalDataValue);
        }
        let byte_count = usize::from(request[1]);
        if request.len() != 2 + byte_count || byte_count < 7 {
            return Err(ExceptionCode::IllegalDataValue);
        }

        let mut position = 2;
        while position < request.len() {
            if position + 7 > request.len() {
                return Err(ExceptionCode::IllegalDataValue);
            }
            if request[position] != 0x06 {
                return Err(ExceptionCode::IllegalDataValue);
            }
            let file = read_be16(request, position + 1);
            let record = read_be16(request, position + 3);
            let words = usize::from(read_be16(request, position + 5));
            let bytes = words * 2;
            if position + 7 + bytes > request.len() {
                return Err(ExceptionCode::IllegalDataValue);
            }
            self.store.write_file_record(
                file,
                record,
                &request[position + 7..position + 7 + bytes],
            )?;
            position += 7 + bytes;
        }

        response[..request.len()].copy_from_slice(request);
        Ok(Dispatch::Response(request.len()))
    }

    fn read_fifo_queue(&mut self, request: &[u8], response: &mut [u8]) -> StoreResult<Dispatch> {
        ensure_len(request, 3)?;
        if read_be16(request, 1) != 0 {
            return Err(ExceptionCode::IllegalDataAddress);
        }
        let fifo = self.store.fifo();
        let count = fifo.len().min(limits::MAX_FIFO_COUNT);
        response[0] = function::READ_FIFO_QUEUE;
        write_be16(response, 1, (count * 2) as u16);
        for (index, &value) in fifo[..count].iter().enumerate() {
            write_be16(response, 3 + index * 2, value);
        }
        Ok(Dispatch::Response(3 + count * 2))
    }

    fn read_device_identification(
        &mut self,
        request: &[u8],
        response: &mut [u8],
    ) -> StoreResult<Dispatch> {
        ensure_len(request, 4)?;
        if request[1] != 0x0E {
            return Err(ExceptionCode::IllegalFunction);
        }
        let category =
            DeviceIdCategory::from_u8(request[2]).ok_or(ExceptionCode::IllegalDataValue)?;
        let object_id = request[3];
        let length = self.build_device_id_response(category, object_id, response)?;
        Ok(Dispatch::Response(length))
    }

    fn build_device_id_response(
        &self,
        category: DeviceIdCategory,
        object_id: u8,
        response: &mut [u8],
    ) -> StoreResult<usize> {
        let mut ids: Vec<u8> = self
            .store
            .device_id_object_ids()
            .into_iter()
            .filter(|&id| {
                id >= object_id
                    && match category {
                        DeviceIdCategory::Basic => id <= 0x02,
                        DeviceIdCategory::Regular => id <= 0x06,
                        DeviceIdCategory::Extended => true,
                        DeviceIdCategory::Specific => id == object_id,
                    }
            })
            .collect();
        ids.sort_unstable();
        if ids.is_empty() {
            return Err(ExceptionCode::IllegalDataAddress);
        }

        response[0] = function::ENCAPSULATED_INTERFACE;
        response[1] = 0x0E;
        response[2] = category.as_u8();
        response[3] = self.store.device_id_conformity();

        let mut position = 7;
        let mut count = 0u8;
        let mut more = 0u8;
        let mut next = 0u8;

        for id in ids {
            let value = self.store.device_id(id).unwrap_or(&[]);
            if value.len() > 255 {
                return Err(ExceptionCode::IllegalDataValue);
            }
            let needed = 2 + value.len();
            if count == 255 || position + needed > MAX_PDU_LEN {
                more = 1;
                next = id;
                break;
            }
            response[position] = id;
            response[position + 1] = value.len() as u8;
            response[position + 2..position + 2 + value.len()].copy_from_slice(value);
            position += needed;
            count += 1;
        }

        if count == 0 {
            return Err(ExceptionCode::IllegalDataAddress);
        }
        response[4] = more;
        response[5] = next;
        response[6] = count;
        Ok(position)
    }
}

fn ensure_len(request: &[u8], expected: usize) -> StoreResult<()> {
    if request.len() != expected {
        return Err(ExceptionCode::IllegalDataValue);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::MemoryStore;

    #[test]
    fn unsupported_function_returns_exception() {
        let mut slave = Slave::new(1, MemoryStore::new());
        let response = slave.apply_request(&[0x63]);
        assert_eq!(response, vec![0xE3, 0x01]);
        assert_eq!(slave.counters().slave_exception_error_count, 1);
    }

    #[test]
    fn address_overflow_returns_exception_two() {
        let mut slave = Slave::new(1, MemoryStore::new());
        let response = slave.apply_request(&[0x03, 0xFF, 0xFF, 0x00, 0x02]);
        assert_eq!(response, vec![0x83, 0x02]);
    }

    #[test]
    fn mask_write_applies_formula() {
        let mut store = MemoryStore::new();
        store.holding_registers_mut()[10] = 0x0012;
        let mut slave = Slave::new(1, store);
        let request = [0x16, 0x00, 0x0A, 0x00, 0xF2, 0x00, 0x25];
        let response = slave.apply_request(&request);
        assert_eq!(response, request);
        assert_eq!(slave.store_mut().read_holding_register(10).unwrap(), 0x0017);
    }

    #[test]
    fn broadcast_is_silent() {
        let mut slave = Slave::new(1, MemoryStore::new());
        let mut response = [0u8; MAX_PDU_LEN];
        let request = [0x06, 0x00, 0x00, 0x12, 0x34];
        assert!(slave.process_pdu(&request, true, &mut response).is_none());
        assert_eq!(slave.store_mut().read_holding_register(0).unwrap(), 0x1234);
    }

    #[test]
    fn device_identification_basic() {
        let mut slave = Slave::new(1, MemoryStore::new());
        let response = slave.apply_request(&[0x2B, 0x0E, 0x01, 0x00]);
        assert_eq!(response[0], 0x2B);
        assert_eq!(response[1], 0x0E);
        assert_eq!(response[2], 0x01);
        assert_eq!(response[6], 3);
    }
}
