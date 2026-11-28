//! Modbus master (client) implementing the NModbus master surface.

use std::collections::BTreeMap;

use crate::error::{Error, ExceptionCode, Result};
use crate::protocol::{
    address_fits, function, limits, pack_coils, read_be16, unpack_coils, write_be16,
    DeviceIdCategory, MAX_PDU_LEN,
};
use crate::transport::ClientTransport;

/// Communications event log returned by function 0x0C.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommEventLog {
    /// Status word (0x0000 ready, 0xFFFF busy).
    pub status: u16,
    /// Communications event counter.
    pub event_count: u16,
    /// Message counter.
    pub message_count: u16,
    /// Raw event bytes, most recent event first.
    pub events: Vec<u8>,
}

/// One page of device identification objects (function 0x2B, MEI 0x0E).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIdResponse {
    /// Access category returned by the device.
    pub category: DeviceIdCategory,
    /// Conformity level.
    pub conformity_level: u8,
    /// Whether more objects are available with a follow-up request.
    pub more_follows: bool,
    /// Object id to request next when `more_follows` is set.
    pub next_object_id: u8,
    /// Objects in this page: `(object id, raw ASCII value)`.
    pub objects: Vec<(u8, Vec<u8>)>,
}

/// A synchronous Modbus master.
///
/// The transport decides between Modbus TCP, Modbus RTU or a custom link.
/// Requests are encoded into a stack buffer; responses are decoded directly
/// into the caller's slice by the `*_into` methods.
///
/// Retries apply only to transport timeouts; Modbus exceptions are returned
/// immediately as [`Error::Exception`].
pub struct ModbusClient<T: ClientTransport> {
    transport: T,
    retries: u32,
    response: [u8; MAX_PDU_LEN],
}

