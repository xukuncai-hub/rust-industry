//! Demo Modbus TCP master.
//!
//! Start `tcp_server` first, then run `cargo run --example tcp_client`.

use std::time::Duration;

use nmodbus_rs::{ModbusClient, TcpTransport};

fn main() -> nmodbus_rs::Result<()> {
    let mut transport = TcpTransport::connect("127.0.0.1:1502")?;
    transport.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut master = ModbusClient::new(transport);

    println!(
        "holding registers 0..4: {:?}",
        master.read_holding_registers(1, 0, 4)?
    );
    println!("coils 0..8: {:?}", master.read_coils(1, 0, 8)?);

    master.write_single_register(1, 0, 42)?;
    println!(
        "holding register 0 after write: {:?}",
        master.read_holding_registers(1, 0, 1)?
    );

    let id = master.read_basic_device_identification(1)?;
    println!("device identification: {id:?}");
    Ok(())
}
