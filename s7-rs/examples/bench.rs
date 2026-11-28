//! S7 client micro benchmark.
//!
//! In-process simulator: `cargo run --release --example bench`
//! Client only against a running server: `cargo run --release --example bench -- client 1102`

use std::time::{Duration, Instant};

use s7_rs::{DataArea, Plc, S7Server};

fn report(label: &str, iterations: usize, elapsed: Duration, mut latencies: Vec<u128>) {
    latencies.sort_unstable();
    let mean = latencies.iter().sum::<u128>() as f64 / iterations as f64 / 1_000.0;
    let p50 = latencies[iterations / 2] as f64 / 1_000.0;
    let p99 = latencies[iterations * 99 / 100] as f64 / 1_000.0;
    let max = *latencies.last().unwrap() as f64 / 1_000.0;
    println!(
        "{label}: {:.0} ops/s | mean {mean:.1} us | p50 {p50:.1} us | p99 {p99:.1} us | max {max:.1} us",
        iterations as f64 / elapsed.as_secs_f64()
    );
}

fn bench_reads(plc: &mut Plc, label: &str) -> s7_rs::Result<()> {
    for _ in 0..2_000 {
        plc.read_u16(DataArea::DataBlock, 1, 0)?;
    }
    let iterations = 20_000;
    let mut latencies = Vec::with_capacity(iterations);
    let start = Instant::now();
    for _ in 0..iterations {
        let operation = Instant::now();
        std::hint::black_box(plc.read_u16(DataArea::DataBlock, 1, 0)?);
        latencies.push(operation.elapsed().as_nanos());
    }
    report(label, iterations, start.elapsed(), latencies);
    Ok(())
}

fn bench_writes(plc: &mut Plc) -> s7_rs::Result<()> {
    let iterations = 10_000u16;
    let mut latencies = Vec::with_capacity(usize::from(iterations));
    let start = Instant::now();
    for value in 0..iterations {
        let operation = Instant::now();
        plc.write_u16(DataArea::DataBlock, 1, 0, value)?;
        latencies.push(operation.elapsed().as_nanos());
    }
    report(
        "S7 write word (DB1.DBW0)",
        usize::from(iterations),
        start.elapsed(),
        latencies,
    );
    assert_eq!(plc.read_u16(DataArea::DataBlock, 1, 0)?, iterations - 1);
    Ok(())
}

fn main() -> s7_rs::Result<()> {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.len() == 3 && arguments[1] == "client" {
        let port: u16 = arguments[2]
            .parse()
            .map_err(|_| s7_rs::Error::InvalidArgument("invalid port".into()))?;
        let mut plc = Plc::with_port("127.0.0.1", port, 0, 1)?;
        plc.open()?;
        bench_reads(&mut plc, "S7 read word, external server")?;
        bench_writes(&mut plc)?;
        plc.close();
        return Ok(());
    }

    let mut server = S7Server::bind("127.0.0.1:0")
        .map_err(|error| s7_rs::Error::Connection(error.to_string()))?;
    let address = server
        .local_addr()
        .map_err(|error| s7_rs::Error::Connection(error.to_string()))?;
    let shutdown = server.shutdown_handle();
    server.add_db(1, 4096);
    let join = server
        .serve_in_background()
        .map_err(|error| s7_rs::Error::Connection(error.to_string()))?;

    let mut plc = Plc::with_port("127.0.0.1", address.port(), 0, 1)?;
    plc.open()?;
    println!("negotiated PDU size: {}", plc.max_pdu_size());
    bench_reads(&mut plc, "S7 read word, in-process server")?;
    bench_writes(&mut plc)?;
    plc.close();

    shutdown.shutdown();
    let _ = join.join();
    Ok(())
}
