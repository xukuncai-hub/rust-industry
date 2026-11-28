//! PROFINET DCP (Discovery and Configuration Protocol).
//!
//! DCP messages are PROFINET Ethernet frames with EtherType 0x8892. The
//! payload starts with a FrameID, followed by the 10-byte DCP header and a
//! sequence of option/sub-option blocks.

use std::net::Ipv4Addr;

use crate::error::{Error, Result};
use crate::eth::MacAddr;

/// DCP Hello FrameID.
pub const FRAME_ID_HELLO: u16 = 0xFEFC;
/// DCP Get/Set FrameID.
pub const FRAME_ID_GET_SET: u16 = 0xFEFD;
/// DCP Identify request FrameID (multicast).
pub const FRAME_ID_IDENTIFY_REQUEST: u16 = 0xFEFE;
/// DCP Identify response FrameID.
pub const FRAME_ID_IDENTIFY_RESPONSE: u16 = 0xFEFF;

/// DCP service: Get.
pub const SERVICE_GET: u8 = 0x03;
/// DCP service: Set.
pub const SERVICE_SET: u8 = 0x04;
/// DCP service: Identify.
pub const SERVICE_IDENTIFY: u8 = 0x05;

/// Service type: request.
pub const SERVICE_TYPE_REQUEST: u8 = 0x00;
/// Service type: success response.
pub const SERVICE_TYPE_SUCCESS: u8 = 0x01;
/// Service type: not supported.
pub const SERVICE_TYPE_NOT_SUPPORTED: u8 = 0x05;

/// Option: IP.
pub const OPTION_IP: u8 = 0x01;
/// Option: device properties.
pub const OPTION_DEVICE_PROPERTIES: u8 = 0x02;
/// Option: control.
pub const OPTION_CONTROL: u8 = 0x05;
/// Option: all selector.
pub const OPTION_ALL: u8 = 0xFF;

/// Sub-option: MAC address.
pub const SUBOPTION_IP_MAC: u8 = 0x01;
/// Sub-option: IP parameter.
pub const SUBOPTION_IP_PARAMETER: u8 = 0x02;
/// Sub-option: full IP suite.
pub const SUBOPTION_IP_SUITE: u8 = 0x03;

/// Sub-option: vendor name.
pub const SUBOPTION_VENDOR: u8 = 0x01;
/// Sub-option: name of station.
pub const SUBOPTION_NAME: u8 = 0x02;
/// Sub-option: device ID.
pub const SUBOPTION_DEVICE_ID: u8 = 0x03;
/// Sub-option: device role.
pub const SUBOPTION_DEVICE_ROLE: u8 = 0x04;
/// Sub-option: device options.
pub const SUBOPTION_DEVICE_OPTIONS: u8 = 0x05;
/// Sub-option: alias name.
pub const SUBOPTION_ALIAS: u8 = 0x06;

/// Sub-option: control start.
pub const SUBOPTION_CONTROL_START: u8 = 0x01;
/// Sub-option: control stop.
pub const SUBOPTION_CONTROL_STOP: u8 = 0x02;
/// Sub-option: control signal (flash LED).
pub const SUBOPTION_CONTROL_SIGNAL: u8 = 0x03;
/// Sub-option: control response.
pub const SUBOPTION_CONTROL_RESPONSE: u8 = 0x04;
/// Sub-option: factory reset.
pub const SUBOPTION_FACTORY_RESET: u8 = 0x05;
/// Sub-option: reset to factory.
pub const SUBOPTION_RESET_TO_FACTORY: u8 = 0x06;

/// DCP per-block error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DcpBlockError {
    /// No error.
    NoError = 0,
    /// Option not supported.
    OptionNotSupported = 1,
    /// Sub-option not supported.
    SubOptionNotSupported = 2,
    /// Sub-option not set.
    SubOptionNotSet = 3,
    /// Resource error.
    ResourceError = 4,
    /// Set not possible.
    SetNotPossible = 5,
}

