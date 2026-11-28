//! A PROFINET IO device (slave) with DCP and RT Class 1 cyclic IO.

use std::net::Ipv4Addr;

use crate::dcp::{
    self, DcpBlockError, DeviceIdentity, SetBlock, SetResult, OPTION_CONTROL,
    OPTION_DEVICE_PROPERTIES, OPTION_IP, SUBOPTION_CONTROL_SIGNAL, SUBOPTION_CONTROL_START,
    SUBOPTION_CONTROL_STOP, SUBOPTION_FACTORY_RESET, SUBOPTION_IP_PARAMETER, SUBOPTION_NAME,
    SUBOPTION_RESET_TO_FACTORY,
};
use crate::error::{Error, Result};
use crate::eth::{EthernetFrame, MacAddr, ETHERTYPE_PROFINET};
use crate::io_state::{apply_io_data, build_io_data, find_index, ModuleState};
use crate::rt::{ArConfig, RtFrame, DATA_STATUS_OK};

/// A PROFINET IO device.
///
/// The device answers DCP Identify/Set requests, accepts cyclic output frames
/// and produces cyclic input frames. The application relation must be
/// configured out of band (real PROFINET uses the RPC Connect service).
pub struct Device {
    mac: MacAddr,
    identity: DeviceIdentity,
    ar: ArConfig,
    modules: Vec<ModuleState>,
    cycle: u16,
    running: bool,
    controller_mac: Option<MacAddr>,
    data_status: u8,
    signal_count: u32,
}

impl Device {
    /// Creates a device. Call [`ArConfig::validate`] beforehand if the
    /// configuration comes from untrusted input.
    pub fn new(mac: MacAddr, identity: DeviceIdentity, ar: ArConfig) -> Self {
        let modules = ar.modules.iter().copied().map(ModuleState::new).collect();
        Self {
            mac,
            identity,
            ar,
            modules,
            cycle: 0,
            running: true,
            controller_mac: None,
            data_status: DATA_STATUS_OK,
            signal_count: 0,
        }
    }

    /// Device MAC address.
    pub fn mac(&self) -> MacAddr {
        self.mac
    }

    /// Current identity (DCP-visible properties).
    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    /// AR configuration.
    pub fn ar(&self) -> &ArConfig {
        &self.ar
    }

    /// Whether cyclic operation is enabled (DCP Control Start/Stop).
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Enables or disables cyclic input frames.
    pub fn set_running(&mut self, running: bool) {
        self.running = running;
    }

    /// Number of DCP Signal (flash LED) requests received.
    pub fn signal_count(&self) -> u32 {
        self.signal_count
    }

    /// Sets the controller MAC used as destination of RT input frames.
    ///
    /// Defaults to broadcast, which is convenient for tests. A real AR uses
    /// the controller MAC from the Connect request.
    pub fn set_controller_mac(&mut self, mac: Option<MacAddr>) {
        self.controller_mac = mac;
    }

    /// Overrides the data status byte in cyclic input frames (default 0x25).
    pub fn set_data_status(&mut self, data_status: u8) {
        self.data_status = data_status;
    }

    /// Sets input data of one submodule.
    pub fn set_input(&mut self, slot: u16, subslot: u16, data: &[u8]) -> Result<()> {
        let index = find_index(&self.modules, slot, subslot)
            .ok_or_else(|| Error::Config(format!("unknown submodule {slot}/{subslot}")))?;
        let state = &mut self.modules[index];
        if data.len() != state.input.len() {
            return Err(Error::Config(format!(
                "input for {slot}/{subslot} needs {} bytes, got {}",
                state.input.len(),
                data.len()
            )));
        }
        state.input.copy_from_slice(data);
        state.input_fresh = true;
        Ok(())
    }

    /// Sets the IOPS (provider status) for one input submodule.
    pub fn set_input_iops(&mut self, slot: u16, subslot: u16, iops: u8) -> Result<()> {
        let index = find_index(&self.modules, slot, subslot)
            .ok_or_else(|| Error::Config(format!("unknown submodule {slot}/{subslot}")))?;
        self.modules[index].input_iops = iops;
        Ok(())
    }

    /// Returns one submodule's input data.
    pub fn input(&self, slot: u16, subslot: u16) -> Option<&[u8]> {
        find_index(&self.modules, slot, subslot).map(|index| self.modules[index].input.as_slice())
    }

    /// Returns one submodule's latest output data.
    pub fn output(&self, slot: u16, subslot: u16) -> Option<&[u8]> {
        find_index(&self.modules, slot, subslot).map(|index| self.modules[index].output.as_slice())
    }

    /// Returns the IOPS received with the latest output data.
    pub fn output_iops(&self, slot: u16, subslot: u16) -> Option<u8> {
        find_index(&self.modules, slot, subslot).map(|index| self.modules[index].output_iops)
    }

    /// Clears the "fresh output" flag of all submodules.
    pub fn clear_output_fresh(&mut self) {
        for state in &mut self.modules {
            state.output_fresh = false;
        }
    }

    /// Returns whether output data was received since the last clear.
    pub fn output_fresh(&self) -> bool {
        self.modules.iter().any(|state| state.output_fresh)
    }

    /// Builds the next cyclic input frame (device -> controller), or `None`
    /// when cyclic operation is stopped.
    pub fn build_input_frame(&mut self) -> Result<Option<Vec<u8>>> {
        if !self.running {
            return Ok(None);
        }
        let io_data = build_io_data(&self.modules, true);
        self.cycle = self.cycle.wrapping_add(1);
        let rt = RtFrame {
            frame_id: self.ar.input_frame_id,
            io_data,
            cycle: self.cycle,
            data_status: self.data_status,
            transfer_status: 0,
        };
        let dst = self.controller_mac.unwrap_or(MacAddr::BROADCAST);
        let frame = EthernetFrame::new(dst, self.mac, ETHERTYPE_PROFINET, rt.encode());
        Ok(Some(frame.encode()))
    }

