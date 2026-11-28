//! A simulated PROFINET IO controller (master) for tests and demos.

use std::net::Ipv4Addr;

use crate::dcp::{self, DeviceIdentity, SetBlock, SetResult, SUBOPTION_CONTROL_START};
use crate::error::{Error, Result};
use crate::eth::{EthernetFrame, MacAddr, ETHERTYPE_PROFINET};
use crate::io_state::{apply_io_data, build_io_data, find_index, ModuleState};
use crate::rt::{ArConfig, RtFrame, DATA_STATUS_OK};

/// A device discovered through DCP Identify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredDevice {
    /// Source MAC of the Identify response.
    pub mac: MacAddr,
    /// DCP identity of the device.
    pub identity: DeviceIdentity,
}

/// A simulated PROFINET IO controller.
///
/// It can run DCP discovery and configuration, and exchange RT Class 1 cyclic
/// frames with a [`Device`](crate::Device) once the AR is configured. PROFINET
/// RPC connection establishment is not implemented; both sides share an
/// [`ArConfig`] out of band.
pub struct Controller {
    mac: MacAddr,
    device_mac: Option<MacAddr>,
    ar: ArConfig,
    modules: Vec<ModuleState>,
    cycle: u16,
}

impl Controller {
    /// Creates a controller with the given MAC and AR configuration.
    pub fn new(mac: MacAddr, ar: ArConfig) -> Self {
        let modules = ar.modules.iter().copied().map(ModuleState::new).collect();
        Self {
            mac,
            device_mac: None,
            ar,
            modules,
            cycle: 0,
        }
    }

    /// Controller MAC address.
    pub fn mac(&self) -> MacAddr {
        self.mac
    }

    /// Known device MAC (used as destination of output frames).
    pub fn device_mac(&self) -> Option<MacAddr> {
        self.device_mac
    }

    /// Sets the device MAC, typically from [`Self::parse_identify_response`].
    pub fn set_device_mac(&mut self, mac: MacAddr) {
        self.device_mac = Some(mac);
    }

    /// AR configuration.
    pub fn ar(&self) -> &ArConfig {
        &self.ar
    }

    /// Sets cyclic output data for one submodule.
    pub fn set_output(&mut self, slot: u16, subslot: u16, data: &[u8]) -> Result<()> {
        let index = find_index(&self.modules, slot, subslot)
            .ok_or_else(|| Error::Config(format!("unknown submodule {slot}/{subslot}")))?;
        let state = &mut self.modules[index];
        if data.len() != state.output.len() {
            return Err(Error::Config(format!(
                "output for {slot}/{subslot} needs {} bytes, got {}",
                state.output.len(),
                data.len()
            )));
        }
        state.output.copy_from_slice(data);
        Ok(())
    }

    /// Sets the IOPS for one output submodule.
    pub fn set_output_iops(&mut self, slot: u16, subslot: u16, iops: u8) -> Result<()> {
        let index = find_index(&self.modules, slot, subslot)
            .ok_or_else(|| Error::Config(format!("unknown submodule {slot}/{subslot}")))?;
        self.modules[index].output_iops = iops;
        Ok(())
    }

    /// Returns one submodule's cyclic output data.
    pub fn output(&self, slot: u16, subslot: u16) -> Option<&[u8]> {
        find_index(&self.modules, slot, subslot).map(|index| self.modules[index].output.as_slice())
    }

    /// Returns one submodule's latest input data.
    pub fn input(&self, slot: u16, subslot: u16) -> Option<&[u8]> {
        find_index(&self.modules, slot, subslot).map(|index| self.modules[index].input.as_slice())
    }

    /// Returns the IOPS received with the latest input data.
    pub fn input_iops(&self, slot: u16, subslot: u16) -> Option<u8> {
        find_index(&self.modules, slot, subslot).map(|index| self.modules[index].input_iops)
    }

    /// Returns whether input data was received since the last clear.
    pub fn input_fresh(&self) -> bool {
        self.modules.iter().any(|state| state.input_fresh)
    }

    /// Clears the "fresh input" flags.
    pub fn clear_input_fresh(&mut self) {
        for state in &mut self.modules {
            state.input_fresh = false;
        }
    }

    /// Builds a DCP Identify-All request (multicast).
    pub fn build_identify_request(&self, xid: u32) -> Vec<u8> {
        let payload = dcp::build_identify_all_request(xid, 0);
        self.wrap(MacAddr::PROFINET_MULTICAST, payload)
    }