impl DcpBlockError {
    /// Maps a raw error code.
    pub fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::NoError,
            1 => Self::OptionNotSupported,
            2 => Self::SubOptionNotSupported,
            3 => Self::SubOptionNotSet,
            4 => Self::ResourceError,
            _ => Self::SetNotPossible,
        }
    }

    /// Returns the raw error code.
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// A DCP block (option, sub-option, value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// Option.
    pub option: u8,
    /// Sub-option.
    pub suboption: u8,
    /// Value bytes (without padding).
    pub value: Vec<u8>,
}

/// Parsed DCP header (without FrameID).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DcpHeader {
    /// Service ID.
    pub service_id: u8,
    /// Service type.
    pub service_type: u8,
    /// Transaction ID.
    pub xid: u32,
    /// Response delay factor.
    pub response_delay_factor: u16,
    /// Length of the following block area.
    pub data_length: u16,
}

/// Identity of a PROFINET IO device, include the DCP-visible properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIdentity {
    /// Name of station.
    pub name: String,
    /// IP address (0.0.0.0 when not configured).
    pub ip: Ipv4Addr,
    /// Subnet mask.
    pub subnet_mask: Ipv4Addr,
    /// Default gateway.
    pub gateway: Ipv4Addr,
    /// Vendor name.
    pub vendor_name: String,
    /// PROFINET vendor ID.
    pub vendor_id: u16,
    /// PROFINET device ID.
    pub device_id: u16,
    /// Device role (1 = IO device).
    pub device_role: u8,
    /// Supported (option, sub-option) pairs reported in DCP.
    pub options: Vec<(u8, u8)>,
}

impl DeviceIdentity {
    /// Creates an identity with sensible simulation defaults.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ip: Ipv4Addr::UNSPECIFIED,
            subnet_mask: Ipv4Addr::UNSPECIFIED,
            gateway: Ipv4Addr::UNSPECIFIED,
            vendor_name: "profinet-rs".into(),
            vendor_id: 0x0ABC,
            device_id: 0x0001,
            device_role: 1,
            options: vec![
                (OPTION_IP, SUBOPTION_IP_PARAMETER),
                (OPTION_DEVICE_PROPERTIES, SUBOPTION_VENDOR),
                (OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME),
                (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_ID),
                (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_ROLE),
                (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_OPTIONS),
                (OPTION_CONTROL, SUBOPTION_CONTROL_START),
                (OPTION_CONTROL, SUBOPTION_CONTROL_STOP),
                (OPTION_CONTROL, SUBOPTION_CONTROL_SIGNAL),
            ],
        }
    }

    /// Sets the IP suite.
    pub fn with_ip(mut self, ip: Ipv4Addr, subnet_mask: Ipv4Addr, gateway: Ipv4Addr) -> Self {
        self.ip = ip;
        self.subnet_mask = subnet_mask;
        self.gateway = gateway;
        self
    }

    /// Returns the 12-byte IP parameter value.
    pub fn ip_suite(&self) -> [u8; 12] {
        let mut bytes = [0u8; 12];
        bytes[0..4].copy_from_slice(&self.ip.octets());
        bytes[4..8].copy_from_slice(&self.subnet_mask.octets());
        bytes[8..12].copy_from_slice(&self.gateway.octets());
        bytes
    }

    /// Returns whether an IP address is configured.
    pub fn ip_configured(&self) -> bool {
        self.ip != Ipv4Addr::UNSPECIFIED
    }

    /// Returns the device-id value (vendor ID + device ID).
    pub fn device_id_bytes(&self) -> [u8; 4] {
        let mut bytes = [0u8; 4];
        bytes[0..2].copy_from_slice(&self.vendor_id.to_be_bytes());
        bytes[2..4].copy_from_slice(&self.device_id.to_be_bytes());
        bytes
    }

    /// Flattened device options list.
    pub fn options_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.options.len() * 2);
        for (option, suboption) in &self.options {
            bytes.push(*option);
            bytes.push(*suboption);
        }
        bytes
    }
}

