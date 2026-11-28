//! A synchronous Rust rewrite of the [S7.Net](https://github.com/S7NetPlus/s7netplus)
//! API: a client for Siemens S7 PLCs (S7-300/400/1200/1500) over ISO-on-TCP.
//!
//! It implements the COTP connection handshake, S7 communication setup (PDU
//! negotiation), and read/write of DB, input, output, memory, timer and
//! counter areas, including multi-variable requests and the S7 data types
//! used by S7.Net.
//!
//! # Quick start
//!
//! ```no_run
//! use s7_rs::{DataArea, Plc, VarType};
//!
//! let mut plc = Plc::new("192.168.0.10", 0, 1)?;
//! plc.open()?;
//! let value = plc.read(DataArea::DataBlock, 1, 0, VarType::Word, 1)?;
//! println!("DB1.DBW0 = {value:?}");
//! plc.write(DataArea::DataBlock, 1, 2, VarType::Real, s7_rs::Value::F32(3.5))?;
//! # Ok::<(), s7_rs::Error>(())
//! ```
//!
//! S7-1200/1500 require "Permit access with PUT/GET" in the CPU protection
//! settings; S7-300/400 usually use rack 0, slot 2 (S7-1200/1500: rack 0,
//! slot 1 or as configured).
//!
//! This crate is `#![forbid(unsafe_code)]` and has no mandatory dependencies.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod address;
pub mod client;
pub mod error;
mod protocol;
pub mod sim;
pub mod types;

pub use address::{parse_address, Address, DataArea, Item};
pub use client::{CpuType, Plc, Tsap, WriteItem};
pub use error::{Error, Result, RwErrorCode};
pub use sim::{MemoryHandle, S7Server, ShutdownHandle};
pub use types::{Dtl, S5Time, S7Date, S7DateTime, Value, VarType};
