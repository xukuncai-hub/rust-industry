//! Full simulated PROFINET exchange over the in-memory L2 bus:
//! DCP discovery, naming, IP assignment and cyclic RT Class 1 IO.

use profinet_rs::bus::loopback;
use profinet_rs::{ArConfig, Controller, Device, DeviceIdentity, IoModule, MacAddr, RtFrame};

fn main() -> profinet_rs::Result<()> {
    let controller_mac = MacAddr::new([0x02, 0, 0, 0, 0, 1]);
    let device_mac = MacAddr::new([0x02, 0, 0, 0, 0, 2]);
    let ar = ArConfig {
        input_frame_id: 0x8000,
        output_frame_id: 0x8001,
        modules: vec![IoModule {
            slot: 1,
            subslot: 1,
            input_len: 4,
            output_len: 4,
        }],
    };

    let mut device = Device::new(device_mac, DeviceIdentity::new("pn-device"), ar.clone());
    device.set_controller_mac(Some(controller_mac));
    let mut controller = Controller::new(controller_mac, ar);
    let (controller_bus, device_bus) = loopback();

    // DCP Identify
    controller_bus.send(&controller.build_identify_request(1))?;
    let frame = device_bus.receive().unwrap();
    let response = device.handle_frame(&frame)?.unwrap();
    device_bus.send(&response)?;
    let frame = controller_bus.receive().unwrap();
    let discovered = controller.parse_identify_response(&frame)?;
    println!(
        "found {} ({}) vendor={} device_id=0x{:04X}",
        discovered.identity.name,
        discovered.mac,
        discovered.identity.vendor_name,
        discovered.identity.device_id
    );
    controller.set_device_mac(discovered.mac);

    // DCP Set name + IP
    let set = controller.build_set_name(discovered.mac, 2, "line-1-device");
    controller_bus.send(&set)?;
    let frame = device_bus.receive().unwrap();
    let response = device.handle_frame(&frame)?.unwrap();
    device_bus.send(&response)?;
    let frame = controller_bus.receive().unwrap();
    println!("set name: {:?}", controller.parse_set_response(&frame)?);

    let set = controller.build_set_ip(
        discovered.mac,
        3,
        "192.168.1.10".parse().unwrap(),
        "255.255.255.0".parse().unwrap(),
        "192.168.1.1".parse().unwrap(),
    );
    controller_bus.send(&set)?;
    let frame = device_bus.receive().unwrap();
    let response = device.handle_frame(&frame)?.unwrap();
    device_bus.send(&response)?;
    let frame = controller_bus.receive().unwrap();
    println!("set IP: {:?}", controller.parse_set_response(&frame)?);

    // Cyclic IO
    device.set_input(1, 1, &[1, 2, 3, 4])?;
    controller.set_output(1, 1, &[9, 8, 7, 6])?;

    let output = controller.build_output_frame()?;
    controller_bus.send(&output)?;
    let frame = device_bus.receive().unwrap();
    device.handle_frame(&frame)?;
    println!("device output: {:?}", device.output(1, 1).unwrap());

    let input = device.build_input_frame()?.unwrap();
    let parsed = profinet_rs::EthernetFrame::parse(&input)?;
    let rt = RtFrame::parse(&parsed.payload)?;
    device_bus.send(&input)?;
    let frame = controller_bus.receive().unwrap();
    controller.handle_input_frame(&frame)?;
    println!(
        "controller input: {:?} (cycle {})",
        controller.input(1, 1).unwrap(),
        rt.cycle
    );
    println!("device identity after DCP: {:?}", device.identity());
    Ok(())
}
