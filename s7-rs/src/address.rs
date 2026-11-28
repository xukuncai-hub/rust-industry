//! S7 memory areas and the S7.Net-style address model.

use crate::error::{Error, Result};
use crate::types::VarType;

/// S7 memory area (S7.Net `DataType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataArea {
    /// Process inputs (I / E).
    Input,
    /// Process outputs (Q / A / O).
    Output,
    /// Merker / bit memory (M).
    Memory,
    /// Data block (DB).
    DataBlock,
    /// Timer area (T).
    Timer,
    /// Counter area (C / Z).
    Counter,
}

impl DataArea {
    /// S7 area code used on the wire.
    pub fn code(self) -> u8 {
        match self {
            Self::Input => 0x81,
            Self::Output => 0x82,
            Self::Memory => 0x83,
            Self::DataBlock => 0x84,
            Self::Timer => 0x1D,
            Self::Counter => 0x1C,
        }
    }

    /// Maps an S7 area code.
    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0x81 => Self::Input,
            0x82 => Self::Output,
            0x83 => Self::Memory,
            0x84 => Self::DataBlock,
            0x1D => Self::Timer,
            0x1C => Self::Counter,
            _ => return None,
        })
    }
}

/// A parsed S7 address (`DB1.DBX0.0`, `MW10`, `I0.7`, `T5`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address {
    /// Memory area.
    pub area: DataArea,
    /// Data block number (0 for non-DB areas).
    pub db: u16,
    /// Start byte.
    pub start: u32,
    /// Bit within the start byte (0 for non-bit addresses).
    pub bit: u8,
    /// Variable type implied by the address suffix.
    pub var_type: VarType,
}

impl Address {
    /// Converts the address to a single-count [`Item`].
    pub fn item(self) -> Item {
        Item {
            area: self.area,
            db: self.db,
            start: self.start,
            bit: self.bit,
            var_type: self.var_type,
            count: 1,
        }
    }
}

/// A typed S7 item for read/write requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    /// Memory area.
    pub area: DataArea,
    /// Data block number (ignored for non-DB areas).
    pub db: u16,
    /// Start byte.
    pub start: u32,
    /// Bit within the start byte (only for `VarType::Bit`).
    pub bit: u8,
    /// Variable type.
    pub var_type: VarType,
    /// Number of elements.
    pub count: u16,
}

impl Item {
    /// Creates a single-count item.
    pub fn new(area: DataArea, db: u16, start: u32, var_type: VarType) -> Self {
        Self {
            area,
            db,
            start,
            bit: 0,
            var_type,
            count: 1,
        }
    }

    /// Creates a bit item.
    pub fn bit(area: DataArea, db: u16, start: u32, bit: u8) -> Result<Self> {
        if bit > 7 {
            return Err(Error::InvalidArgument("bit must be 0..=7".into()));
        }
        Ok(Self {
            area,
            db,
            start,
            bit,
            var_type: VarType::Bit,
            count: 1,
        })
    }

    /// Sets the element count.
    pub fn with_count(mut self, count: u16) -> Self {
        self.count = count;
        self
    }

    /// Sets the bit number and switches the type to `Bit`.
    pub fn with_bit(mut self, bit: u8) -> Result<Self> {
        if bit > 7 {
            return Err(Error::InvalidArgument("bit must be 0..=7".into()));
        }
        self.bit = bit;
        self.var_type = VarType::Bit;
        Ok(self)
    }

    /// Overrides the variable type (for example `DBW` address read as `Real`
    /// by using a DWord-sized slice would be wrong; use a `DWord` item).
    pub fn with_var_type(mut self, var_type: VarType) -> Self {
        self.var_type = var_type;
        self
    }

    /// Builds an item from an address string (`DB1.DBW0`, `M10.0`, ...).
    pub fn from_address(address: &str) -> Result<Self> {
        Ok(parse_address(address)?.item())
    }

    /// Number of bytes covered by this item.
    pub fn byte_len(&self) -> usize {
        self.var_type.byte_len(self.count)
    }
}

