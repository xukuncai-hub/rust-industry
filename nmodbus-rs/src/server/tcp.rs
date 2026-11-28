//! Modbus TCP slave server (MBAP framing, one thread per connection).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::protocol::MAX_PDU_LEN;
use crate::server::Slave;

const MBAP_HEADER_LEN: usize = 7;

/// Handle used to stop a [`TcpSlaveServer`] accept loop from another thread.
///
/// Established connections are not interrupted; they end when the peer closes
/// the socket.
#[derive(Clone, Debug)]
pub struct ShutdownHandle {
    flag: Arc<AtomicBool>,
}

impl ShutdownHandle {
    /// Requests the accept loop to stop.
    pub fn shutdown(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Returns whether shutdown has been requested.
    pub fn is_shutdown(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// A Modbus TCP slave server.
///
/// Register one or more [`Slave`] instances (one per unit id), then call
/// [`Self::serve`]. Each accepted connection is handled by its own thread and
/// can pipeline requests; the shared slaves are protected by a mutex.
pub struct TcpSlaveServer {
    listener: TcpListener,
    slaves: Vec<Slave>,
    shutdown: Arc<AtomicBool>,
}

impl TcpSlaveServer {
    /// Binds a listening socket. Use port 0 to get an ephemeral port.
    pub fn bind(address: impl ToSocketAddrs) -> Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            slaves: Vec::new(),
            shutdown: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Adds a slave (unit id) to the server. If the same unit id is registered
    /// twice, the last registration wins.
    pub fn add_slave(&mut self, slave: Slave) -> &mut Self {
        self.slaves.push(slave);
        self
    }

    /// Returns the bound address.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Returns a handle that can stop the accept loop.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle {
            flag: Arc::clone(&self.shutdown),
        }
    }

    /// Runs the accept loop until the shutdown handle is triggered.
    pub fn serve(self) -> Result<()> {
        let slaves: Arc<BTreeMap<u8, Mutex<Slave>>> = Arc::new(
            self.slaves
                .into_iter()
                .map(|slave| (slave.unit_id(), Mutex::new(slave)))
                .collect(),
        );

        while !self.shutdown.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _peer)) => {
                    let slaves = Arc::clone(&slaves);
                    std::thread::spawn(move || {
                        let _ = handle_connection(stream, slaves);
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Spawns the accept loop on a background thread.
    pub fn serve_in_background(self) -> std::io::Result<std::thread::JoinHandle<Result<()>>> {
        std::thread::Builder::new()
            .name("modbus-tcp-server".into())
            .spawn(move || self.serve())
    }
}

fn handle_connection(mut stream: TcpStream, slaves: Arc<BTreeMap<u8, Mutex<Slave>>>) -> Result<()> {
    stream.set_nodelay(true)?;
    let mut header = [0u8; MBAP_HEADER_LEN];
    let mut pdu = [0u8; MAX_PDU_LEN];
    let mut response = [0u8; MAX_PDU_LEN];

    loop {
        if !read_header(&mut stream, &mut header)? {
            return Ok(());
        }
        let protocol = u16::from_be_bytes([header[2], header[3]]);
        let length = usize::from(u16::from_be_bytes([header[4], header[5]]));
        let unit = header[6];

        if protocol != 0 || length < 2 || length - 1 > MAX_PDU_LEN {
            return Err(Error::InvalidResponse(format!(
                "invalid MBAP header (protocol {protocol}, length {length})"
            )));
        }
        let pdu_len = length - 1;
        stream.read_exact(&mut pdu[..pdu_len])?;

        if unit == 0 {
            for slave in slaves.values() {
                if let Ok(mut slave) = slave.lock() {
                    let _ = slave.process_pdu(&pdu[..pdu_len], true, &mut response);
                }
            }
            continue;
        }

        let Some(slave) = slaves.get(&unit) else {
            continue;
        };

        let response_len = {
            let Ok(mut slave) = slave.lock() else {
                continue;
            };
            slave.process_pdu(&pdu[..pdu_len], false, &mut response)
        };

        if let Some(response_len) = response_len {
            let mut frame = [0u8; MBAP_HEADER_LEN + MAX_PDU_LEN];
            frame[0..2].copy_from_slice(&header[0..2]);
            frame[2..4].copy_from_slice(&0u16.to_be_bytes());
            frame[4..6].copy_from_slice(&((response_len + 1) as u16).to_be_bytes());
            frame[6] = unit;
            frame[7..7 + response_len].copy_from_slice(&response[..response_len]);
            stream.write_all(&frame[..7 + response_len])?;
        }
    }
}

fn read_header(stream: &mut TcpStream, header: &mut [u8]) -> Result<bool> {
    let mut filled = 0;
    while filled < header.len() {
        match stream.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(Error::TransportClosed),
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(true)
}
