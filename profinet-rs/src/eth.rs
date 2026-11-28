//! Ethernet II framing (with optional 802.1Q VLAN tag).

use std::fmt;
use std::str::FromStr;

use crate::error::{Error, Result};

/// EtherType for PROFINET (DCP and RT frames).
pub const ETHERTYPE_PROFINET: u16 = 0x8892;
/// EtherType for an 802.1Q VLAN tag.
pub const ETHERTYPE_VLAN: u16 = 0x8100;

/// A 48-bit Ethernet MAC address.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MacAddr(pub [u8; 6]);

impl MacAddr {
    /// Broadcast address `ff:ff:ff:ff:ff:ff`.
    pub const BROADCAST: Self = Self([0xFF; 6]);
    /// PROFINET DCP multicast address `01:0e:cf:00:00:00`.
    pub const PROFINET_MULTICAST: Self = Self([0x01, 0x0E, 0xCF, 0x00, 0x00, 0x00]);

    /// Creates an address from its bytes.
    pub const fn new(bytes: [u8; 6]) -> Self {
        Self(bytes)
    }

    /// Returns the raw bytes.
    pub const fn as_bytes(self) -> [u8; 6] {
        self.0
    }

    /// Returns `true` for broadcast.
    pub fn is_broadcast(self) -> bool {
        self == Self::BROADCAST
    }

    /// Returns `true` when the group bit is set.
    pub fn is_multicast(self) -> bool {
        self.0[0] & 1 == 1
    }
}

impl fmt::Display for MacAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            self.0[0], self.0[1], self.0[2], self.0[3], self.0[4], self.0[5]
        )
    }
}

impl fmt::Debug for MacAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for MacAddr {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let normalized = text.trim().replace('-', ":");
        let parts: Vec<&str> = normalized.split(':').collect();
        if parts.len() != 6 {
            return Err(Error::Frame(format!("invalid MAC address: {text}")));
        }
        let mut bytes = [0u8; 6];
        for (index, part) in parts.iter().enumerate() {
            bytes[index] = u8::from_str_radix(part, 16)
                .map_err(|_| Error::Frame(format!("invalid MAC address: {text}")))?;
        }
        Ok(Self(bytes))
    }
}

/// An Ethernet II frame. `payload` follows the EtherType (and optional VLAN tag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EthernetFrame {
    /// Destination MAC.
    pub dst: MacAddr,
    /// Source MAC.
    pub src: MacAddr,
    /// Optional 802.1Q tag control information (PCP/DEI/VID).
    pub vlan: Option<u16>,
    /// EtherType.
    pub ethertype: u16,
    /// Payload.
    pub payload: Vec<u8>,
}

impl EthernetFrame {
    /// Creates a frame without a VLAN tag.
    pub fn new(dst: MacAddr, src: MacAddr, ethertype: u16, payload: Vec<u8>) -> Self {
        Self {
            dst,
            src,
            vlan: None,
            ethertype,
            payload,
        }
    }

    /// Parses an Ethernet II frame (FCS excluded).
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 14 {
            return Err(Error::Frame(format!(
                "frame too short ({} bytes)",
                bytes.len()
            )));
        }
        let mut dst = [0u8; 6];
        let mut src = [0u8; 6];
        dst.copy_from_slice(&bytes[0..6]);
        src.copy_from_slice(&bytes[6..12]);
        let mut ethertype = u16::from_be_bytes([bytes[12], bytes[13]]);
        let (vlan, offset) = if ethertype == ETHERTYPE_VLAN {
            if bytes.len() < 18 {
                return Err(Error::Frame("truncated VLAN tag".into()));
            }
            let tci = u16::from_be_bytes([bytes[14], bytes[15]]);
            ethertype = u16::from_be_bytes([bytes[16], bytes[17]]);
            (Some(tci), 18)
        } else {
            (None, 14)
        };
        if offset > bytes.len() {
            return Err(Error::Frame("truncated Ethernet header".into()));
        }
        Ok(Self {
            dst: MacAddr(dst),
            src: MacAddr(src),
            vlan,
            ethertype,
            payload: bytes[offset..].to_vec(),
        })
    }

    /// Serializes the frame.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(14 + 4 + self.payload.len());
        bytes.extend_from_slice(&self.dst.0);
        bytes.extend_from_slice(&self.src.0);
        if let Some(tci) = self.vlan {
            bytes.extend_from_slice(&ETHERTYPE_VLAN.to_be_bytes());
            bytes.extend_from_slice(&tci.to_be_bytes());
        }
        bytes.extend_from_slice(&self.ethertype.to_be_bytes());
        bytes.extend_from_slice(&self.payload);
        bytes
    }

    /// Returns whether this frame is addressed to `mac`, broadcast or a
    /// multicast address.
    pub fn is_for(&self, mac: MacAddr) -> bool {
        self.dst == mac || self.dst.is_broadcast() || self.dst.is_multicast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_parsing() {
        let mac: MacAddr = "02:00:00:00:00:01".parse().unwrap();
        assert_eq!(mac.0, [2, 0, 0, 0, 0, 1]);
        assert_eq!(mac.to_string(), "02:00:00:00:00:01");
        assert!(MacAddr::BROADCAST.is_broadcast());
        assert!(MacAddr::PROFINET_MULTICAST.is_multicast());
    }

    #[test]
    fn ethernet_roundtrip_with_vlan() {
        let frame = EthernetFrame {
            dst: MacAddr::BROADCAST,
            src: MacAddr::new([2, 0, 0, 0, 0, 1]),
            vlan: Some(0xE004),
            ethertype: ETHERTYPE_PROFINET,
            payload: vec![0xFE, 0xFE, 1, 2, 3],
        };
        let bytes = frame.encode();
        let parsed = EthernetFrame::parse(&bytes).unwrap();
        assert_eq!(parsed, frame);
    }

    #[test]
    fn truncated_frames_are_rejected() {
        assert!(EthernetFrame::parse(&[0u8; 10]).is_err());
        let mut bytes = EthernetFrame::new(
            MacAddr::BROADCAST,
            MacAddr::BROADCAST,
            ETHERTYPE_VLAN,
            vec![],
        )
        .encode();
        bytes.truncate(16);
        assert!(EthernetFrame::parse(&bytes).is_err());
    }
}
