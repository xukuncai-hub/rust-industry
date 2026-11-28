//! Raw AF_PACKET transport for real PROFINET Ethernet frames on Linux.
//!
//! Requires `CAP_NET_RAW` (run as root or grant the capability). Only
//! available with the `raw` feature.

#![allow(unsafe_code)]

use std::ffi::CString;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::unix::io::RawFd;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::eth::{EthernetFrame, MacAddr};

/// A raw Ethernet socket bound to one interface.
pub struct RawSocket {
    fd: RawFd,
    ifindex: u32,
    interface: String,
}

impl RawSocket {
    /// Opens a raw Ethernet socket on `interface` (for example `eth0`).
    pub fn open(interface: &str) -> Result<Self> {
        let name = CString::new(interface)
            .map_err(|_| Error::Config("interface name contains a NUL".into()))?;
        let ifindex = unsafe { libc::if_nametoindex(name.as_ptr()) };
        if ifindex == 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }

        let protocol = libc::htons(libc::ETH_P_ALL as u16);
        let fd = unsafe { libc::socket(libc::AF_PACKET, libc::SOCK_RAW, i32::from(protocol)) };
        if fd < 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }

        let mut address: libc::sockaddr_ll = unsafe { zeroed() };
        address.sll_family = libc::AF_PACKET as u16;
        address.sll_protocol = protocol;
        address.sll_ifindex = ifindex as i32;
        let result = unsafe {
            libc::bind(
                fd,
                &address as *const libc::sockaddr_ll as *const libc::sockaddr,
                size_of::<libc::sockaddr_ll>() as u32,
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(Error::Io(error));
        }

        let socket = Self {
            fd,
            ifindex,
            interface: interface.to_string(),
        };
        socket.set_receive_timeout(Duration::from_millis(1_000))?;
        Ok(socket)
    }

    /// Sets the receive timeout (returned as [`Error::Timeout`]).
    pub fn set_receive_timeout(&self, timeout: Duration) -> Result<()> {
        let value = libc::timeval {
            tv_sec: timeout.as_secs() as libc::time_t,
            tv_usec: timeout.subsec_micros() as libc::suseconds_t,
        };
        let result = unsafe {
            libc::setsockopt(
                self.fd,
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                &value as *const libc::timeval as *const libc::c_void,
                size_of::<libc::timeval>() as u32,
            )
        };
        if result < 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }
        Ok(())
    }

    /// Returns the interface name.
    pub fn interface(&self) -> &str {
        &self.interface
    }

    /// Returns the interface index.
    pub fn ifindex(&self) -> u32 {
        self.ifindex
    }

    /// Reads the hardware (MAC) address of the interface.
    pub fn mac_address(&self) -> Result<MacAddr> {
        let name = CString::new(self.interface.as_str())
            .map_err(|_| Error::Config("interface name contains a NUL".into()))?;
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
        if fd < 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }
        let mut request: libc::ifreq = unsafe { zeroed() };
        let name_bytes = name.as_bytes();
        for (target, source) in request.ifr_name.iter_mut().zip(name_bytes) {
            *target = *source as libc::c_char;
        }
        let result = unsafe { libc::ioctl(fd, libc::SIOCGIFHWADDR, &mut request) };
        if result < 0 {
            let error = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(Error::Io(error));
        }
        let data = unsafe { request.ifr_ifru.ifru_hwaddr.sa_data };
        unsafe { libc::close(fd) };
        let mut bytes = [0u8; 6];
        for (target, source) in bytes.iter_mut().zip(data.iter()) {
            *target = *source as u8;
        }
        Ok(MacAddr(bytes))
    }

    /// Sends a complete Ethernet frame.
    pub fn send(&self, frame: &[u8]) -> Result<()> {
        let destination = EthernetFrame::parse(frame)
            .map(|frame| frame.dst)
            .unwrap_or_default();
        let mut address: libc::sockaddr_ll = unsafe { zeroed() };
        address.sll_family = libc::AF_PACKET as u16;
        address.sll_ifindex = self.ifindex as i32;
        address.sll_halen = 6;
        address.sll_addr[..6].copy_from_slice(&destination.0);
        let sent = unsafe {
            libc::sendto(
                self.fd,
                frame.as_ptr() as *const libc::c_void,
                frame.len(),
                0,
                &address as *const libc::sockaddr_ll as *const libc::sockaddr,
                size_of::<libc::sockaddr_ll>() as u32,
            )
        };
        if sent < 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }
        Ok(())
    }

    /// Receives one Ethernet frame.
    pub fn receive(&self) -> Result<Vec<u8>> {
        let mut buffer = [0u8; 2_048];
        let received = unsafe {
            libc::recv(
                self.fd,
                buffer.as_mut_ptr() as *mut libc::c_void,
                buffer.len(),
                0,
            )
        };
        if received < 0 {
            let error = io::Error::last_os_error();
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) {
                return Err(Error::Timeout);
            }
            return Err(Error::Io(error));
        }
        Ok(buffer[..received as usize].to_vec())
    }
}

impl Drop for RawSocket {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}
