//! RT Class 1 cyclic IO framing and application relation configuration.

use crate::error::{Error, Result};

/// Data status bit: primary (1 = primary, 0 = backup).
pub const DATA_STATUS_PRIMARY: u8 = 0x01;
/// Data status bit: redundancy.
pub const DATA_STATUS_REDUNDANCY: u8 = 0x02;
/// Data status bit: data valid.
pub const DATA_STATUS_DATA_VALID: u8 = 0x04;
/// Data status bit: provider state.
pub const DATA_STATUS_PROVIDER_STATE: u8 = 0x10;
/// Data status bit: station problem indicator (set in the normal state).
pub const DATA_STATUS_STATION_PROBLEM: u8 = 0x20;
/// Data status used by a healthy primary device/provider.
pub const DATA_STATUS_OK: u8 =
    DATA_STATUS_PRIMARY | DATA_STATUS_DATA_VALID | DATA_STATUS_STATION_PROBLEM;

/// Provider status: good.
pub const IOPS_GOOD: u8 = 0x80;
/// Provider status: bad.
pub const IOPS_BAD: u8 = 0x00;

/// One configured IO submodule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IoModule {
    /// Slot.
    pub slot: u16,
    /// Subslot.
    pub subslot: u16,
    /// Input data length in bytes (device -> controller).
    pub input_len: u16,
    /// Output data length in bytes (controller -> device).
    pub output_len: u16,
}

/// Application relation (AR) configuration needed for cyclic RT exchange.
///
/// Real PROFINET learns this from the RPC Connect request. This crate takes it
/// out of band and uses it in both the device and the simulated controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArConfig {
    /// FrameID used by the device-to-controller (input) frames.
    pub input_frame_id: u16,
    /// FrameID used by the controller-to-device (output) frames.
    pub output_frame_id: u16,
    /// Submodules in frame order.
    pub modules: Vec<IoModule>,
}

impl ArConfig {
    /// Validates frame IDs and module definitions.
    pub fn validate(&self) -> Result<()> {
        if self.input_frame_id == 0 || self.output_frame_id == 0 {
            return Err(Error::Config("frame IDs must be non-zero".into()));
        }
        if self.input_frame_id == self.output_frame_id {
            return Err(Error::Config(
                "input and output frame IDs must differ".into(),
            ));
        }
        if self.modules.is_empty() {
            return Err(Error::Config("AR needs at least one submodule".into()));
        }
        for (index, module) in self.modules.iter().enumerate() {
            if module.input_len == 0 && module.output_len == 0 {
                return Err(Error::Config(format!(
                    "submodule {index} has neither input nor output data"
                )));
            }
            for other in &self.modules[index + 1..] {
                if other.slot == module.slot && other.subslot == module.subslot {
                    return Err(Error::Config("duplicate slot/subslot in AR".into()));
                }
            }
        }
        Ok(())
    }
}

/// An RT cyclic frame (FrameID, IO data, cycle counter, status bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtFrame {
    /// FrameID.
    pub frame_id: u16,
    /// IO data (application data and status bytes, layout from the AR).
    pub io_data: Vec<u8>,
    /// Cycle counter.
    pub cycle: u16,
    /// Data status.
    pub data_status: u8,
    /// Transfer status.
    pub transfer_status: u8,
}

impl RtFrame {
    /// Serializes the RT payload (`FrameID | IO data | cycle | status | transfer`).
    pub fn encode(&self) -> Vec<u8> {
        let mut payload = Vec::with_capacity(2 + self.io_data.len() + 4);
        payload.extend_from_slice(&self.frame_id.to_be_bytes());
        payload.extend_from_slice(&self.io_data);
        payload.extend_from_slice(&self.cycle.to_be_bytes());
        payload.push(self.data_status);
        payload.push(self.transfer_status);
        payload
    }

    /// Parses an RT payload.
    pub fn parse(payload: &[u8]) -> Result<Self> {
        if payload.len() < 6 {
            return Err(Error::Rt("RT frame too short".into()));
        }
        let frame_id = u16::from_be_bytes([payload[0], payload[1]]);
        let status_position = payload.len() - 4;
        let cycle = u16::from_be_bytes([payload[status_position], payload[status_position + 1]]);
        Ok(Self {
            frame_id,
            io_data: payload[2..status_position].to_vec(),
            cycle,
            data_status: payload[status_position + 2],
            transfer_status: payload[status_position + 3],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rt_frame_roundtrip() {
        let frame = RtFrame {
            frame_id: 0x8000,
            io_data: vec![1, 2, 3, 0x80],
            cycle: 0x1234,
            data_status: DATA_STATUS_OK,
            transfer_status: 0,
        };
        let payload = frame.encode();
        assert_eq!(&payload[..2], &[0x80, 0x00]);
        assert_eq!(RtFrame::parse(&payload).unwrap(), frame);
    }

    #[test]
    fn ar_validation() {
        let good = ArConfig {
            input_frame_id: 0x8000,
            output_frame_id: 0x8001,
            modules: vec![IoModule {
                slot: 1,
                subslot: 1,
                input_len: 4,
                output_len: 2,
            }],
        };
        assert!(good.validate().is_ok());

        let duplicate = ArConfig {
            modules: vec![
                IoModule {
                    slot: 1,
                    subslot: 1,
                    input_len: 1,
                    output_len: 0,
                },
                IoModule {
                    slot: 1,
                    subslot: 1,
                    input_len: 0,
                    output_len: 1,
                },
            ],
            ..good
        };
        assert!(duplicate.validate().is_err());
    }
}