/// A block in a DCP Set request. Unlike Identify blocks, Set blocks carry a
/// 16-bit block qualifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetBlock {
    /// Option.
    pub option: u8,
    /// Sub-option.
    pub suboption: u8,
    /// Block qualifier.
    pub qualifier: u16,
    /// Value bytes (without the qualifier).
    pub value: Vec<u8>,
}

impl SetBlock {
    /// Creates a Set block.
    pub fn new(option: u8, suboption: u8, qualifier: u16, value: Vec<u8>) -> Self {
        Self {
            option,
            suboption,
            qualifier,
            value,
        }
    }

    /// Name-of-station block.
    pub fn name(name: &str) -> Self {
        Self::new(
            OPTION_DEVICE_PROPERTIES,
            SUBOPTION_NAME,
            0x0001,
            name.as_bytes().to_vec(),
        )
    }

    /// IP parameter block.
    pub fn ip(ip: Ipv4Addr, subnet_mask: Ipv4Addr, gateway: Ipv4Addr) -> Self {
        let mut value = Vec::with_capacity(12);
        value.extend_from_slice(&ip.octets());
        value.extend_from_slice(&subnet_mask.octets());
        value.extend_from_slice(&gateway.octets());
        Self::new(OPTION_IP, SUBOPTION_IP_PARAMETER, 0x0001, value)
    }

    /// Control block (start, stop, signal, ...).
    pub fn control(suboption: u8) -> Self {
        Self::new(OPTION_CONTROL, suboption, 0x0001, Vec::new())
    }
}

/// Result of one Set block, returned in the Control/Response block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetResult {
    /// Option of the affected block.
    pub option: u8,
    /// Sub-option of the affected block.
    pub suboption: u8,
    /// Error code.
    pub error: DcpBlockError,
}

/// Builds a DCP payload (FrameID + header + blocks).
pub fn build_message(
    frame_id: u16,
    service_id: u8,
    service_type: u8,
    xid: u32,
    response_delay_factor: u16,
    blocks: &[u8],
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(12 + blocks.len());
    payload.extend_from_slice(&frame_id.to_be_bytes());
    payload.push(service_id);
    payload.push(service_type);
    payload.extend_from_slice(&xid.to_be_bytes());
    payload.extend_from_slice(&response_delay_factor.to_be_bytes());
    payload.extend_from_slice(&(blocks.len() as u16).to_be_bytes());
    payload.extend_from_slice(blocks);
    payload
}

/// Parses a DCP message payload (FrameID + header + blocks).
pub fn parse_message(payload: &[u8]) -> Result<(u16, DcpHeader, Vec<Block>)> {
    if payload.len() < 12 {
        return Err(Error::Dcp("DCP message too short".into()));
    }
    let frame_id = u16::from_be_bytes([payload[0], payload[1]]);
    let header = DcpHeader {
        service_id: payload[2],
        service_type: payload[3],
        xid: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
        response_delay_factor: u16::from_be_bytes([payload[8], payload[9]]),
        data_length: u16::from_be_bytes([payload[10], payload[11]]),
    };
    let data_length = usize::from(header.data_length);
    if payload.len() < 12 + data_length {
        return Err(Error::Dcp("DCP data length exceeds the frame".into()));
    }
    let blocks = parse_blocks(&payload[12..12 + data_length])?;
    Ok((frame_id, header, blocks))
}

/// Encodes a DCP block without block info (length = value length), padding the
/// total block to an even length.
pub fn encode_block(option: u8, suboption: u8, value: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(4 + value.len() + 1);
    bytes.push(option);
    bytes.push(suboption);
    bytes.extend_from_slice(&(value.len() as u16).to_be_bytes());
    bytes.extend_from_slice(value);
    if (4 + value.len()) % 2 == 1 {
        bytes.push(0);
    }
    bytes
}

