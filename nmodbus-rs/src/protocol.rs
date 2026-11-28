//! Wire-level protocol details: function codes, limits, CRC and bit packing.

/// Maximum PDU length (function code + data, without unit id / MBAP / CRC).
pub const MAX_PDU_LEN: usize = 253;
/// Maximum RTU ADU length (unit id + PDU + CRC).
pub const MAX_RTU_ADU_LEN: usize = 256;

/// Modbus function codes used by this crate.
pub mod function {
    /// 0x01 read coils.
    pub const READ_COILS: u8 = 0x01;
    /// 0x02 read discrete inputs (NModbus `ReadInputs`).
    pub const READ_DISCRETE_INPUTS: u8 = 0x02;
    /// 0x03 read holding registers.
    pub const READ_HOLDING_REGISTERS: u8 = 0x03;
    /// 0x04 read input registers.
    pub const READ_INPUT_REGISTERS: u8 = 0x04;
    /// 0x05 write single coil.
    pub const WRITE_SINGLE_COIL: u8 = 0x05;
    /// 0x06 write single register.
    pub const WRITE_SINGLE_REGISTER: u8 = 0x06;
    /// 0x07 read exception status (serial).
    pub const READ_EXCEPTION_STATUS: u8 = 0x07;
    /// 0x08 diagnostics (serial).
    pub const DIAGNOSTICS: u8 = 0x08;
    /// 0x0B get communications event counter (serial).
    pub const GET_COMM_EVENT_COUNTER: u8 = 0x0B;
    /// 0x0C get communications event log (serial).
    pub const GET_COMM_EVENT_LOG: u8 = 0x0C;
    /// 0x0F write multiple coils.
    pub const WRITE_MULTIPLE_COILS: u8 = 0x0F;
    /// 0x10 write multiple registers.
    pub const WRITE_MULTIPLE_REGISTERS: u8 = 0x10;
    /// 0x11 report server id (serial).
    pub const REPORT_SLAVE_ID: u8 = 0x11;
    /// 0x14 read file record.
    pub const READ_FILE_RECORD: u8 = 0x14;
    /// 0x15 write file record.
    pub const WRITE_FILE_RECORD: u8 = 0x15;
    /// 0x16 mask write register.
    pub const MASK_WRITE_REGISTER: u8 = 0x16;
    /// 0x17 read/write multiple registers.
    pub const READ_WRITE_MULTIPLE_REGISTERS: u8 = 0x17;
    /// 0x18 read FIFO queue.
    pub const READ_FIFO_QUEUE: u8 = 0x18;
    /// 0x2B encapsulated interface transport.
    pub const ENCAPSULATED_INTERFACE: u8 = 0x2B;
    /// Exception flag OR-ed into the function code.
    pub const EXCEPTION_FLAG: u8 = 0x80;
}

/// Protocol quantity limits (Modbus Application Protocol V1.1b3).
pub mod limits {
    /// Maximum coils/discrete inputs per read (0x07D0).
    pub const MAX_READ_BITS: u16 = 2000;
    /// Maximum registers per read (0x007D).
    pub const MAX_READ_REGISTERS: u16 = 125;
    /// Maximum coils per write (0x07B0).
    pub const MAX_WRITE_BITS: u16 = 1968;
    /// Maximum registers per write (0x007B).
    pub const MAX_WRITE_REGISTERS: u16 = 123;
    /// Maximum registers per read/write request (read part).
    pub const MAX_RW_READ_REGISTERS: u16 = 125;
    /// Maximum registers per read/write request (write part, 0x0079).
    pub const MAX_RW_WRITE_REGISTERS: u16 = 121;
    /// Maximum FIFO entries per response (0x001F).
    pub const MAX_FIFO_COUNT: usize = 31;
}

/// Device identification access category (FC 0x2B / MEI 0x0E).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DeviceIdCategory {
    /// Basic identification, objects 0x00..=0x02.
    Basic = 0x01,
    /// Regular identification, objects 0x00..=0x06.
    Regular = 0x02,
    /// Extended identification.
    Extended = 0x03,
    /// One specific object (requested object id).
    Specific = 0x04,
}

