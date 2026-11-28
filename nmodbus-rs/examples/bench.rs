//! Micro benchmark: TCP loopback round-trip, in-process slave dispatch, CRC16.
//!
//! Build and run in release mode:
//! `cargo run --release --example bench`
//!
//! Client-only mode against an already running server (for apples-to-apples
//! comparisons with other client libraries):
//! `cargo run --release --example bench -- client 127.0.0.1:1502`

use std::hint::black_box;
use std::time::{Duration, Instant};

use nmodbus_rs::protocol::crc16;
use nmodbus_rs::{MemoryStore, ModbusClient, Slave, TcpSlaveServer, TcpTransport};

fn report(label: &str, iterations: usize, elapsed: Duration, mut latencies: Vec<u128>) {
    latencies.sort_unstable();
    let total: u128 = latencies.iter().sum();
    let mean = total as f64 / iterations as f64 / 1_000.0;
    let p50 = latencies[iterations / 2] as f64 / 1_000.0;
    let p99 = latencies[iterations * 99 / 100] as f64 / 1_000.0;
    let max = *latencies.last().unwrap() as f64 / 1_000.0;
    println!(
        "{label}: {:.0} ops/s | mean {mean:.1} us | p50 {p50:.1} us | p99 {p99:.1} us | max {max:.1} us",
        iterations as f64 / elapsed.as_secs_f64()
    );
}

fn benchmark_tcp(master: &mut ModbusClient<TcpTransport>, label: &str) -> nmodbus_rs::Result<()> {
    let mut registers = [0u16; 16];

    for _ in 0..2_000 {
        master.read_holding_registers_into(1, 0, &mut registers)?;
    }

    let iterations = 30_000;
    let mut latencies = Vec::with_capacity(iterations);
    let start = Instant::now();
    for _ in 0..iterations {
        let operation = Instant::now();
        master.read_holding_registers_into(1, 0, &mut registers)?;
        latencies.push(operation.elapsed().as_nanos());
    }
    let elapsed = start.elapsed();
    report(label, iterations, elapsed, latencies);
    Ok(())
}

fn main() -> nmodbus_rs::Result<()> {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.len() == 3 && arguments[1] == "client" {
        let mut transport = TcpTransport::connect(&arguments[2])?;
        transport.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut master = ModbusClient::new(transport);
        let label = format!("TCP FC03 (16 regs) -> {}", arguments[2]);
        return benchmark_tcp(&mut master, &label);
    }

    let mut server = TcpSlaveServer::bind("127.0.0.1:0")?;
    let address = server.local_addr().unwrap();
    let shutdown = server.shutdown_handle();

    let mut store = MemoryStore::new();
    for (index, register) in store.holding_registers_mut()[..64].iter_mut().enumerate() {
        *register = index as u16;
    }
    server.add_slave(Slave::new(1, store));
    let join = server.serve_in_background().unwrap();

    let mut transport = TcpTransport::connect(address)?;
    transport.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut master = ModbusClient::new(transport);
    benchmark_tcp(&mut master, "TCP loopback FC03 (16 regs)")?;

    shutdown.shutdown();
    let _ = join.join();

    let mut slave = Slave::new(1, MemoryStore::new());
    let request = [0x03, 0x00, 0x00, 0x00, 0x0A];
    let mut response = [0u8; 253];
    let iterations = 1_000_000;
    let start = Instant::now();
    for _ in 0..iterations {
        let length = slave.process_pdu(&request, false, &mut response).unwrap();
        black_box(&response[..length]);
    }
    let elapsed = start.elapsed();
    let nanos = elapsed.as_nanos() as f64 / iterations as f64;
    println!(
        "In-process slave FC03 (10 regs): {nanos:.0} ns/op | {:.2} M ops/s",
        1_000.0 / nanos
    );

    let frame = [0u8; 253];
    let iterations = 2_000_000u64;
    let start = Instant::now();
    let mut accumulator = 0u16;
    for _ in 0..iterations {
        accumulator ^= crc16(&frame);
    }
    let elapsed = start.elapsed();
    black_box(accumulator);
    let mib = (iterations as f64 * frame.len() as f64) / elapsed.as_secs_f64() / (1024.0 * 1024.0);
    println!("CRC-16/MODBUS (253-byte frames): {mib:.0} MiB/s");

    Ok(())
}