/// Encodes a DCP block with 16-bit block info (length = 2 + value length).
pub fn encode_block_with_info(option: u8, suboption: u8, block_info: u16, value: &[u8]) -> Vec<u8> {
    let length = value.len() + 2;
    let mut bytes = Vec::with_capacity(4 + length + 1);
    bytes.push(option);
    bytes.push(suboption);
    bytes.extend_from_slice(&(length as u16).to_be_bytes());
    bytes.extend_from_slice(&block_info.to_be_bytes());
    bytes.extend_from_slice(value);
    if (4 + length) % 2 == 1 {
        bytes.push(0);
    }
    bytes
}

/// Parses a sequence of DCP blocks (padding bytes are skipped).
pub fn parse_blocks(data: &[u8]) -> Result<Vec<Block>> {
    let mut blocks = Vec::new();
    let mut position = 0usize;
    while position < data.len() {
        if data.len() - position < 4 {
            if data[position..].iter().all(|byte| *byte == 0) {
                break;
            }
            return Err(Error::Dcp("truncated DCP block header".into()));
        }
        let option = data[position];
        let suboption = data[position + 1];
        let length = usize::from(u16::from_be_bytes([data[position + 2], data[position + 3]]));
        position += 4;
        if position + length > data.len() {
            return Err(Error::Dcp("truncated DCP block value".into()));
        }
        let value = data[position..position + length].to_vec();
        position += length;
        if (4 + length) % 2 == 1 && position < data.len() {
            position += 1;
        }
        blocks.push(Block {
            option,
            suboption,
            value,
        });
    }
    Ok(blocks)
}

/// Builds a DCP Identify-All request payload.
pub fn build_identify_all_request(xid: u32, response_delay_factor: u16) -> Vec<u8> {
    // The All selector block has DCPBlockLength = 2.
    let blocks = encode_block(OPTION_ALL, 0xFF, &[0xFF, 0xFF]);
    build_message(
        FRAME_ID_IDENTIFY_REQUEST,
        SERVICE_IDENTIFY,
        SERVICE_TYPE_REQUEST,
        xid,
        response_delay_factor,
        &blocks,
    )
}

/// Parses a DCP Identify request into its header and blocks.
pub fn parse_identify_request(payload: &[u8]) -> Result<(DcpHeader, Vec<Block>)> {
    let (frame_id, header, blocks) = parse_message(payload)?;
    if frame_id != FRAME_ID_IDENTIFY_REQUEST {
        return Err(Error::Dcp(format!(
            "unexpected FrameID 0x{frame_id:04X} for Identify request"
        )));
    }
    if header.service_id != SERVICE_IDENTIFY || header.service_type != SERVICE_TYPE_REQUEST {
        return Err(Error::Dcp("not a DCP Identify request".into()));
    }
    Ok((header, blocks))
}

/// Checks an Identify request's filter blocks against a device.
pub fn identify_matches(blocks: &[Block], identity: &DeviceIdentity, mac: MacAddr) -> bool {
    for block in blocks {
        let matches = match (block.option, block.suboption) {
            (OPTION_ALL, 0xFF) => true,
            (OPTION_IP, SUBOPTION_IP_MAC) => {
                block.value.len() == 6 && block.value.as_slice() == mac.as_bytes()
            }
            (OPTION_IP, SUBOPTION_IP_PARAMETER) => {
                block.value.len() == 12 && block.value.as_slice() == identity.ip_suite()
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_VENDOR) => {
                trim_nul(&block.value).eq_ignore_ascii_case(identity.vendor_name.as_bytes())
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME) => {
                trim_nul(&block.value).eq_ignore_ascii_case(identity.name.as_bytes())
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_ID) => {
                block.value.len() == 4 && block.value.as_slice() == identity.device_id_bytes()
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_ROLE) => {
                !block.value.is_empty() && block.value[0] == identity.device_role
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_OPTIONS) => {
                block.value.as_slice() == identity.options_bytes()
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_ALIAS) => false,
            _ => true,
        };
        if !matches {
            return false;
        }
    }
    true
}

