//! S7 data types, value encoding and decoding.

use crate::error::{Error, Result};

/// Type of a variable as seen by S7.Net (`VarType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarType {
    /// Single bit (bool).
    Bit,
    /// Unsigned 8-bit byte.
    Byte,
    /// Unsigned 16-bit word.
    Word,
    /// Unsigned 32-bit double word.
    DWord,
    /// Signed 16-bit integer.
    Int,
    /// Signed 32-bit double integer.
    DInt,
    /// 32-bit IEEE-754 real.
    Real,
    /// 64-bit IEEE-754 lreal (S7-1500).
    LReal,
    /// C-style character array (fixed length).
    String,
    /// S7 STRING with a 2-byte capacity/length header.
    S7String,
    /// S7 WSTRING with a 4-byte capacity/length header (UTF-16).
    S7WString,
    /// S5 timer value (S5TIME).
    Timer,
    /// S7 counter.
    Counter,
    /// Legacy 8-byte BCD DATE_AND_TIME.
    DateTime,
    /// IEC date (days since 1990-01-01).
    Date,
    /// 12-byte DTL (S7-1500).
    DateTimeLong,
    /// S7 TIME (signed 32-bit milliseconds).
    Time,
}

impl VarType {
    /// Number of bytes occupied by `count` values of this type.
    pub fn byte_len(self, count: u16) -> usize {
        let count = usize::from(count);
        match self {
            Self::Bit => (count + 7) / 8,
            Self::Byte | Self::String => count.max(1),
            Self::S7String => (count + 2 + 1) & !1,
            Self::S7WString => 4 + count * 2,
            Self::Word | Self::Int | Self::Timer | Self::Counter | Self::Date => count * 2,
            Self::DWord | Self::DInt | Self::Real | Self::Time => count * 4,
            Self::LReal | Self::DateTime => count * 8,
            Self::DateTimeLong => count * 12,
        }
    }

    /// Returns whether this is a bit type.
    pub fn is_bit(self) -> bool {
        matches!(self, Self::Bit)
    }
}

/// Legacy S7 DATE_AND_TIME (8 BCD bytes, 1990..2089).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S7DateTime {
    /// Year (1990..=2089).
    pub year: u16,
    /// Month (1..=12).
    pub month: u8,
    /// Day (1..=31).
    pub day: u8,
    /// Hour (0..=23).
    pub hour: u8,
    /// Minute (0..=59).
    pub minute: u8,
    /// Second (0..=59).
    pub second: u8,
    /// Millisecond (0..=999).
    pub millisecond: u16,
    /// Day of week, 1 = Sunday .. 7 = Saturday.
    pub weekday: u8,
}

impl S7DateTime {
    /// Parses 8 BCD bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 8 {
            return Err(Error::InvalidData("DATE_AND_TIME needs 8 bytes".into()));
        }
        let year = decode_bcd(bytes[0])?;
        let year = if year < 90 {
            2000 + u16::from(year)
        } else {
            1900 + u16::from(year)
        };
        let month = decode_bcd(bytes[1])?;
        let day = decode_bcd(bytes[2])?;
        let hour = decode_bcd(bytes[3])?;
        let minute = decode_bcd(bytes[4])?;
        let second = decode_bcd(bytes[5])?;
        let hundredths = decode_bcd(bytes[6])?;
        let tenth_ms = bytes[7] >> 4;
        let weekday = bytes[7] & 0x0F;

        if !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || hour > 23
            || minute > 59
            || second > 59
            || hundredths > 99
            || tenth_ms > 9
            || !(1..=7).contains(&weekday)
        {
            return Err(Error::InvalidData(
                "DATE_AND_TIME field out of range".into(),
            ));
        }

        Ok(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            millisecond: u16::from(hundredths) * 10 + u16::from(tenth_ms),
            weekday,
        })
    }

    /// Serializes to 8 BCD bytes.
    pub fn to_bytes(self) -> Result<[u8; 8]> {
        if !(1990..=2089).contains(&self.year)
            || !(1..=12).contains(&self.month)
            || !(1..=31).contains(&self.day)
            || self.hour > 23
            || self.minute > 59
            || self.second > 59
            || self.millisecond > 999
            || !(1..=7).contains(&self.weekday)
        {
            return Err(Error::InvalidData(
                "DATE_AND_TIME field out of range".into(),
            ));
        }
        let year = if self.year >= 2000 {
            (self.year - 2000) as u8
        } else {
            (self.year - 1900) as u8
        };
        Ok([
            encode_bcd(year),
            encode_bcd(self.month),
            encode_bcd(self.day),
            encode_bcd(self.hour),
            encode_bcd(self.minute),
            encode_bcd(self.second),
            encode_bcd((self.millisecond / 10) as u8),
            ((self.millisecond % 10) as u8) << 4 | self.weekday,
        ])
    }
}

