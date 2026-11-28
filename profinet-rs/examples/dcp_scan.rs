//! DCP Identify scanner on a real interface (requires the `raw` feature and
//! CAP_NET_RAW).
//!
//! `sudo cargo run --features raw --example dcp_scan -- eth0`

#[cfg(feature = "raw")]
fn main() -> profinet_rs::Result<()> {
    use std::time::{Duration, Instant};

    use profinet_rs::raw::RawSocket;
    use profinet_rs::{ArConfig, Controller, Error};

    let interface = std::env::args().nth(1).unwrap_or_else(|| "eth0".into());
    let socket = RawSocket::open(&interface)?;
    socket.set_receive_timeout(Duration::from_millis(200))?;

    let controller = Controller::new(
        socket.mac_address()?,
        ArConfig {
            input_frame_id: 0x0100,
            output_frame_id: 0x0101,
            modules: Vec::new(),
        },
    );
    socket.send(&controller.build_identify_request(0x1234_5678))?;
    println!("DCP Identify sent on {interface}, listening 2 s...");

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match socket.receive() {
            Ok(frame) => {
                if let Ok(device) = controller.parse_identify_response(&frame) {
                    println!(
                        "{}  name={:<32} ip={:<15} vendor={} device_id=0x{:04X}",
                        device.mac,
                        device.identity.name,
                        device.identity.ip,
                        device.identity.vendor_name,
                        device.identity.device_id
                    );
                }
            }
            Err(Error::Timeout) => continue,
            Err(error) => {
                eprintln!("receive error: {error}");
                break;
            }
        }
    }
    Ok(())
}

#[cfg(not(feature = "raw"))]
fn main() {
    eprintln!("build with --features raw and run as root: dcp_scan <interface>");
}