/// Builds a DCP Identify response payload for an identity.
pub fn build_identify_response(identity: &DeviceIdentity, xid: u32) -> Vec<u8> {
    let mut blocks = Vec::new();
    let block_info = u16::from(identity.ip_configured());
    blocks.extend_from_slice(&encode_block_with_info(
        OPTION_IP,
        SUBOPTION_IP_PARAMETER,
        block_info,
        &identity.ip_suite(),
    ));
    blocks.extend_from_slice(&encode_block_with_info(
        OPTION_DEVICE_PROPERTIES,
        SUBOPTION_VENDOR,
        0,
        identity.vendor_name.as_bytes(),
    ));
    blocks.extend_from_slice(&encode_block_with_info(
        OPTION_DEVICE_PROPERTIES,
        SUBOPTION_NAME,
        0,
        identity.name.as_bytes(),
    ));
    blocks.extend_from_slice(&encode_block_with_info(
        OPTION_DEVICE_PROPERTIES,
        SUBOPTION_DEVICE_ID,
        0,
        &identity.device_id_bytes(),
    ));
    blocks.extend_from_slice(&encode_block_with_info(
        OPTION_DEVICE_PROPERTIES,
        SUBOPTION_DEVICE_ROLE,
        0,
        &[identity.device_role, 0],
    ));
    blocks.extend_from_slice(&encode_block_with_info(
        OPTION_DEVICE_PROPERTIES,
        SUBOPTION_DEVICE_OPTIONS,
        0,
        &identity.options_bytes(),
    ));
    build_message(
        FRAME_ID_IDENTIFY_RESPONSE,
        SERVICE_IDENTIFY,
        SERVICE_TYPE_SUCCESS,
        xid,
        0,
        &blocks,
    )
}

/// Parses a DCP Identify response. The source MAC must be taken from the
/// Ethernet frame header by the caller.
pub fn parse_identify_response(payload: &[u8]) -> Result<DeviceIdentity> {
    let (frame_id, header, blocks) = parse_message(payload)?;
    if frame_id != FRAME_ID_IDENTIFY_RESPONSE {
        return Err(Error::Dcp(format!(
            "unexpected FrameID 0x{frame_id:04X} for Identify response"
        )));
    }
    if header.service_id != SERVICE_IDENTIFY || header.service_type != SERVICE_TYPE_SUCCESS {
        return Err(Error::Dcp("not a successful DCP Identify response".into()));
    }

    let mut identity = DeviceIdentity::new("");
    for block in blocks {
        match (block.option, block.suboption) {
            (OPTION_IP, SUBOPTION_IP_PARAMETER) => {
                if block.value.len() < 14 {
                    return Err(Error::Dcp("short IP parameter block".into()));
                }
                let value = &block.value[2..];
                identity.ip = Ipv4Addr::new(value[0], value[1], value[2], value[3]);
                identity.subnet_mask = Ipv4Addr::new(value[4], value[5], value[6], value[7]);
                identity.gateway = Ipv4Addr::new(value[8], value[9], value[10], value[11]);
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_VENDOR) => {
                if block.value.len() >= 2 {
                    identity.vendor_name = String::from_utf8_lossy(&block.value[2..])
                        .trim_end_matches('\0')
                        .to_string();
                }
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME) => {
                if block.value.len() >= 2 {
                    identity.name = String::from_utf8_lossy(&block.value[2..])
                        .trim_end_matches('\0')
                        .to_string();
                }
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_ID) => {
                if block.value.len() >= 6 {
                    identity.vendor_id = u16::from_be_bytes([block.value[2], block.value[3]]);
                    identity.device_id = u16::from_be_bytes([block.value[4], block.value[5]]);
                }
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_ROLE) => {
                if block.value.len() >= 3 {
                    identity.device_role = block.value[2];
                }
            }
            (OPTION_DEVICE_PROPERTIES, SUBOPTION_DEVICE_OPTIONS) => {
                identity.options.clear();
                let value = &block.value[2..];
                for pair in value.chunks_exact(2) {
                    identity.options.push((pair[0], pair[1]));
                }
            }
            _ => {}
        }
    }
    Ok(identity)
}