impl std::fmt::Display for S7DateTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millisecond
        )
    }
}

/// S7 DTL (12-byte date and time with nanoseconds, S7-1500).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dtl {
    /// Year (1970..=2262).
    pub year: u16,
    /// Month (1..=12).
    pub month: u8,
    /// Day (1..=31).
    pub day: u8,
    /// Day of week, 1 = Sunday .. 7 = Saturday.
    pub weekday: u8,
    /// Hour (0..=23).
    pub hour: u8,
    /// Minute (0..=59).
    pub minute: u8,
    /// Second (0..=59).
    pub second: u8,
    /// Nanoseconds (0..=999_999_999).
    pub nanosecond: u32,
}

impl Dtl {
    /// Parses the 12-byte DTL representation.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 12 {
            return Err(Error::InvalidData("DTL needs 12 bytes".into()));
        }
        let year = u16::from_be_bytes([bytes[0], bytes[1]]);
        let nanosecond = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if !(1970..=2262).contains(&year)
            || !(1..=12).contains(&bytes[2])
            || !(1..=31).contains(&bytes[3])
            || !(1..=7).contains(&bytes[4])
            || bytes[5] > 23
            || bytes[6] > 59
            || bytes[7] > 59
            || nanosecond > 999_999_999
        {
            return Err(Error::InvalidData("DTL field out of range".into()));
        }
        Ok(Self {
            year,
            month: bytes[2],
            day: bytes[3],
            weekday: bytes[4],
            hour: bytes[5],
            minute: bytes[6],
            second: bytes[7],
            nanosecond,
        })
    }

    /// Serializes to 12 bytes.
    pub fn to_bytes(self) -> Result<[u8; 12]> {
        if !(1970..=2262).contains(&self.year)
            || !(1..=12).contains(&self.month)
            || !(1..=31).contains(&self.day)
            || !(1..=7).contains(&self.weekday)
            || self.hour > 23
            || self.minute > 59
            || self.second > 59
            || self.nanosecond > 999_999_999
        {
            return Err(Error::InvalidData("DTL field out of range".into()));
        }
        let mut bytes = [0u8; 12];
        bytes[0..2].copy_from_slice(&self.year.to_be_bytes());
        bytes[2] = self.month;
        bytes[3] = self.day;
        bytes[4] = self.weekday;
        bytes[5] = self.hour;
        bytes[6] = self.minute;
        bytes[7] = self.second;
        bytes[8..12].copy_from_slice(&self.nanosecond.to_be_bytes());
        Ok(bytes)
    }
}

impl std::fmt::Display for Dtl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:09}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.nanosecond
        )
    }
}

/// IEC DATE (days since 1990-01-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct S7Date {
    /// Days since 1990-01-01.
    pub days_since_1990: u16,
}

const DAYS_1990_01_01: i64 = 7_305;

