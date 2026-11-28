//! In-memory L2 bus for tests and demos.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::error::Result;

type Queue = Arc<Mutex<VecDeque<Vec<u8>>>>;

/// A bidirectional frame endpoint connected to one peer.
#[derive(Clone)]
pub struct MemoryEndpoint {
    inbox: Queue,
    peer: Queue,
}

impl MemoryEndpoint {
    /// Sends one Ethernet frame to the peer.
    pub fn send(&self, frame: &[u8]) -> Result<()> {
        self.peer
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push_back(frame.to_vec());
        Ok(())
    }

    /// Receives the next pending frame, if any.
    pub fn receive(&self) -> Option<Vec<u8>> {
        self.inbox
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_front()
    }

    /// Number of pending frames.
    pub fn pending(&self) -> usize {
        self.inbox
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }
}

/// Creates a pair of endpoints connected back-to-back.
pub fn loopback() -> (MemoryEndpoint, MemoryEndpoint) {
    let queue_a: Queue = Arc::new(Mutex::new(VecDeque::new()));
    let queue_b: Queue = Arc::new(Mutex::new(VecDeque::new()));
    (
        MemoryEndpoint {
            inbox: Arc::clone(&queue_a),
            peer: Arc::clone(&queue_b),
        },
        MemoryEndpoint {
            inbox: Arc::clone(&queue_b),
            peer: Arc::clone(&queue_a),
        },
    )
}