    /// Handles one Ethernet frame. Returns an Ethernet response for DCP
    /// requests that must be answered.
    pub fn handle_frame(&mut self, raw: &[u8]) -> Result<Option<Vec<u8>>> {
        let frame = EthernetFrame::parse(raw)?;
        if frame.ethertype != ETHERTYPE_PROFINET || !frame.is_for(self.mac) {
            return Ok(None);
        }
        if frame.payload.len() < 2 {
            return Err(Error::Frame("empty PROFINET payload".into()));
        }
        let frame_id = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);

        if frame_id == dcp::FRAME_ID_IDENTIFY_REQUEST {
            let (header, blocks) = dcp::parse_identify_request(&frame.payload)?;
            if !dcp::identify_matches(&blocks, &self.identity, self.mac) {
                return Ok(None);
            }
            let payload = dcp::build_identify_response(&self.identity, header.xid);
            return Ok(Some(self.wrap_response(&frame, payload)));
        }

        if frame_id == dcp::FRAME_ID_GET_SET {
            let (_, header, _) = dcp::parse_message(&frame.payload)?;
            if header.service_id == dcp::SERVICE_SET
                && header.service_type == dcp::SERVICE_TYPE_REQUEST
            {
                let (header, blocks) = dcp::parse_set_request(&frame.payload)?;
                let results = self.apply_set_blocks(&blocks);
                let payload = dcp::build_set_response(header.xid, &results);
                return Ok(Some(self.wrap_response(&frame, payload)));
            }
            if header.service_id == dcp::SERVICE_GET
                && header.service_type == dcp::SERVICE_TYPE_REQUEST
            {
                let payload = dcp::build_message(
                    dcp::FRAME_ID_GET_SET,
                    dcp::SERVICE_GET,
                    dcp::SERVICE_TYPE_NOT_SUPPORTED,
                    header.xid,
                    0,
                    &[],
                );
                return Ok(Some(self.wrap_response(&frame, payload)));
            }
            return Ok(None);
        }

        if frame_id == self.ar.output_frame_id {
            if !self.running {
                return Ok(None);
            }
            let rt = RtFrame::parse(&frame.payload)?;
            apply_io_data(&mut self.modules, &rt.io_data, false)?;
            return Ok(None);
        }

        Ok(None)
    }

    fn wrap_response(&self, request: &EthernetFrame, payload: Vec<u8>) -> Vec<u8> {
        EthernetFrame::new(request.src, self.mac, ETHERTYPE_PROFINET, payload).encode()
    }

    fn apply_set_blocks(&mut self, blocks: &[SetBlock]) -> Vec<SetResult> {
        let results = blocks
            .iter()
            .map(|block| {
                let error = self.apply_set_block(block);
                SetResult {
                    option: block.option,
                    suboption: block.suboption,
                    error,
                }
            })
            .collect();
        results
    }

    fn apply_set_block(&mut self, block: &SetBlock) -> DcpBlockError {
        match (block.option, block.suboption) {
            (OPTION_IP, SUBOPTION_IP_PARAMETER) => {
                if block.value.len() != 12 {
                    return DcpBlockError::SetNotPossible;
                }
                self.identity.ip = Ipv4Addr::new(
                    block.value[0],
                    block.value[1],
                    block.value[2],
                    block.value[3],
                );
                self.identity.subnet_mask = Ipv4Addr::new(
                    block.value[4],
                    block.value[5],
                    block.value[6],
                    block.value[7],
                );
                self.identity.gateway = Ipv4Addr::new(
                    block.value[8],
                    block.value[9],
                    block.value[10],
                    block.value[11],
                );
                DcpBlockError::NoError
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME) => {
                let end = block
                    .value
                    .iter()
                    .position(|byte| *byte == 0)
                    .unwrap_or(block.value.len());
                let name = match std::str::from_utf8(&block.value[..end]) {
                    Ok(name) => name,
                    Err(_) => return DcpBlockError::SetNotPossible,
                };
                if dcp::validate_station_name(name).is_err() {
                    return DcpBlockError::SetNotPossible;
                }
                self.identity.name = name.to_string();
                DcpBlockError::NoError
            }
            (OPTION_CONTROL, SUBOPTION_CONTROL_START) => {
                self.running = true;
                DcpBlockError::NoError
            }
            (OPTION_CONTROL, SUBOPTION_CONTROL_STOP) => {
                self.running = false;
                DcpBlockError::NoError
            }
            (OPTION_CONTROL, SUBOPTION_CONTROL_SIGNAL) => {
                self.signal_count = self.signal_count.saturating_add(1);
                DcpBlockError::NoError
            }
            (OPTION_CONTROL, SUBOPTION_FACTORY_RESET)
            | (OPTION_CONTROL, SUBOPTION_RESET_TO_FACTORY) => {
                self.identity.name.clear();
                self.identity.ip = Ipv4Addr::UNSPECIFIED;
                self.identity.subnet_mask = Ipv4Addr::UNSPECIFIED;
                self.identity.gateway = Ipv4Addr::UNSPECIFIED;
                self.running = false;
                DcpBlockError::NoError
            }
            (OPTION_DEVICE_PROPERTIES, _) | (OPTION_CONTROL, _) | (OPTION_IP, _) => {
                DcpBlockError::SubOptionNotSupported
            }
            _ => DcpBlockError::OptionNotSupported,
        }
    }
}