impl<T: ClientTransport> ModbusClient<T> {
    /// Creates a master around a transport. Retries default to 0 (like NModbus).
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            retries: 0,
            response: [0; MAX_PDU_LEN],
        }
    }

    /// Sets the number of additional attempts after a timeout.
    pub fn with_retries(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }

    /// Updates the retry count in place.
    pub fn set_retries(&mut self, retries: u32) {
        self.retries = retries;
    }

    /// Returns the number of retries after a timeout.
    pub fn retries(&self) -> u32 {
        self.retries
    }

    /// Returns the transport.
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Returns the transport mutably.
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Consumes the master and returns the transport.
    pub fn into_transport(self) -> T {
        self.transport
    }

    /// Sends a PDU and parses the response, retrying timeouts.
    fn call<R>(
        &mut self,
        unit: u8,
        request: &[u8],
        parse: impl FnOnce(&[u8]) -> Result<R>,
    ) -> Result<R> {
        if unit == 0 {
            return Err(Error::InvalidArgument(
                "unicast requests require a non-zero unit id".into(),
            ));
        }
        if request.is_empty() || request.len() > MAX_PDU_LEN {
            return Err(Error::InvalidArgument(format!(
                "PDU length {} outside 1..={MAX_PDU_LEN}",
                request.len()
            )));
        }

        let mut attempts = 0u32;
        let len = loop {
            match self.transport.transact(unit, request, &mut self.response) {
                Ok(len) => break len,
                Err(Error::Timeout) if attempts < self.retries => attempts += 1,
                Err(error) => return Err(error),
            }
        };

        let response = &self.response[..len];
        if response.len() >= 2 && response[0] == request[0] | function::EXCEPTION_FLAG {
            let code = ExceptionCode::from_u8(response[1]).ok_or_else(|| {
                Error::InvalidResponse(format!("unknown exception code 0x{:02X}", response[1]))
            })?;
            return Err(Error::Exception {
                unit,
                function: request[0],
                code,
            });
        }
        parse(response)
    }

    fn read_bits_into(&mut self, fc: u8, unit: u8, start: u16, out: &mut [bool]) -> Result<()> {
        let count = u16::try_from(out.len())
            .map_err(|_| Error::InvalidArgument("too many points requested".into()))?;
        if count == 0 || count > limits::MAX_READ_BITS {
            return Err(Error::InvalidArgument(format!(
                "number of points must be 1..={}",
                limits::MAX_READ_BITS
            )));
        }
        if !address_fits(start, count) {
            return Err(Error::InvalidArgument(
                "start address plus quantity exceeds 65536".into(),
            ));
        }

        let request = [
            fc,
            (start >> 8) as u8,
            start as u8,
            (count >> 8) as u8,
            count as u8,
        ];
        let expected_bytes = (out.len() + 7) / 8;
        let points = out.len();
        self.call(unit, &request, |response| {
            if response.len() < 2
                || usize::from(response[1]) != expected_bytes
                || response.len() != 2 + expected_bytes
            {
                return Err(Error::InvalidResponse(
                    "coil/discrete response byte count mismatch".into(),
                ));
            }
            unpack_coils(&response[2..], points, out);
            Ok(())
        })
    }

    fn read_registers_into(&mut self, fc: u8, unit: u8, start: u16, out: &mut [u16]) -> Result<()> {
        let count = u16::try_from(out.len())
            .map_err(|_| Error::InvalidArgument("too many registers requested".into()))?;
        if count == 0 || count > limits::MAX_READ_REGISTERS {
            return Err(Error::InvalidArgument(format!(
                "number of registers must be 1..={}",
                limits::MAX_READ_REGISTERS
            )));
        }
        if !address_fits(start, count) {
            return Err(Error::InvalidArgument(
                "start address plus quantity exceeds 65536".into(),
            ));
        }

        let request = [
            fc,
            (start >> 8) as u8,
            start as u8,
            (count >> 8) as u8,
            count as u8,
        ];
        let points = out.len();
        self.call(unit, &request, |response| {
            parse_register_response(response, points, out)
        })
    }

    /// Reads 1..=2000 coils (function 0x01).
    pub fn read_coils(&mut self, unit: u8, start: u16, count: u16) -> Result<Vec<bool>> {
        validate_bit_count(count)?;
        let mut values = vec![false; count as usize];
        self.read_coils_into(unit, start, &mut values)?;
        Ok(values)
    }

    /// Reads coils into a caller-provided buffer (function 0x01).
    pub fn read_coils_into(&mut self, unit: u8, start: u16, out: &mut [bool]) -> Result<()> {
        self.read_bits_into(function::READ_COILS, unit, start, out)
    }

    /// Reads 1..=2000 discrete inputs (function 0x02, NModbus `ReadInputs`).
    pub fn read_inputs(&mut self, unit: u8, start: u16, count: u16) -> Result<Vec<bool>> {
        validate_bit_count(count)?;
        let mut values = vec![false; count as usize];
        self.read_inputs_into(unit, start, &mut values)?;
        Ok(values)
    }

    /// Reads discrete inputs into a caller-provided buffer (function 0x02).
    pub fn read_inputs_into(&mut self, unit: u8, start: u16, out: &mut [bool]) -> Result<()> {
        self.read_bits_into(function::READ_DISCRETE_INPUTS, unit, start, out)
    }

    /// Alias for [`Self::read_inputs`] using the protocol terminology.
    pub fn read_discrete_inputs(&mut self, unit: u8, start: u16, count: u16) -> Result<Vec<bool>> {
        self.read_inputs(unit, start, count)
    }

    /// Reads 1..=125 holding registers (function 0x03).
    pub fn read_holding_registers(&mut self, unit: u8, start: u16, count: u16) -> Result<Vec<u16>> {
        validate_register_count(count, limits::MAX_READ_REGISTERS)?;
        let mut values = vec![0u16; count as usize];
        self.read_holding_registers_into(unit, start, &mut values)?;
        Ok(values)
    }

    /// Reads holding registers into a caller-provided buffer (function 0x03).
    pub fn read_holding_registers_into(
        &mut self,
        unit: u8,
        start: u16,
        out: &mut [u16],
    ) -> Result<()> {
        self.read_registers_into(function::READ_HOLDING_REGISTERS, unit, start, out)
    }

    /// Reads 1..=125 input registers (function 0x04).
    pub fn read_input_registers(&mut self, unit: u8, start: u16, count: u16) -> Result<Vec<u16>> {
        validate_register_count(count, limits::MAX_READ_REGISTERS)?;
        let mut values = vec![0u16; count as usize];
        self.read_input_registers_into(unit, start, &mut values)?;
        Ok(values)
    }

    /// Reads input registers into a caller-provided buffer (function 0x04).
    pub fn read_input_registers_into(
        &mut self,
        unit: u8,
        start: u16,
        out: &mut [u16],
    ) -> Result<()> {
        self.read_registers_into(function::READ_INPUT_REGISTERS, unit, start, out)
    }

    /// Writes one coil (function 0x05).
    pub fn write_single_coil(&mut self, unit: u8, address: u16, value: bool) -> Result<()> {
        let raw = if value { 0xFF00u16 } else { 0x0000 };
        let request = [
            function::WRITE_SINGLE_COIL,
            (address >> 8) as u8,
            address as u8,
            (raw >> 8) as u8,
            raw as u8,
        ];
        self.call(unit, &request, |response| {
            if response != request {
                return Err(Error::InvalidResponse(
                    "write single coil response does not echo the request".into(),
                ));
            }
            Ok(())
        })
    }

    /// Writes one holding register (function 0x06).
    pub fn write_single_register(&mut self, unit: u8, address: u16, value: u16) -> Result<()> {
        let mut request = [0u8; 5];
        request[0] = function::WRITE_SINGLE_REGISTER;
        write_be16(&mut request, 1, address);
        write_be16(&mut request, 3, value);
        self.call(unit, &request, |response| {
            if response != request {
                return Err(Error::InvalidResponse(
                    "write single register response does not echo the request".into(),
                ));
            }
            Ok(())
        })
    }

    /// Writes 1..=1968 coils (function 0x0F).
    pub fn write_multiple_coils(&mut self, unit: u8, start: u16, values: &[bool]) -> Result<()> {
        validate_bit_count(u16::try_from(values.len()).unwrap_or(u16::MAX))?;
        if values.len() > usize::from(limits::MAX_WRITE_BITS) {
            return Err(Error::InvalidArgument(format!(
                "number of coils must be 1..={}",
                limits::MAX_WRITE_BITS
            )));
        }
        let count = values.len() as u16;
        if !address_fits(start, count) {
            return Err(Error::InvalidArgument(
                "start address plus quantity exceeds 65536".into(),
            ));
        }

        let byte_count = (values.len() + 7) / 8;
        let mut request = [0u8; 6 + 246];
        request[0] = function::WRITE_MULTIPLE_COILS;
        write_be16(&mut request, 1, start);
        write_be16(&mut request, 3, count);
        request[5] = byte_count as u8;
        pack_coils(values, &mut request[6..6 + byte_count]);
        let len = 6 + byte_count;

        self.call(unit, &request[..len], |response| {
            if response.len() != 5 || response[1..5] != request[1..5] {
                return Err(Error::InvalidResponse(
                    "write multiple coils response mismatch".into(),
                ));
            }
            Ok(())
        })
    }

    /// Writes 1..=123 holding registers (function 0x10).
    pub fn write_multiple_registers(&mut self, unit: u8, start: u16, values: &[u16]) -> Result<()> {
        validate_register_count(
            u16::try_from(values.len()).unwrap_or(u16::MAX),
            limits::MAX_WRITE_REGISTERS,
        )?;
        let count = values.len() as u16;
        if !address_fits(start, count) {
            return Err(Error::InvalidArgument(
                "start address plus quantity exceeds 65536".into(),
            ));
        }

        let mut request = [0u8; 6 + 246];
        request[0] = function::WRITE_MULTIPLE_REGISTERS;
        write_be16(&mut request, 1, start);
        write_be16(&mut request, 3, count);
        request[5] = (values.len() * 2) as u8;
        for (index, &value) in values.iter().enumerate() {
            write_be16(&mut request, 6 + index * 2, value);
        }
        let len = 6 + values.len() * 2;

        self.call(unit, &request[..len], |response| {
            if response.len() != 5 || response[1..5] != request[1..5] {
                return Err(Error::InvalidResponse(
                    "write multiple registers response mismatch".into(),
                ));
            }
            Ok(())
        })
    }

    /// Writes registers, then reads registers in one transaction (function 0x17).
    pub fn read_write_multiple_registers(
        &mut self,
        unit: u8,
        read_start: u16,
        read_count: u16,
        write_start: u16,
        write_values: &[u16],
    ) -> Result<Vec<u16>> {
        let mut out = vec![0u16; read_count as usize];
        self.read_write_multiple_registers_into(
            unit,
            read_start,
            &mut out,
            write_start,
            write_values,
        )?;
        Ok(out)
    }

    /// Allocation-free variant of [`Self::read_write_multiple_registers`].
    pub fn read_write_multiple_registers_into(
        &mut self,
        unit: u8,
        read_start: u16,
        out: &mut [u16],
        write_start: u16,
        write_values: &[u16],
    ) -> Result<()> {
        let read_count = u16::try_from(out.len())
            .map_err(|_| Error::InvalidArgument("too many registers requested".into()))?;
        validate_register_count(read_count, limits::MAX_RW_READ_REGISTERS)?;
        let write_count = u16::try_from(write_values.len())
            .map_err(|_| Error::InvalidArgument("too many write registers".into()))?;
        validate_register_count(write_count, limits::MAX_RW_WRITE_REGISTERS)?;
        if !address_fits(read_start, read_count) || !address_fits(write_start, write_count) {
            return Err(Error::InvalidArgument(
                "start address plus quantity exceeds 65536".into(),
            ));
        }

        let mut request = [0u8; 10 + 242];
        request[0] = function::READ_WRITE_MULTIPLE_REGISTERS;
        write_be16(&mut request, 1, read_start);
        write_be16(&mut request, 3, read_count);
        write_be16(&mut request, 5, write_start);
        write_be16(&mut request, 7, write_count);
        request[9] = (write_values.len() * 2) as u8;
        for (index, &value) in write_values.iter().enumerate() {
            write_be16(&mut request, 10 + index * 2, value);
        }
        let len = 10 + write_values.len() * 2;
        let points = out.len();

        self.call(unit, &request[..len], |response| {
            parse_register_response(response, points, out)
        })
    }

    /// Writes a file record (function 0x15). `data` must have an even length.
    pub fn write_file_record(
        &mut self,
        unit: u8,
        file: u16,
        record: u16,
        data: &[u8],
    ) -> Result<()> {
        if data.is_empty() || data.len() % 2 != 0 || data.len() > 244 {
            return Err(Error::InvalidArgument(
                "file record data must be 2..=244 bytes and even".into(),
            ));
        }

        let mut request = [0u8; MAX_PDU_LEN];
        request[0] = function::WRITE_FILE_RECORD;
        request[1] = (7 + data.len()) as u8;
        request[2] = 0x06;
        write_be16(&mut request, 3, file);
        write_be16(&mut request, 5, record);
        write_be16(&mut request, 7, (data.len() / 2) as u16);
        request[9..9 + data.len()].copy_from_slice(data);
        let len = 9 + data.len();

        self.call(unit, &request[..len], |response| {
            if response != &request[..len] {
                return Err(Error::InvalidResponse(
                    "write file record response does not echo the request".into(),
                ));
            }
            Ok(())
        })
    }

    /// Reads the exception status byte (function 0x07, serial only).
    pub fn read_exception_status(&mut self, unit: u8) -> Result<u8> {
        let request = [function::READ_EXCEPTION_STATUS];
        self.call(unit, &request, |response| {
            if response.len() != 2 {
                return Err(Error::InvalidResponse(
                    "read exception status response must be 2 bytes".into(),
                ));
            }
            Ok(response[1])
        })
    }

    /// Executes a diagnostics sub-function with a 16-bit data field (function 0x08).
    pub fn diagnostics(&mut self, unit: u8, sub_function: u16, data: u16) -> Result<u16> {
        let mut request = [0u8; 5];
        request[0] = function::DIAGNOSTICS;
        write_be16(&mut request, 1, sub_function);
        write_be16(&mut request, 3, data);
        self.call(unit, &request, |response| {
            if response.len() != 5 || read_be16(response, 1) != sub_function {
                return Err(Error::InvalidResponse(
                    "diagnostics response mismatch".into(),
                ));
            }
            Ok(read_be16(response, 3))
        })
    }

    /// Diagnostics sub-function 0x0000: returns `true` when the slave echoes `data`.
    pub fn return_query_data(&mut self, unit: u8, data: u16) -> Result<bool> {
        Ok(self.diagnostics(unit, 0x0000, data)? == data)
    }

    /// Reads the communications event counter (function 0x0B).
    pub fn get_comm_event_counter(&mut self, unit: u8) -> Result<(u16, u16)> {
        let request = [function::GET_COMM_EVENT_COUNTER];
        self.call(unit, &request, |response| {
            if response.len() != 5 {
                return Err(Error::InvalidResponse(
                    "event counter response must be 5 bytes".into(),
                ));
            }
            Ok((read_be16(response, 1), read_be16(response, 3)))
        })
    }

    /// Reads the communications event log (function 0x0C).
    pub fn get_comm_event_log(&mut self, unit: u8) -> Result<CommEventLog> {
        let request = [function::GET_COMM_EVENT_LOG];
        self.call(unit, &request, |response| {
            if response.len() < 8 {
                return Err(Error::InvalidResponse(
                    "event log response too short".into(),
                ));
            }
            let byte_count = usize::from(response[1]);
            if byte_count < 6 || response.len() != 2 + byte_count {
                return Err(Error::InvalidResponse(
                    "event log response byte count mismatch".into(),
                ));
            }
            Ok(CommEventLog {
                status: read_be16(response, 2),
                event_count: read_be16(response, 4),
                message_count: read_be16(response, 6),
                events: response[8..].to_vec(),
            })
        })
    }

    /// Reports the slave id (function 0x11, serial only).
    pub fn report_slave_id(&mut self, unit: u8) -> Result<Vec<u8>> {
        let request = [function::REPORT_SLAVE_ID];
        self.call(unit, &request, |response| {
            if response.len() < 2 || response.len() != 2 + usize::from(response[1]) {
                return Err(Error::InvalidResponse(
                    "report slave id response byte count mismatch".into(),
                ));
            }
            Ok(response[2..].to_vec())
        })
    }

    /// Mask-writes a holding register (function 0x16).
    pub fn mask_write_register(
        &mut self,
        unit: u8,
        address: u16,
        and_mask: u16,
        or_mask: u16,
    ) -> Result<()> {
        let mut request = [0u8; 7];
        request[0] = function::MASK_WRITE_REGISTER;
        write_be16(&mut request, 1, address);
        write_be16(&mut request, 3, and_mask);
        write_be16(&mut request, 5, or_mask);
        self.call(unit, &request, |response| {
            if response != request {
                return Err(Error::InvalidResponse(
                    "mask write register response does not echo the request".into(),
                ));
            }
            Ok(())
        })
    }

    /// Reads the FIFO queue (function 0x18).
    pub fn read_fifo_queue(&mut self, unit: u8, address: u16) -> Result<Vec<u16>> {
        let mut request = [0u8; 3];
        request[0] = function::READ_FIFO_QUEUE;
        write_be16(&mut request, 1, address);
        self.call(unit, &request, |response| {
            if response.len() < 4 {
                return Err(Error::InvalidResponse("FIFO response too short".into()));
            }
            let byte_count = usize::from(read_be16(response, 1));
            if byte_count % 2 != 0 || response.len() != 3 + byte_count {
                return Err(Error::InvalidResponse(
                    "FIFO response byte count mismatch".into(),
                ));
            }
            let mut values = Vec::with_capacity(byte_count / 2);
            for index in 0..byte_count / 2 {
                values.push(read_be16(response, 3 + index * 2));
            }
            Ok(values)
        })
    }

    /// Reads one page of device identification objects (function 0x2B, MEI 0x0E).
    pub fn read_device_id_page(
        &mut self,
        unit: u8,
        category: DeviceIdCategory,
        object_id: u8,
    ) -> Result<DeviceIdResponse> {
        let request = [
            function::ENCAPSULATED_INTERFACE,
            0x0E,
            category.as_u8(),
            object_id,
        ];
        self.call(unit, &request, parse_device_id_page)
    }

    /// Reads all device identification objects, following `more follows` pages.
    pub fn read_device_identification_raw(
        &mut self,
        unit: u8,
        category: DeviceIdCategory,
        object_id: u8,
    ) -> Result<BTreeMap<u8, Vec<u8>>> {
        let mut objects = BTreeMap::new();
        let mut current = object_id;
        let mut pages = 0;

        loop {
            let page = self.read_device_id_page(unit, category, current)?;
            for (id, value) in page.objects {
                objects.insert(id, value);
            }
            if !page.more_follows {
                break;
            }
            pages += 1;
            if pages >= 64 || page.next_object_id == current {
                return Err(Error::InvalidResponse(
                    "device identification pagination did not make progress".into(),
                ));
            }
            current = page.next_object_id;
        }
        Ok(objects)
    }

    /// Reads all device identification objects as strings (ASCII/UTF-8 lossy).
    pub fn read_device_identification(
        &mut self,
        unit: u8,
        category: DeviceIdCategory,
        object_id: u8,
    ) -> Result<BTreeMap<u8, String>> {
        Ok(self
            .read_device_identification_raw(unit, category, object_id)?
            .into_iter()
            .map(|(id, value)| (id, String::from_utf8_lossy(&value).into_owned()))
            .collect())
    }

    /// Reads basic device identification (vendor, product code, revision).
    pub fn read_basic_device_identification(&mut self, unit: u8) -> Result<BTreeMap<u8, String>> {
        self.read_device_identification(unit, DeviceIdCategory::Basic, 0x00)
    }

    /// Sends an arbitrary PDU and returns the raw response PDU.
    ///
    /// This mirrors NModbus `ExecuteCustomMessage`.
    pub fn execute_custom(&mut self, unit: u8, request: &[u8]) -> Result<Vec<u8>> {
        let mut out = vec![0u8; MAX_PDU_LEN];
        let len = self.execute_custom_into(unit, request, &mut out)?;
        out.truncate(len);
        Ok(out)
    }

    /// Sends an arbitrary PDU and copies the response into `out`.
    pub fn execute_custom_into(
        &mut self,
        unit: u8,
        request: &[u8],
        out: &mut [u8],
    ) -> Result<usize> {
        self.call(unit, request, |response| {
            if response.len() > out.len() {
                return Err(Error::InvalidArgument(
                    "output buffer smaller than the incoming PDU".into(),
                ));
            }
            out[..response.len()].copy_from_slice(response);
            Ok(response.len())
        })
    }

    /// Broadcasts a single-register write (unit 0, no response).
    pub fn broadcast_write_single_register(&mut self, address: u16, value: u16) -> Result<()> {
        let mut request = [0u8; 5];
        request[0] = function::WRITE_SINGLE_REGISTER;
        write_be16(&mut request, 1, address);
        write_be16(&mut request, 3, value);
        self.transport.send(0, &request)
    }

    /// Broadcasts a single-coil write (unit 0, no response).
    pub fn broadcast_write_single_coil(&mut self, address: u16, value: bool) -> Result<()> {
        let raw = if value { 0xFF00u16 } else { 0x0000 };
        let mut request = [0u8; 5];
        request[0] = function::WRITE_SINGLE_COIL;
        write_be16(&mut request, 1, address);
        write_be16(&mut request, 3, raw);
        self.transport.send(0, &request)
    }

    /// Broadcasts a multiple-coil write (unit 0, no response).
    pub fn broadcast_write_multiple_coils(&mut self, start: u16, values: &[bool]) -> Result<()> {
        if values.is_empty() || values.len() > usize::from(limits::MAX_WRITE_BITS) {
            return Err(Error::InvalidArgument(format!(
                "number of coils must be 1..={}",
                limits::MAX_WRITE_BITS
            )));
        }
        let count = values.len() as u16;
        if !address_fits(start, count) {
            return Err(Error::InvalidArgument(
                "start address plus quantity exceeds 65536".into(),
            ));
        }
        let byte_count = (values.len() + 7) / 8;
        let mut request = [0u8; 6 + 246];
        request[0] = function::WRITE_MULTIPLE_COILS;
        write_be16(&mut request, 1, start);
        write_be16(&mut request, 3, count);
        request[5] = byte_count as u8;
        pack_coils(values, &mut request[6..6 + byte_count]);
        self.transport.send(0, &request[..6 + byte_count])
    }

    /// Broadcasts a multiple-register write (unit 0, no response).
    pub fn broadcast_write_multiple_registers(&mut self, start: u16, values: &[u16]) -> Result<()> {
        if values.is_empty() || values.len() > usize::from(limits::MAX_WRITE_REGISTERS) {
            return Err(Error::InvalidArgument(format!(
                "number of registers must be 1..={}",
                limits::MAX_WRITE_REGISTERS
            )));
        }
        let count = values.len() as u16;
        if !address_fits(start, count) {
            return Err(Error::InvalidArgument(
                "start address plus quantity exceeds 65536".into(),
            ));
        }
        let mut request = [0u8; 6 + 246];
        request[0] = function::WRITE_MULTIPLE_REGISTERS;
        write_be16(&mut request, 1, start);
        write_be16(&mut request, 3, count);
        request[5] = (values.len() * 2) as u8;
        for (index, &value) in values.iter().enumerate() {
            write_be16(&mut request, 6 + index * 2, value);
        }
        self.transport.send(0, &request[..6 + values.len() * 2])
    }
}

