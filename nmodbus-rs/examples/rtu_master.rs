//! Demo Modbus RTU master.
//!
//! Usage: `cargo run --example rtu_master -- /dev/ttyUSB0 9600`

#[cfg(feature = "serial")]
fn main() -> nmodbus_rs::Result<()> {
    let port = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/dev/ttyUSB0".into());
    let baud = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(9_600);

    let mut master = nmodbus_rs::ModbusClient::new(nmodbus_rs::open_serial(&port, baud)?);
    println!("reading holding registers 0..8 from {port} @ {baud} 8N1");
    println!("{:?}", master.read_holding_registers(1, 0, 8)?);
    Ok(())
}

#[cfg(not(feature = "serial"))]
fn main() {
    eprintln!("rebuild with --features serial to use the RTU example");
}