impl S7Date {
    /// Builds a date from a calendar date.
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Result<Self> {
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return Err(Error::InvalidArgument("invalid calendar date".into()));
        }
        let days = days_from_civil(year, month, day) - DAYS_1990_01_01;
        if !(0..=65_535).contains(&days) {
            return Err(Error::InvalidArgument(
                "date outside the IEC date range (1990-01-01..2169-06-06)".into(),
            ));
        }
        Ok(Self {
            days_since_1990: days as u16,
        })
    }

    /// Returns `(year, month, day)`.
    pub fn to_ymd(self) -> (i32, u32, u32) {
        civil_from_days(DAYS_1990_01_01 + i64::from(self.days_since_1990))
    }

    /// Parses 2 big-endian bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 2 {
            return Err(Error::InvalidData("DATE needs 2 bytes".into()));
        }
        Ok(Self {
            days_since_1990: u16::from_be_bytes([bytes[0], bytes[1]]),
        })
    }

    /// Serializes to 2 big-endian bytes.
    pub fn to_bytes(self) -> [u8; 2] {
        self.days_since_1990.to_be_bytes()
    }
}

impl std::fmt::Display for S7Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (year, month, day) = self.to_ymd();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

/// S5TIME value decoded to milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct S5Time {
    /// Value in milliseconds.
    pub milliseconds: f64,
}

impl S5Time {
    /// Decodes the two S5TIME bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 2 {
            return Err(Error::InvalidData("S5TIME needs 2 bytes".into()));
        }
        let hundreds = u32::from(bytes[0] & 0x0F);
        let tens = u32::from(bytes[1] >> 4);
        let units = u32::from(bytes[1] & 0x0F);
        if hundreds > 9 || tens > 9 || units > 9 {
            return Err(Error::InvalidData("invalid S5TIME BCD digits".into()));
        }
        let base = (bytes[0] >> 4) & 0x03;
        let factor = [10.0, 100.0, 1_000.0, 10_000.0][usize::from(base)];
        let value = f64::from(hundreds * 100 + tens * 10 + units);
        Ok(Self {
            milliseconds: value * factor,
        })
    }

    /// Encodes to S5TIME bytes, choosing the coarsest time base that fits.
    pub fn to_bytes(self) -> Result<[u8; 2]> {
        if !self.milliseconds.is_finite()
            || self.milliseconds < 0.0
            || self.milliseconds > 9_990_000.0
        {
            return Err(Error::InvalidArgument(
                "S5TIME must be within 0..=9,990,000 ms".into(),
            ));
        }
        for (base_code, factor) in [10.0f64, 100.0, 1_000.0, 10_000.0].into_iter().enumerate() {
            let value = (self.milliseconds / factor).round();
            if value <= 999.0 {
                let value = value as u16;
                let base_code = base_code as u8;
                let hundreds = (value / 100) as u8;
                let tens = ((value % 100) / 10) as u8;
                let units = (value % 10) as u8;
                return Ok([(base_code << 4) | hundreds, (tens << 4) | units]);
            }
        }
        Err(Error::InvalidArgument("S5TIME out of range".into()))
    }
}

impl std::fmt::Display for S5Time {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ms", self.milliseconds)
    }
}