/// Builds a DCP Set request payload.
pub fn build_set_request(xid: u32, blocks: &[SetBlock]) -> Vec<u8> {
    let mut encoded = Vec::new();
    for block in blocks {
        let mut value = Vec::with_capacity(2 + block.value.len());
        value.extend_from_slice(&block.qualifier.to_be_bytes());
        value.extend_from_slice(&block.value);
        encoded.extend_from_slice(&encode_block(block.option, block.suboption, &value));
    }
    build_message(
        FRAME_ID_GET_SET,
        SERVICE_SET,
        SERVICE_TYPE_REQUEST,
        xid,
        0,
        &encoded,
    )
}

/// Parses a DCP Set request into blocks.
pub fn parse_set_request(payload: &[u8]) -> Result<(DcpHeader, Vec<SetBlock>)> {
    let (frame_id, header, blocks) = parse_message(payload)?;
    if frame_id != FRAME_ID_GET_SET {
        return Err(Error::Dcp(format!(
            "unexpected FrameID 0x{frame_id:04X} for Set request"
        )));
    }
    if header.service_id != SERVICE_SET || header.service_type != SERVICE_TYPE_REQUEST {
        return Err(Error::Dcp("not a DCP Set request".into()));
    }
    let mut set_blocks = Vec::with_capacity(blocks.len());
    for block in blocks {
        if block.value.len() < 2 {
            return Err(Error::Dcp("Set block without qualifier".into()));
        }
        let qualifier = u16::from_be_bytes([block.value[0], block.value[1]]);
        set_blocks.push(SetBlock {
            option: block.option,
            suboption: block.suboption,
            qualifier,
            value: block.value[2..].to_vec(),
        });
    }
    Ok((header, set_blocks))
}

/// Builds a DCP Set response payload from per-block results.
pub fn build_set_response(xid: u32, results: &[SetResult]) -> Vec<u8> {
    let mut blocks = Vec::new();
    for result in results {
        let value = [result.option, result.suboption, result.error.as_u8()];
        blocks.extend_from_slice(&encode_block(
            OPTION_CONTROL,
            SUBOPTION_CONTROL_RESPONSE,
            &value,
        ));
    }
    build_message(
        FRAME_ID_GET_SET,
        SERVICE_SET,
        SERVICE_TYPE_SUCCESS,
        xid,
        0,
        &blocks,
    )
}

/// Parses a DCP Set response into the per-block results.
pub fn parse_set_response(payload: &[u8]) -> Result<Vec<SetResult>> {
    let (frame_id, header, blocks) = parse_message(payload)?;
    if frame_id != FRAME_ID_GET_SET || header.service_id != SERVICE_SET {
        return Err(Error::Dcp("not a DCP Set response".into()));
    }
    if header.service_type != SERVICE_TYPE_SUCCESS {
        return Err(Error::Dcp(format!(
            "DCP Set failed with service type 0x{:02X}",
            header.service_type
        )));
    }
    let mut results = Vec::with_capacity(blocks.len());
    for block in blocks {
        if block.option != OPTION_CONTROL
            || block.suboption != SUBOPTION_CONTROL_RESPONSE
            || block.value.len() < 3
        {
            continue;
        }
        results.push(SetResult {
            option: block.value[0],
            suboption: block.value[1],
            error: DcpBlockError::from_u8(block.value[2]),
        });
    }
    Ok(results)
}

