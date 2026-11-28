//! Demo client: reads and writes DB1 on a PLC (or the built-in simulator).
//!
//! `cargo run --example read_db -- <ip> <port>` (defaults: 127.0.0.1 102)

use s7_rs::{DataArea, Item, Plc, Value, VarType, WriteItem};

fn main() -> s7_rs::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let ip = arguments.next().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = arguments
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(102);

    let mut plc = Plc::with_port(ip, port, 0, 1)?;
    plc.open()?;
    println!(
        "connected to {}:{}, negotiated PDU {} bytes",
        plc.ip(),
        plc.port(),
        plc.max_pdu_size()
    );

    println!("DB1.DBW0 = {:?}", plc.read_address("DB1.DBW0")?);
    println!("DB1.DBD2 = {:?}", plc.read_address("DB1.DBD2")?);

    plc.write(DataArea::DataBlock, 1, 0, VarType::Word, Value::U16(0x1234))?;
    plc.write(DataArea::DataBlock, 1, 2, VarType::Real, Value::F32(3.5))?;
    println!(
        "after write: DB1.DBW0 = {:?}, DB1.DBD2 = {:?}",
        plc.read_address("DB1.DBW0")?,
        plc.read(DataArea::DataBlock, 1, 2, VarType::Real, 1)?
    );

    let items = [
        Item::new(DataArea::DataBlock, 1, 0, VarType::Word),
        Item::new(DataArea::DataBlock, 1, 2, VarType::Real),
        Item::bit(DataArea::DataBlock, 1, 6, 0)?,
    ];
    println!("multi read: {:?}", plc.read_items(&items)?);

    let writes = [
        WriteItem::new(
            Item::new(DataArea::DataBlock, 1, 10, VarType::Word),
            Value::U16(0xCAFE),
        )?,
        WriteItem::new(
            Item::new(DataArea::DataBlock, 1, 12, VarType::Real),
            Value::F32(2.5),
        )?,
    ];
    plc.write_items(&writes)?;
    println!(
        "multi write: DB1.DBW10 = {:?}, DB1.DBD12 = {:?}",
        plc.read_address("DB1.DBW10")?,
        plc.read(DataArea::DataBlock, 1, 12, VarType::Real, 1)?
    );

    let pattern: Vec<u8> = (0..700).map(|index| (index * 3) as u8).collect();
    plc.write_bytes(DataArea::DataBlock, 1, 100, &pattern)?;
    let mut read_back = vec![0u8; pattern.len()];
    plc.read_bytes(DataArea::DataBlock, 1, 100, &mut read_back)?;
    assert_eq!(read_back, pattern);
    println!("700-byte chunked read/write: OK");

    plc.close();
    Ok(())
}