    /// Parses a DCP Identify response.
    pub fn parse_identify_response(&self, raw: &[u8]) -> Result<DiscoveredDevice> {
        let frame = EthernetFrame::parse(raw)?;
        if frame.ethertype != ETHERTYPE_PROFINET {
            return Err(Error::Dcp("not a PROFINET frame".into()));
        }
        if !frame.is_for(self.mac) {
            return Err(Error::Dcp(
                "Identify response is not addressed to us".into(),
            ));
        }
        let identity = dcp::parse_identify_response(&frame.payload)?;
        Ok(DiscoveredDevice {
            mac: frame.src,
            identity,
        })
    }

    /// Builds a DCP Set request containing the given blocks.
    pub fn build_set_blocks(&self, device_mac: MacAddr, xid: u32, blocks: &[SetBlock]) -> Vec<u8> {
        let payload = dcp::build_set_request(xid, blocks);
        self.wrap(device_mac, payload)
    }

    /// Builds a DCP Set request that assigns the name of station.
    pub fn build_set_name(&self, device_mac: MacAddr, xid: u32, name: &str) -> Vec<u8> {
        self.build_set_blocks(device_mac, xid, &[SetBlock::name(name)])
    }

    /// Builds a DCP Set request that assigns the IP suite.
    pub fn build_set_ip(
        &self,
        device_mac: MacAddr,
        xid: u32,
        ip: Ipv4Addr,
        subnet_mask: Ipv4Addr,
        gateway: Ipv4Addr,
    ) -> Vec<u8> {
        self.build_set_blocks(device_mac, xid, &[SetBlock::ip(ip, subnet_mask, gateway)])
    }

    /// Builds a DCP Set request with a Control/Start block.
    pub fn build_set_start(&self, device_mac: MacAddr, xid: u32) -> Vec<u8> {
        self.build_set_blocks(
            device_mac,
            xid,
            &[SetBlock::control(SUBOPTION_CONTROL_START)],
        )
    }

    /// Parses a DCP Set response.
    pub fn parse_set_response(&self, raw: &[u8]) -> Result<Vec<SetResult>> {
        let frame = EthernetFrame::parse(raw)?;
        if frame.ethertype != ETHERTYPE_PROFINET {
            return Err(Error::Dcp("not a PROFINET frame".into()));
        }
        dcp::parse_set_response(&frame.payload)
    }

    /// Builds the next cyclic output frame (controller -> device).
    pub fn build_output_frame(&mut self) -> Result<Vec<u8>> {
        let device_mac = self
            .device_mac
            .ok_or_else(|| Error::Config("device MAC is unknown; run DCP Identify first".into()))?;
        let io_data = build_io_data(&self.modules, false);
        self.cycle = self.cycle.wrapping_add(1);
        let rt = RtFrame {
            frame_id: self.ar.output_frame_id,
            io_data,
            cycle: self.cycle,
            data_status: DATA_STATUS_OK,
            transfer_status: 0,
        };
        Ok(EthernetFrame::new(device_mac, self.mac, ETHERTYPE_PROFINET, rt.encode()).encode())
    }

    /// Applies an incoming cyclic input frame (device -> controller).
    pub fn handle_input_frame(&mut self, raw: &[u8]) -> Result<()> {
        let frame = EthernetFrame::parse(raw)?;
        if frame.ethertype != ETHERTYPE_PROFINET {
            return Err(Error::Rt("not a PROFINET frame".into()));
        }
        if !(frame.dst == self.mac || frame.dst.is_broadcast() || frame.dst.is_multicast()) {
            return Err(Error::Rt("input frame is not addressed to us".into()));
        }
        if let Some(device_mac) = self.device_mac {
            if frame.src != device_mac {
                return Err(Error::Rt(format!(
                    "input frame from unexpected MAC {}",
                    frame.src
                )));
            }
        }
        let rt = RtFrame::parse(&frame.payload)?;
        if rt.frame_id != self.ar.input_frame_id {
            return Err(Error::Rt(format!(
                "unexpected input FrameID 0x{:04X}",
                rt.frame_id
            )));
        }
        apply_io_data(&mut self.modules, &rt.io_data, true)
    }

    fn wrap(&self, dst: MacAddr, payload: Vec<u8>) -> Vec<u8> {
        EthernetFrame::new(dst, self.mac, ETHERTYPE_PROFINET, payload).encode()
    }
}