/// Validates a PROFINET station name (basic rules).
pub fn validate_station_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 240 {
        return Err(Error::Config(
            "station name must be 1..=240 characters".into(),
        ));
    }
    if name.starts_with('-') || name.ends_with('-') || name.starts_with('.') || name.ends_with('.')
    {
        return Err(Error::Config(
            "station name must not start or end with '-' or '.'".into(),
        ));
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
    {
        return Err(Error::Config(
            "station name may only contain letters, digits, '-' and '.'".into(),
        ));
    }
    Ok(())
}

fn trim_nul(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    &bytes[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identify_request_layout() {
        let payload = build_identify_all_request(0x1234_5678, 1);
        assert_eq!(&payload[0..2], &[0xFE, 0xFE]);
        assert_eq!(payload[2], SERVICE_IDENTIFY);
        assert_eq!(payload[3], SERVICE_TYPE_REQUEST);
        assert_eq!(&payload[4..8], &[0x12, 0x34, 0x56, 0x78]);
        assert_eq!(&payload[8..10], &[0, 1]);
        assert_eq!(&payload[10..12], &[0, 6]);
        assert_eq!(&payload[12..], &[0xFF, 0xFF, 0x00, 0x02, 0xFF, 0xFF]);
    }

    #[test]
    fn identify_response_roundtrip() {
        let identity = DeviceIdentity::new("device-1").with_ip(
            Ipv4Addr::new(192, 168, 1, 10),
            Ipv4Addr::new(255, 255, 255, 0),
            Ipv4Addr::new(192, 168, 1, 1),
        );
        let response = build_identify_response(&identity, 42);
        let parsed = parse_identify_response(&response).unwrap();
        assert_eq!(parsed, identity);
    }

    #[test]
    fn identify_filters() {
        let identity = DeviceIdentity::new("device-1");
        let mac = MacAddr::new([2, 0, 0, 0, 0, 2]);
        let all = encode_block(OPTION_ALL, 0xFF, &[0xFF, 0xFF]);
        assert!(identify_matches(
            &parse_blocks(&all).unwrap(),
            &identity,
            mac
        ));

        let name = encode_block(OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME, b"device-1");
        assert!(identify_matches(
            &parse_blocks(&name).unwrap(),
            &identity,
            mac
        ));
        let name = encode_block(OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME, b"other");
        assert!(!identify_matches(
            &parse_blocks(&name).unwrap(),
            &identity,
            mac
        ));
        let address = encode_block(OPTION_IP, SUBOPTION_IP_MAC, &mac.0);
        assert!(identify_matches(
            &parse_blocks(&address).unwrap(),
            &identity,
            mac
        ));
    }

    #[test]
    fn set_request_roundtrip() {
        let blocks = [
            SetBlock::name("line-1"),
            SetBlock::ip(
                Ipv4Addr::new(10, 0, 0, 5),
                Ipv4Addr::new(255, 255, 255, 0),
                Ipv4Addr::new(10, 0, 0, 1),
            ),
            SetBlock::control(SUBOPTION_CONTROL_START),
        ];
        let payload = build_set_request(7, &blocks);
        let (header, parsed) = parse_set_request(&payload).unwrap();
        assert_eq!(header.xid, 7);
        assert_eq!(parsed, blocks);
    }

    #[test]
    fn set_response_roundtrip() {
        let results = [SetResult {
            option: OPTION_DEVICE_PROPERTIES,
            suboption: SUBOPTION_NAME,
            error: DcpBlockError::NoError,
        }];
        let payload = build_set_response(9, &results);
        assert_eq!(parse_set_response(&payload).unwrap(), results);
    }

    #[test]
    fn station_name_validation() {
        assert!(validate_station_name("line-1.device").is_ok());
        assert!(validate_station_name("-bad").is_err());
        assert!(validate_station_name("bad name").is_err());
        assert!(validate_station_name("").is_err());
    }
}
