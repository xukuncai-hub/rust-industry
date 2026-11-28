//! A focused Rust implementation of PROFINET (industrial Ethernet).
//!
//! Implemented in this crate:
//! * Ethernet II framing with optional 802.1Q VLAN tags
//! * DCP Identify (discovery), DCP Set (name of station, IP parameters,
//!   control start/stop/signal), DCP Identify responses
//! * RT Class 1 cyclic IO frames (frame id, IO data + IOPS statuses, cycle
//!   counter, data status, transfer status) with a stable IOPS/data status model
//! * An in-process PROFINET IO device and a simulated IO controller, plus an
//!   in-memory L2 bus for tests/demos
//! * Optional raw socket transport (`raw` feature) for use on a real NIC
//!
//! Not implemented yet (documented as next stages): PROFINET RPC/CM connect
//! (`Connect.req`, parameter end, application ready), alarms, LLDP, GSD
//! parsing, RT Class 2/3, IRT and redundancy. Without the RPC connection
//! establishment, cyclic RT frames are only exchanged with the simulated
//! controller (or another implementation that configures the AR out of band).
//!
//! # Example (in-memory)
//!
//! ```no_run
//! use profinet_rs::{ArConfig, Controller, Device, DeviceIdentity, IoModule, MacAddr};
//!
//! let controller_mac = MacAddr::new([0x02, 0, 0, 0, 0, 1]);
//! let device_mac = MacAddr::new([0x02, 0, 0, 0, 0, 2]);
//! let ar = ArConfig {
//!     input_frame_id: 0x8000,
//!     output_frame_id: 0x8001,
//!     modules: vec![IoModule {
//!         slot: 1,
//!         subslot: 1,
//!         input_len: 4,
//!         output_len: 4,
//!     }],
//! };
//!
//! let mut device = Device::new(
//!     device_mac,
//!     DeviceIdentity::new("rust-pn-device"),
//!     ar.clone(),
//! );
//! device.set_input(1, 1, &[1, 2, 3, 4]).unwrap();
//! let mut controller = Controller::new(controller_mac, ar);
//! controller.set_device_mac(device_mac);
//! controller.set_output(1, 1, &[9, 8, 7, 6]).unwrap();
//!
//! let output_frame = controller.build_output_frame().unwrap();
//! device.handle_frame(&output_frame).unwrap();
//! assert_eq!(device.output(1, 1), Some(&[9u8, 8, 7, 6][..]));
//!
//! let input_frame = device.build_input_frame().unwrap().unwrap();
//! controller.handle_input_frame(&input_frame).unwrap();
//! assert_eq!(controller.input(1, 1), Some(&[1u8, 2, 3, 4][..]));
//! ```
//!
//! This crate only uses `unsafe` for the optional raw socket transport.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod bus;
pub mod controller;
pub mod dcp;
pub mod device;
pub mod error;
pub mod eth;
mod io_state;
#[cfg(feature = "raw")]
pub mod raw;
pub mod rt;

pub use controller::{Controller, DiscoveredDevice};
pub use dcp::{DeviceIdentity, SetResult};
pub use device::Device;
pub use error::{Error, Result};
pub use eth::{EthernetFrame, MacAddr};
pub use rt::{ArConfig, IoModule, RtFrame, DATA_STATUS_OK, IOPS_BAD, IOPS_GOOD};