/// Parses an S7 address string (case-insensitive).
///
/// Supported forms:
/// * `DB1.DBX0.0`, `DB1.DBB0`, `DB1.DBW0`, `DB1.DBD0`
/// * `IB0`, `IW0`, `ID0` (also `EB`/`EW`/`ED`)
/// * `QB0`, `QW0`, `QD0` (also `AB`/`AW`/`AD`, `OB`/`OW`/`OD`)
/// * `MB0`, `MW0`, `MD0`
/// * `I0.0`, `Q0.0`, `M0.0` (also `E`, `A`, `O` bit prefixes)
/// * `T5`, `C7` (also `Z7`)
pub fn parse_address(address: &str) -> Result<Address> {
    let text = address.trim().to_ascii_uppercase();
    if text.is_empty() {
        return Err(Error::InvalidAddress("empty address".into()));
    }

    if let Some(rest) = text.strip_prefix("DB") {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() < 2 {
            return Err(Error::InvalidAddress(format!(
                "DB address needs a type suffix: {address}"
            )));
        }
        let db = parse_number(parts[0], "DB number")?;
        if db > 65_535 {
            return Err(Error::InvalidAddress("DB number exceeds 65535".into()));
        }
        let spec = parts[1];
        if spec.len() < 4 {
            return Err(Error::InvalidAddress(format!(
                "invalid DB member specifier: {spec}"
            )));
        }
        let (suffix, number) = spec.split_at(3);
        let start = parse_number(number, "start byte")?;
        let mut bit = 0u8;
        let var_type = match suffix {
            "DBX" => {
                let bit_text = parts.get(2).ok_or_else(|| {
                    Error::InvalidAddress("DBX address needs bit number (DB1.DBX0.0)".into())
                })?;
                let parsed = parse_number(bit_text, "bit")?;
                if parsed > 7 {
                    return Err(Error::InvalidAddress("bit must be 0..=7".into()));
                }
                bit = parsed as u8;
                VarType::Bit
            }
            "DBB" => VarType::Byte,
            "DBW" => VarType::Word,
            "DBD" => VarType::DWord,
            _ => {
                return Err(Error::InvalidAddress(format!(
                    "unknown DB member specifier: {suffix}"
                )))
            }
        };
        validate_start(start)?;
        return Ok(Address {
            area: DataArea::DataBlock,
            db: db as u16,
            start,
            bit,
            var_type,
        });
    }

    if text.len() >= 3 {
        let (prefix, rest) = text.split_at(2);
        let area = match prefix {
            "IB" | "EB" => Some((DataArea::Input, VarType::Byte)),
            "IW" | "EW" => Some((DataArea::Input, VarType::Word)),
            "ID" | "ED" => Some((DataArea::Input, VarType::DWord)),
            "QB" | "AB" | "OB" => Some((DataArea::Output, VarType::Byte)),
            "QW" | "AW" | "OW" => Some((DataArea::Output, VarType::Word)),
            "QD" | "AD" | "OD" => Some((DataArea::Output, VarType::DWord)),
            "MB" => Some((DataArea::Memory, VarType::Byte)),
            "MW" => Some((DataArea::Memory, VarType::Word)),
            "MD" => Some((DataArea::Memory, VarType::DWord)),
            _ => None,
        };
        if let Some((area, var_type)) = area {
            let start = parse_number(rest, "start byte")?;
            validate_start(start)?;
            return Ok(Address {
                area,
                db: 0,
                start,
                bit: 0,
                var_type,
            });
        }
    }

    let first = text.as_bytes()[0] as char;
    let rest = &text[1..];
    match first {
        'I' | 'E' | 'Q' | 'A' | 'O' | 'M' => {
            let (start_text, bit_text) = rest.split_once('.').ok_or_else(|| {
                Error::InvalidAddress(format!("bit address needs a dot: {address}"))
            })?;
            let start = parse_number(start_text, "start byte")?;
            let bit = parse_number(bit_text, "bit")?;
            if bit > 7 {
                return Err(Error::InvalidAddress("bit must be 0..=7".into()));
            }
            validate_start(start)?;
            let area = match first {
                'I' | 'E' => DataArea::Input,
                'Q' | 'A' | 'O' => DataArea::Output,
                _ => DataArea::Memory,
            };
            Ok(Address {
                area,
                db: 0,
                start,
                bit: bit as u8,
                var_type: VarType::Bit,
            })
        }
        'T' => {
            let index = parse_number(rest, "timer number")?;
            if index > 65_535 {
                return Err(Error::InvalidAddress("timer number exceeds 65535".into()));
            }
            Ok(Address {
                area: DataArea::Timer,
                db: 0,
                start: index,
                bit: 0,
                var_type: VarType::Timer,
            })
        }
        'C' | 'Z' => {
            let index = parse_number(rest, "counter number")?;
            if index > 65_535 {
                return Err(Error::InvalidAddress("counter number exceeds 65535".into()));
            }
            Ok(Address {
                area: DataArea::Counter,
                db: 0,
                start: index,
                bit: 0,
                var_type: VarType::Counter,
            })
        }
        _ => Err(Error::InvalidAddress(format!(
            "unsupported S7 address: {address}"
        ))),
    }
}

fn parse_number(text: &str, what: &str) -> Result<u32> {
    if text.is_empty() {
        return Err(Error::InvalidAddress(format!("missing {what}")));
    }
    text.parse::<u32>()
        .map_err(|_| Error::InvalidAddress(format!("invalid {what}: {text}")))
}

fn validate_start(start: u32) -> Result<()> {
    // 24-bit bit address: byte addresses up to 2,097,151.
    if start > 0x1F_FFFF {
        return Err(Error::InvalidAddress(format!(
            "start byte {start} exceeds the S7 address space"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_db_addresses() {
        let address = parse_address("DB1.DBX0.3").unwrap();
        assert_eq!(address.area, DataArea::DataBlock);
        assert_eq!(address.db, 1);
        assert_eq!(address.start, 0);
        assert_eq!(address.bit, 3);
        assert_eq!(address.var_type, VarType::Bit);

        let address = parse_address("db20.dbd200").unwrap();
        assert_eq!(address.db, 20);
        assert_eq!(address.start, 200);
        assert_eq!(address.var_type, VarType::DWord);
    }

    #[test]
    fn parses_areas_and_bits() {
        assert_eq!(parse_address("MB10").unwrap().area, DataArea::Memory);
        assert_eq!(parse_address("IW4").unwrap().var_type, VarType::Word);
        assert_eq!(parse_address("QD8").unwrap().area, DataArea::Output);
        let bit = parse_address("M10.7").unwrap();
        assert_eq!(bit.bit, 7);
        assert_eq!(bit.var_type, VarType::Bit);
        let timer = parse_address("T45").unwrap();
        assert_eq!(timer.area, DataArea::Timer);
        assert_eq!(timer.var_type, VarType::Timer);
        assert_eq!(parse_address("Z7").unwrap().area, DataArea::Counter);
    }

    #[test]
    fn rejects_bad_addresses() {
        assert!(parse_address("DB1").is_err());
        assert!(parse_address("DB1.DBX0.8").is_err());
        assert!(parse_address("M10").is_err());
        assert!(parse_address("XYZ").is_err());
    }

    #[test]
    fn item_from_address() {
        let item = Item::from_address("DB1.DBW0").unwrap();
        assert_eq!(item.byte_len(), 2);
    }
}
