//! A synchronous Rust rewrite of the [NModbus](https://github.com/NModbus/NModbus) API.
//!
//! Supports Modbus TCP and Modbus RTU, master (client) and slave (server),
//! covering the function codes NModbus exposes plus the classic diagnostic,
//! mask-write, FIFO and device-identification functions.
//!
//! # Quick start (TCP)
//!
//! ```no_run
//! use nmodbus_rs::{MemoryStore, ModbusClient, Slave, TcpSlaveServer, TcpTransport};
//!
//! let mut store = MemoryStore::new();
//! store.holding_registers_mut()[0] = 42;
//!
//! let mut server = TcpSlaveServer::bind("127.0.0.1:1502").unwrap();
//! server.add_slave(Slave::new(1, store));
//! std::thread::spawn(move || server.serve().unwrap());
//!
//! let transport = TcpTransport::connect("127.0.0.1:1502").unwrap();
//! let mut master = ModbusClient::new(transport);
//! assert_eq!(master.read_holding_registers(1, 0, 1).unwrap(), vec![42]);
//! ```
//!
//! # Design notes
//!
//! * All request PDUs are built in a 253-byte stack buffer; the response is
//!   decoded straight into caller-provided slices by the `*_into` methods.
//! * The RTU transport infers response length from the function code, performs
//!   one `read_exact`-style batch read per frame and validates CRC-16/MODBUS.
//! * The TCP transport uses one MBAP frame per transaction and verifies the
//!   transaction id, protocol id and unit id.
//! * The slave/server path uses no heap allocation per request.
//!
//! This crate is `#![forbid(unsafe_code)]`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod client;
pub mod error;
pub mod protocol;
pub mod server;
pub mod transport;

pub use client::ModbusClient;
pub use error::{Error, ExceptionCode, Result};
pub use protocol::{function, limits, DeviceIdCategory};
pub use server::{
    CustomPduHandler, DataStore, MemoryStore, RtuSlaveServer, ShutdownHandle, Slave, SlaveCounters,
    TcpSlaveServer,
};
#[cfg(feature = "serial")]
pub use transport::{open_serial, open_serial_with_timeout};
pub use transport::{ClientTransport, RtuTransport, TcpTransport};
