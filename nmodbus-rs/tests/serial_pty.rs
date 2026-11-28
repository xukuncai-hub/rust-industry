//! Real serial-port test over a socat pseudo-terminal pair.
//!
//! Run with: `cargo test --features serial -- --ignored serial_pty`

#![cfg(feature = "serial")]

use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use nmodbus_rs::{open_serial_with_timeout, MemoryStore, ModbusClient, RtuSlaveServer, Slave};

#[test]
#[ignore = "requires socat and PTY support"]
fn serial_pty_roundtrip() {
    let base = std::env::temp_dir().join(format!("nmodbus-rs-pty-{}", std::process::id()));
    let slave_path = base.with_extension("slave");
    let master_path = base.with_extension("master");
    let _ = std::fs::remove_file(&slave_path);
    let _ = std::fs::remove_file(&master_path);

    let mut child = match Command::new("socat")
        .arg(format!("pty,raw,echo=0,link={}", slave_path.display()))
        .arg(format!("pty,raw,echo=0,link={}", master_path.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            eprintln!("socat unavailable ({error}), skipping");
            return;
        }
    };

    let deadline = Instant::now() + Duration::from_secs(3);
    while (!slave_path.exists() || !master_path.exists()) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    if !slave_path.exists() || !master_path.exists() {
        let _ = child.kill();
        panic!("socat did not create the PTY pair");
    }

    let mut store = MemoryStore::new();
    store.holding_registers_mut()[0] = 4321;
    store.coils_mut()[0] = true;

    let mut bus = RtuSlaveServer::open_serial(&slave_path, 9_600).unwrap();
    bus.add_slave(Slave::new(1, store));
    thread::spawn(move || {
        let _ = bus.run();
    });

    let master_transport =
        open_serial_with_timeout(&master_path, 9_600, Duration::from_millis(500)).unwrap();
    let mut master = ModbusClient::new(master_transport);

    assert_eq!(master.read_holding_registers(1, 0, 1).unwrap(), vec![4321]);
    assert_eq!(master.read_coils(1, 0, 1).unwrap(), vec![true]);
    master.write_single_register(1, 0, 1234).unwrap();
    assert_eq!(master.read_holding_registers(1, 0, 1).unwrap(), vec![1234]);

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&slave_path);
    let _ = std::fs::remove_file(&master_path);
}
