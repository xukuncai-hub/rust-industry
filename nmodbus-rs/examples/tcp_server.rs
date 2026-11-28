//! Demo Modbus TCP slave server.
//!
//! Run with `cargo run --example tcp_server`, then use any Modbus TCP client
//! (or the `tcp_client` example) against 127.0.0.1:1502, unit id 1.

use nmodbus_rs::{MemoryStore, Slave, TcpSlaveServer};

fn main() -> nmodbus_rs::Result<()> {
    let mut store = MemoryStore::new();
    store.holding_registers_mut()[0] = 1234;
    store.coils_mut()[0] = true;
    store.set_device_id(0x04, b"nmodbus-rs demo");

    let mut server = TcpSlaveServer::bind("127.0.0.1:1502")?;
    server.add_slave(Slave::new(1, store));
    println!("Modbus TCP slave listening on {}", server.local_addr()?);
    server.serve()
}