/// A decoded S7 value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Single bit.
    Bool(bool),
    /// Multiple bits (LSB first).
    Bits(Vec<bool>),
    /// Unsigned byte.
    U8(u8),
    /// Raw bytes.
    Bytes(Vec<u8>),
    /// Unsigned word.
    U16(u16),
    /// Multiple words.
    Words(Vec<u16>),
    /// Signed integer.
    I16(i16),
    /// Multiple integers.
    Ints(Vec<i16>),
    /// Unsigned double word.
    U32(u32),
    /// Multiple double words.
    DWords(Vec<u32>),
    /// Signed double integer.
    I32(i32),
    /// Multiple double integers.
    DInts(Vec<i32>),
    /// 32-bit real.
    F32(f32),
    /// Multiple reals.
    Reals(Vec<f32>),
    /// 64-bit lreal.
    F64(f64),
    /// Multiple lreals.
    LReals(Vec<f64>),
    /// C-style string.
    String(String),
    /// S7 STRING value.
    S7String(String),
    /// S7 WSTRING value.
    WString(String),
    /// Legacy DATE_AND_TIME.
    DateTime(S7DateTime),
    /// Multiple DATE_AND_TIME values.
    DateTimes(Vec<S7DateTime>),
    /// IEC date.
    Date(S7Date),
    /// Multiple IEC dates.
    Dates(Vec<S7Date>),
    /// S7 TIME in milliseconds.
    Time(i32),
    /// Multiple S7 TIME values.
    Times(Vec<i32>),
    /// DTL.
    Dtl(Dtl),
    /// Multiple DTL values.
    Dtls(Vec<Dtl>),
    /// S5 timer.
    Timer(S5Time),
    /// Multiple S5 timers.
    Timers(Vec<S5Time>),
    /// Counter.
    Counter(u16),
    /// Multiple counters.
    Counters(Vec<u16>),
}