impl DeviceIdCategory {
    /// Parses the raw category byte.
    pub fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0x01 => Self::Basic,
            0x02 => Self::Regular,
            0x03 => Self::Extended,
            0x04 => Self::Specific,
            _ => return None,
        })
    }

    /// Returns the raw category byte.
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Standard device identification object ids.
pub mod device_id_object {
    /// Vendor name.
    pub const VENDOR_NAME: u8 = 0x00;
    /// Product code.
    pub const PRODUCT_CODE: u8 = 0x01;
    /// Major/minor revision.
    pub const MAJOR_MINOR_REVISION: u8 = 0x02;
    /// Vendor URL.
    pub const VENDOR_URL: u8 = 0x03;
    /// Product name.
    pub const PRODUCT_NAME: u8 = 0x04;
    /// Model name.
    pub const MODEL_NAME: u8 = 0x05;
    /// User application name.
    pub const USER_APPLICATION_NAME: u8 = 0x06;
}

const CRC_TABLE: [u16; 256] = build_crc_table();

const fn build_crc_table() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u16;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}

/// Computes CRC-16/MODBUS (polynomial 0xA001, initial value 0xFFFF).
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &byte in data {
        crc = (crc >> 8) ^ CRC_TABLE[((crc ^ byte as u16) & 0xFF) as usize];
    }
    crc
}

/// Packs coil values LSB-first into wire bytes.
pub fn pack_coils(coils: &[bool], out: &mut [u8]) {
    out.fill(0);
    for (index, &value) in coils.iter().enumerate() {
        if value {
            out[index >> 3] |= 1 << (index & 7);
        }
    }
}

/// Unpacks LSB-first wire bytes into coil values.
pub fn unpack_coils(bytes: &[u8], count: usize, out: &mut [bool]) {
    for (index, slot) in out.iter_mut().take(count).enumerate() {
        *slot = bytes[index >> 3] & (1 << (index & 7)) != 0;
    }
}

/// Returns `true` when `start + count` stays inside the 16-bit address space.
#[inline]
pub(crate) fn address_fits(start: u16, count: u16) -> bool {
    start as u32 + count as u32 <= 0x1_0000
}

#[inline]
pub(crate) fn read_be16(buf: &[u8], index: usize) -> u16 {
    u16::from_be_bytes([buf[index], buf[index + 1]])
}

#[inline]
pub(crate) fn write_be16(buf: &mut [u8], index: usize, value: u16) {
    buf[index..index + 2].copy_from_slice(&value.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known_vectors() {
        assert_eq!(crc16(b"123456789"), 0x4B37);
        // Classic "read 10 holding registers from unit 1" frame; CRC on the wire is C5 CD.
        assert_eq!(
            crc16(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x0A]).to_le_bytes(),
            [0xC5, 0xCD]
        );
    }

    #[test]
    fn coil_packing_is_lsb_first() {
        let coils = [true, false, true, true, false, false, false, true, true];
        let mut bytes = [0u8; 2];
        pack_coils(&coils, &mut bytes);
        assert_eq!(bytes, [0b1000_1101, 0b0000_0001]);

        let mut roundtrip = [false; 9];
        unpack_coils(&bytes, 9, &mut roundtrip);
        assert_eq!(roundtrip, coils);
    }

    #[test]
    fn address_bounds() {
        assert!(address_fits(0, 2000));
        assert!(address_fits(0, 0xFFFF));
        assert!(address_fits(1, 0xFFFF));
        assert!(!address_fits(0xFFFF, 2));
        assert!(!address_fits(2, 0xFFFF));
    }

    #[test]
    fn device_id_categories() {
        for value in 1u8..=4 {
            assert_eq!(DeviceIdCategory::from_u8(value).unwrap().as_u8(), value);
        }
        assert!(DeviceIdCategory::from_u8(5).is_none());
    }
}