fn validate_bit_count(count: u16) -> Result<()> {
    if count == 0 || count > limits::MAX_READ_BITS {
        return Err(Error::InvalidArgument(format!(
            "number of points must be 1..={}",
            limits::MAX_READ_BITS
        )));
    }
    Ok(())
}

fn validate_register_count(count: u16, max: u16) -> Result<()> {
    if count == 0 || count > max {
        return Err(Error::InvalidArgument(format!(
            "number of registers must be 1..={max}"
        )));
    }
    Ok(())
}

fn parse_register_response(response: &[u8], count: usize, out: &mut [u16]) -> Result<()> {
    let expected_bytes = count * 2;
    if response.len() < 2
        || usize::from(response[1]) != expected_bytes
        || response.len() != 2 + expected_bytes
    {
        return Err(Error::InvalidResponse(
            "register response byte count mismatch".into(),
        ));
    }
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = read_be16(response, 2 + index * 2);
    }
    Ok(())
}

fn parse_device_id_page(response: &[u8]) -> Result<DeviceIdResponse> {
    if response.len() < 7 {
        return Err(Error::InvalidResponse(
            "device identification response too short".into(),
        ));
    }
    if response[0] != function::ENCAPSULATED_INTERFACE || response[1] != 0x0E {
        return Err(Error::InvalidResponse(
            "device identification response header mismatch".into(),
        ));
    }
    let category = DeviceIdCategory::from_u8(response[2]).ok_or_else(|| {
        Error::InvalidResponse(format!("unknown device id category 0x{:02X}", response[2]))
    })?;
    let count = response[6] as usize;
    if count > 128 {
        return Err(Error::InvalidResponse(format!(
            "device identification object count {count} exceeds 128"
        )));
    }
    let mut objects = Vec::with_capacity(count);
    let mut position = 7;
    for _ in 0..count {
        if position + 2 > response.len() {
            return Err(Error::InvalidResponse(
                "device identification object header truncated".into(),
            ));
        }
        let id = response[position];
        let length = response[position + 1] as usize;
        position += 2;
        if position + length > response.len() {
            return Err(Error::InvalidResponse(
                "device identification object data truncated".into(),
            ));
        }
        objects.push((id, response[position..position + length].to_vec()));
        position += length;
    }
    if position != response.len() {
        return Err(Error::InvalidResponse(
            "device identification response has trailing bytes".into(),
        ));
    }
    Ok(DeviceIdResponse {
        category,
        conformity_level: response[3],
        more_follows: response[4] != 0,
        next_object_id: response[5],
        objects,
    })
}