impl Value {
    /// Returns the boolean value, if this is a `Bool`.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the word value, if this is a `U16`.
    pub fn as_u16(&self) -> Option<u16> {
        match self {
            Self::U16(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the integer value, if this is an `I16`.
    pub fn as_i16(&self) -> Option<i16> {
        match self {
            Self::I16(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the dword value, if this is a `U32`.
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Self::U32(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the dint value, if this is an `I32`.
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::I32(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the real value, if this is an `F32`.
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::F32(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the lreal value, if this is an `F64`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::F64(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns raw bytes, if this is a `Bytes`.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the text, if this is a string value.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) | Self::S7String(value) | Self::WString(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the timestamp, if this is a `DateTime`.
    pub fn as_date_time(&self) -> Option<S7DateTime> {
        match self {
            Self::DateTime(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the DTL value, if this is a `Dtl`.
    pub fn as_dtl(&self) -> Option<Dtl> {
        match self {
            Self::Dtl(value) => Some(*value),
            _ => None,
        }
    }
}

/// Decodes raw bytes into a [`Value`].
pub(crate) fn decode_value(var_type: VarType, count: u16, bit: u8, bytes: &[u8]) -> Result<Value> {
    let count_usize = usize::from(count);
    let needed = var_type.byte_len(count);
    if bytes.len() < needed {
        return Err(Error::InvalidData(format!(
            "{var_type:?} with count {count} needs {needed} bytes, got {}",
            bytes.len()
        )));
    }
    let bytes = &bytes[..needed];

    Ok(match var_type {
        VarType::Bit => {
            if count == 1 {
                if bit > 7 {
                    return Err(Error::InvalidArgument("bit must be 0..=7".into()));
                }
                Value::Bool(bytes[0] & (1 << bit) != 0)
            } else {
                let mut bits = Vec::with_capacity(count_usize);
                for index in 0..count_usize {
                    bits.push(bytes[index / 8] & (1 << (index % 8)) != 0);
                }
                Value::Bits(bits)
            }
        }
        VarType::Byte => {
            if count == 1 {
                Value::U8(bytes[0])
            } else {
                Value::Bytes(bytes.to_vec())
            }
        }
        VarType::Word => {
            if count == 1 {
                Value::U16(be_u16(bytes))
            } else {
                Value::Words((0..count_usize).map(|i| be_u16(&bytes[i * 2..])).collect())
            }
        }
        VarType::Int => {
            if count == 1 {
                Value::I16(be_u16(bytes) as i16)
            } else {
                Value::Ints(
                    (0..count_usize)
                        .map(|i| be_u16(&bytes[i * 2..]) as i16)
                        .collect(),
                )
            }
        }
        VarType::DWord => {
            if count == 1 {
                Value::U32(be_u32(bytes))
            } else {
                Value::DWords((0..count_usize).map(|i| be_u32(&bytes[i * 4..])).collect())
            }
        }
        VarType::DInt => {
            if count == 1 {
                Value::I32(be_u32(bytes) as i32)
            } else {
                Value::DInts(
                    (0..count_usize)
                        .map(|i| be_u32(&bytes[i * 4..]) as i32)
                        .collect(),
                )
            }
        }
        VarType::Real => {
            if count == 1 {
                Value::F32(f32::from_bits(be_u32(bytes)))
            } else {
                Value::Reals(
                    (0..count_usize)
                        .map(|i| f32::from_bits(be_u32(&bytes[i * 4..])))
                        .collect(),
                )
            }
        }
        VarType::LReal => {
            if count == 1 {
                Value::F64(f64::from_bits(be_u64(bytes)))
            } else {
                Value::LReals(
                    (0..count_usize)
                        .map(|i| f64::from_bits(be_u64(&bytes[i * 8..])))
                        .collect(),
                )
            }
        }
        VarType::String => Value::String(decode_c_string(bytes)),
        VarType::S7String => Value::S7String(decode_s7_string(bytes)?),
        VarType::S7WString => Value::WString(decode_wstring(bytes)?),
        VarType::Timer => {
            if count == 1 {
                Value::Timer(S5Time::from_bytes(bytes)?)
            } else {
                Value::Timers(
                    (0..count_usize)
                        .map(|i| S5Time::from_bytes(&bytes[i * 2..]))
                        .collect::<Result<Vec<_>>>()?,
                )
            }
        }
        VarType::Counter => {
            if count == 1 {
                Value::Counter(be_u16(bytes))
            } else {
                Value::Counters((0..count_usize).map(|i| be_u16(&bytes[i * 2..])).collect())
            }
        }
        VarType::DateTime => {
            if count == 1 {
                Value::DateTime(S7DateTime::from_bytes(bytes)?)
            } else {
                Value::DateTimes(
                    (0..count_usize)
                        .map(|i| S7DateTime::from_bytes(&bytes[i * 8..]))
                        .collect::<Result<Vec<_>>>()?,
                )
            }
        }
        VarType::Date => {
            if count == 1 {
                Value::Date(S7Date::from_bytes(bytes)?)
            } else {
                Value::Dates(
                    (0..count_usize)
                        .map(|i| S7Date::from_bytes(&bytes[i * 2..]))
                        .collect::<Result<Vec<_>>>()?,
                )
            }
        }
        VarType::Time => {
            if count == 1 {
                Value::Time(be_u32(bytes) as i32)
            } else {
                Value::Times(
                    (0..count_usize)
                        .map(|i| be_u32(&bytes[i * 4..]) as i32)
                        .collect(),
                )
            }
        }
        VarType::DateTimeLong => {
            if count == 1 {
                Value::Dtl(Dtl::from_bytes(bytes)?)
            } else {
                Value::Dtls(
                    (0..count_usize)
                        .map(|i| Dtl::from_bytes(&bytes[i * 12..]))
                        .collect::<Result<Vec<_>>>()?,
                )
            }
        }
    })
}

/// Encodes a [`Value`] for the given type and count.
pub(crate) fn encode_value(var_type: VarType, count: u16, value: &Value) -> Result<Vec<u8>> {
    if let Value::Bytes(raw) = value {
        let needed = var_type.byte_len(count);
        if raw.len() == needed {
            return Ok(raw.clone());
        }
    }

    let count_usize = usize::from(count);
    let mut bytes = Vec::with_capacity(var_type.byte_len(count));

    match var_type {
        VarType::Bit => match value {
            Value::Bool(flag) => bytes.push(u8::from(*flag)),
            _ => return Err(type_mismatch("Bit", value)),
        },
        VarType::Byte => match value {
            Value::U8(byte) if count == 1 => bytes.push(*byte),
            Value::Bytes(raw) if raw.len() == count_usize => bytes.extend_from_slice(raw),
            _ => return Err(type_mismatch("Byte", value)),
        },
        VarType::Word => match value {
            Value::U16(word) if count == 1 => bytes.extend_from_slice(&word.to_be_bytes()),
            Value::Words(words) if words.len() == count_usize => {
                for word in words {
                    bytes.extend_from_slice(&word.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("Word", value)),
        },
        VarType::Int => match value {
            Value::I16(number) if count == 1 => bytes.extend_from_slice(&number.to_be_bytes()),
            Value::Ints(numbers) if numbers.len() == count_usize => {
                for number in numbers {
                    bytes.extend_from_slice(&number.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("Int", value)),
        },
        VarType::DWord => match value {
            Value::U32(word) if count == 1 => bytes.extend_from_slice(&word.to_be_bytes()),
            Value::DWords(words) if words.len() == count_usize => {
                for word in words {
                    bytes.extend_from_slice(&word.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("DWord", value)),
        },
        VarType::DInt => match value {
            Value::I32(number) if count == 1 => bytes.extend_from_slice(&number.to_be_bytes()),
            Value::DInts(numbers) if numbers.len() == count_usize => {
                for number in numbers {
                    bytes.extend_from_slice(&number.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("DInt", value)),
        },
        VarType::Real => match value {
            Value::F32(number) if count == 1 => bytes.extend_from_slice(&number.to_be_bytes()),
            Value::Reals(numbers) if numbers.len() == count_usize => {
                for number in numbers {
                    bytes.extend_from_slice(&number.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("Real", value)),
        },
        VarType::LReal => match value {
            Value::F64(number) if count == 1 => bytes.extend_from_slice(&number.to_be_bytes()),
            Value::LReals(numbers) if numbers.len() == count_usize => {
                for number in numbers {
                    bytes.extend_from_slice(&number.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("LReal", value)),
        },
        VarType::String => match value {
            Value::String(text) | Value::S7String(text) | Value::WString(text) => {
                bytes.extend_from_slice(&encode_c_string(text, count_usize));
            }
            _ => return Err(type_mismatch("String", value)),
        },
        VarType::S7String => match value {
            Value::String(text) | Value::S7String(text) | Value::WString(text) => {
                bytes.extend_from_slice(&encode_s7_string(text, count)?);
            }
            _ => return Err(type_mismatch("S7String", value)),
        },
        VarType::S7WString => match value {
            Value::String(text) | Value::S7String(text) | Value::WString(text) => {
                bytes.extend_from_slice(&encode_wstring(text, count)?);
            }
            _ => return Err(type_mismatch("S7WString", value)),
        },
        VarType::Timer => match value {
            Value::Timer(timer) if count == 1 => bytes.extend_from_slice(&timer.to_bytes()?),
            Value::Timers(timers) if timers.len() == count_usize => {
                for timer in timers {
                    bytes.extend_from_slice(&timer.to_bytes()?);
                }
            }
            _ => return Err(type_mismatch("Timer", value)),
        },
        VarType::Counter => match value {
            Value::Counter(counter) if count == 1 => {
                bytes.extend_from_slice(&counter.to_be_bytes());
            }
            Value::U16(counter) if count == 1 => bytes.extend_from_slice(&counter.to_be_bytes()),
            Value::Counters(counters) if counters.len() == count_usize => {
                for counter in counters {
                    bytes.extend_from_slice(&counter.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("Counter", value)),
        },
        VarType::DateTime => match value {
            Value::DateTime(date_time) if count == 1 => {
                bytes.extend_from_slice(&date_time.to_bytes()?);
            }
            Value::DateTimes(values) if values.len() == count_usize => {
                for value in values {
                    bytes.extend_from_slice(&value.to_bytes()?);
                }
            }
            _ => return Err(type_mismatch("DateTime", value)),
        },
        VarType::Date => match value {
            Value::Date(date) if count == 1 => bytes.extend_from_slice(&date.to_bytes()),
            Value::Dates(dates) if dates.len() == count_usize => {
                for date in dates {
                    bytes.extend_from_slice(&date.to_bytes());
                }
            }
            _ => return Err(type_mismatch("Date", value)),
        },
        VarType::Time => match value {
            Value::Time(milliseconds) if count == 1 => {
                bytes.extend_from_slice(&milliseconds.to_be_bytes());
            }
            Value::Times(values) if values.len() == count_usize => {
                for value in values {
                    bytes.extend_from_slice(&value.to_be_bytes());
                }
            }
            _ => return Err(type_mismatch("Time", value)),
        },
        VarType::DateTimeLong => match value {
            Value::Dtl(dtl) if count == 1 => bytes.extend_from_slice(&dtl.to_bytes()?),
            Value::Dtls(values) if values.len() == count_usize => {
                for value in values {
                    bytes.extend_from_slice(&value.to_bytes()?);
                }
            }
            _ => return Err(type_mismatch("DateTimeLong", value)),
        },
    }

    let expected = var_type.byte_len(count);
    if bytes.len() != expected {
        return Err(Error::InvalidData(format!(
            "encoded {var_type:?} has {} bytes, expected {expected}",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// Decodes a C-style, NUL-terminated string.
pub(crate) fn decode_c_string(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn encode_c_string(value: &str, length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; length];
    for (index, character) in value.chars().take(length).enumerate() {
        bytes[index] = if character.is_ascii() {
            character as u8
        } else {
            b'?'
        };
    }
    bytes
}

fn decode_s7_string(bytes: &[u8]) -> Result<String> {
    if bytes.len() < 2 {
        return Err(Error::InvalidData("S7 STRING header missing".into()));
    }
    let capacity = usize::from(bytes[0]);
    let length = usize::from(bytes[1]);
    if length > capacity || 2 + length > bytes.len() {
        return Err(Error::InvalidData("malformed S7 STRING".into()));
    }
    Ok(String::from_utf8_lossy(&bytes[2..2 + length]).into_owned())
}

fn encode_s7_string(value: &str, reserved: u16) -> Result<Vec<u8>> {
    if reserved > 254 {
        return Err(Error::InvalidArgument(
            "S7 STRING capacity must be <= 254".into(),
        ));
    }
    let text = value.as_bytes();
    if text.len() > usize::from(reserved) {
        return Err(Error::InvalidArgument(
            "string longer than the S7 STRING capacity".into(),
        ));
    }
    let mut bytes = vec![0u8; VarType::S7String.byte_len(reserved)];
    bytes[0] = reserved as u8;
    bytes[1] = text.len() as u8;
    for (target, source) in bytes[2..2 + text.len()].iter_mut().zip(text) {
        *target = if source.is_ascii() { *source } else { b'?' };
    }
    Ok(bytes)
}

fn decode_wstring(bytes: &[u8]) -> Result<String> {
    if bytes.len() < 4 {
        return Err(Error::InvalidData("S7 WSTRING header missing".into()));
    }
    let capacity = usize::from(u16::from_be_bytes([bytes[0], bytes[1]]));
    let length = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
    if length > capacity || 4 + length * 2 > bytes.len() {
        return Err(Error::InvalidData("malformed S7 WSTRING".into()));
    }
    let units: Vec<u16> = bytes[4..4 + length * 2]
        .chunks_exact(2)
        .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
        .collect();
    Ok(String::from_utf16_lossy(&units))
}

fn encode_wstring(value: &str, reserved: u16) -> Result<Vec<u8>> {
    if reserved > 16_382 {
        return Err(Error::InvalidArgument(
            "S7 WSTRING capacity must be <= 16382".into(),
        ));
    }
    let units: Vec<u16> = value.encode_utf16().collect();
    if units.len() > usize::from(reserved) {
        return Err(Error::InvalidArgument(
            "string longer than the S7 WSTRING capacity".into(),
        ));
    }
    let mut bytes = vec![0u8; 4 + usize::from(reserved) * 2];
    bytes[0..2].copy_from_slice(&reserved.to_be_bytes());
    bytes[2..4].copy_from_slice(&(units.len() as u16).to_be_bytes());
    for (index, unit) in units.iter().enumerate() {
        bytes[4 + index * 2..4 + index * 2 + 2].copy_from_slice(&unit.to_be_bytes());
    }
    Ok(bytes)
}

fn type_mismatch(expected: &str, value: &Value) -> Error {
    Error::InvalidData(format!("value {value:?} cannot be encoded as {expected}"))
}

fn decode_bcd(byte: u8) -> Result<u8> {
    let high = byte >> 4;
    let low = byte & 0x0F;
    if high > 9 || low > 9 {
        return Err(Error::InvalidData("invalid BCD digit".into()));
    }
    Ok(high * 10 + low)
}

fn encode_bcd(value: u8) -> u8 {
    (value / 10) << 4 | (value % 10)
}

fn be_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn be_u64(bytes: &[u8]) -> u64 {
    u64::from_be_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as u32;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    i64::from(era) * 146_097 + i64::from(day_of_era) - 719_468
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = (days - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era as i32 + era as i32 * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_time_roundtrip() {
        let value = S7DateTime {
            year: 2026,
            month: 11,
            day: 28,
            hour: 13,
            minute: 45,
            second: 30,
            millisecond: 120,
            weekday: 7,
        };
        let bytes = value.to_bytes().unwrap();
        assert_eq!(S7DateTime::from_bytes(&bytes).unwrap(), value);
        assert_eq!(bytes[0], 0x26);
        assert_eq!(
            S7DateTime::from_bytes(&bytes).unwrap().to_string(),
            "2026-11-28 13:45:30.120"
        );
    }

    #[test]
    fn dtl_roundtrip() {
        let value = Dtl {
            year: 2026,
            month: 11,
            day: 28,
            weekday: 7,
            hour: 13,
            minute: 45,
            second: 30,
            nanosecond: 123_456_789,
        };
        let bytes = value.to_bytes().unwrap();
        assert_eq!(Dtl::from_bytes(&bytes).unwrap(), value);
    }

    #[test]
    fn iec_date_roundtrip() {
        let start = S7Date::from_ymd(1990, 1, 1).unwrap();
        assert_eq!(start.days_since_1990, 0);
        assert_eq!(start.to_ymd(), (1990, 1, 1));
        let date = S7Date::from_ymd(2026, 11, 28).unwrap();
        assert_eq!(date.to_ymd(), (2026, 11, 28));
        assert_eq!(S7Date::from_bytes(&date.to_bytes()).unwrap(), date);
    }

    #[test]
    fn s5time_roundtrip() {
        let decoded = S5Time::from_bytes(&[0x01, 0x23]).unwrap();
        assert!((decoded.milliseconds - 1_230.0).abs() < f64::EPSILON);
        assert_eq!(decoded.to_bytes().unwrap(), [0x01, 0x23]);
    }

    #[test]
    fn coil_bits_decode_lsb_first() {
        let value = decode_value(VarType::Bit, 9, 0, &[0b1000_1101, 0b0000_0001]).unwrap();
        assert_eq!(
            value,
            Value::Bits(vec![
                true, false, true, true, false, false, false, true, true
            ])
        );
    }

    #[test]
    fn strings_roundtrip() {
        let raw = encode_s7_string("hello", 10).unwrap();
        assert_eq!(decode_s7_string(&raw).unwrap(), "hello");
        let raw = encode_wstring("温度", 8).unwrap();
        assert_eq!(decode_wstring(&raw).unwrap(), "温度");
        assert_eq!(decode_c_string(b"abc\0def"), "abc");
    }

    #[test]
    fn value_encode_decode_words() {
        let bytes = encode_value(VarType::Word, 2, &Value::Words(vec![1, 2])).unwrap();
        assert_eq!(bytes, vec![0, 1, 0, 2]);
        assert_eq!(
            decode_value(VarType::Word, 2, 0, &bytes).unwrap(),
            Value::Words(vec![1, 2])
        );
    }
}
