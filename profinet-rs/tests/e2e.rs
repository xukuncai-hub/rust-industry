//! End-to-end PROFINET tests over the in-memory L2 bus.

use profinet_rs::bus::{loopback, MemoryEndpoint};
use profinet_rs::dcp::{self, DcpBlockError, OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME};
use profinet_rs::eth::ETHERTYPE_PROFINET;
use profinet_rs::rt::DATA_STATUS_OK;
use profinet_rs::{
    ArConfig, Controller, Device, DeviceIdentity, EthernetFrame, IoModule, MacAddr, RtFrame,
};

const CONTROLLER_MAC: MacAddr = MacAddr::new([0x02, 0x00, 0x00, 0x00, 0x00, 0x01]);
const DEVICE_MAC: MacAddr = MacAddr::new([0x02, 0x00, 0x00, 0x00, 0x00, 0x02]);

fn ar_config() -> ArConfig {
    ArConfig {
        input_frame_id: 0x8000,
        output_frame_id: 0x8001,
        modules: vec![
            IoModule {
                slot: 1,
                subslot: 1,
                input_len: 4,
                output_len: 4,
            },
            IoModule {
                slot: 1,
                subslot: 2,
                input_len: 0,
                output_len: 2,
            },
        ],
    }
}

struct Rig {
    device: Device,
    controller: Controller,
    controller_bus: MemoryEndpoint,
    device_bus: MemoryEndpoint,
}

impl Rig {
    fn new() -> Self {
        let ar = ar_config();
        ar.validate().unwrap();
        let mut device = Device::new(DEVICE_MAC, DeviceIdentity::new("pn-device"), ar.clone());
        device.set_controller_mac(Some(CONTROLLER_MAC));
        let mut controller = Controller::new(CONTROLLER_MAC, ar);
        controller.set_device_mac(DEVICE_MAC);
        let (controller_bus, device_bus) = loopback();
        Self {
            device,
            controller,
            controller_bus,
            device_bus,
        }
    }

    /// Moves one frame controller -> device and returns the optional response.
    fn controller_to_device(&mut self, request: &[u8]) -> Option<Vec<u8>> {
        self.controller_bus.send(request).unwrap();
        let frame = self.device_bus.receive().expect("device received no frame");
        self.device.handle_frame(&frame).unwrap()
    }

    /// Moves one frame device -> controller.
    fn device_to_controller(&mut self, request: &[u8]) {
        self.device_bus.send(request).unwrap();
        let frame = self
            .controller_bus
            .receive()
            .expect("controller received no frame");
        self.controller.handle_input_frame(&frame).unwrap();
    }
}

#[test]
fn dcp_discovery_and_configuration() {
    let mut rig = Rig::new();

    let request = rig.controller.build_identify_request(0x1000);
    let response = rig
        .controller_to_device(&request)
        .expect("no identify response");
    rig.device_bus.send(&response).unwrap();
    let response = rig.controller_bus.receive().unwrap();
    let discovered = rig.controller.parse_identify_response(&response).unwrap();
    assert_eq!(discovered.mac, DEVICE_MAC);
    assert_eq!(discovered.identity.name, "pn-device");
    assert_eq!(discovered.identity.device_id, 0x0001);

    let request = rig
        .controller
        .build_set_name(DEVICE_MAC, 0x1001, "line-1-device");
    let response = rig.controller_to_device(&request).unwrap();
    let results = rig.controller.parse_set_response(&response).unwrap();
    assert_eq!(results[0].error, DcpBlockError::NoError);
    assert_eq!(rig.device.identity().name, "line-1-device");

    let request = rig.controller.build_set_ip(
        DEVICE_MAC,
        0x1002,
        "192.168.1.10".parse().unwrap(),
        "255.255.255.0".parse().unwrap(),
        "192.168.1.1".parse().unwrap(),
    );
    let response = rig.controller_to_device(&request).unwrap();
    let results = rig.controller.parse_set_response(&response).unwrap();
    assert_eq!(results[0].error, DcpBlockError::NoError);
    assert_eq!(rig.device.identity().ip.to_string(), "192.168.1.10");

    let request = rig.controller.build_set_start(DEVICE_MAC, 0x1003);
    let response = rig.controller_to_device(&request).unwrap();
    let results = rig.controller.parse_set_response(&response).unwrap();
    assert_eq!(results[0].error, DcpBlockError::NoError);
    assert!(rig.device.is_running());
}

#[test]
fn identify_filters_are_honored() {
    let mut rig = Rig::new();

    let blocks = dcp::encode_block(OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME, b"other-device");
    let payload = dcp::build_message(
        dcp::FRAME_ID_IDENTIFY_REQUEST,
        dcp::SERVICE_IDENTIFY,
        dcp::SERVICE_TYPE_REQUEST,
        1,
        0,
        &blocks,
    );
    let request = EthernetFrame::new(
        MacAddr::PROFINET_MULTICAST,
        CONTROLLER_MAC,
        ETHERTYPE_PROFINET,
        payload,
    )
    .encode();
    assert!(rig.controller_to_device(&request).is_none());

    let blocks = dcp::encode_block(OPTION_DEVICE_PROPERTIES, SUBOPTION_NAME, b"pn-device");
    let payload = dcp::build_message(
        dcp::FRAME_ID_IDENTIFY_REQUEST,
        dcp::SERVICE_IDENTIFY,
        dcp::SERVICE_TYPE_REQUEST,
        2,
        0,
        &blocks,
    );
    let request = EthernetFrame::new(
        MacAddr::PROFINET_MULTICAST,
        CONTROLLER_MAC,
        ETHERTYPE_PROFINET,
        payload,
    )
    .encode();
    assert!(rig.controller_to_device(&request).is_some());
}

#[test]
fn cyclic_io_exchange() {
    let mut rig = Rig::new();
    rig.device.set_input(1, 1, &[1, 2, 3, 4]).unwrap();
    rig.controller.set_output(1, 1, &[9, 8, 7, 6]).unwrap();
    rig.controller.set_output(1, 2, &[0xAA, 0xBB]).unwrap();

    let output_frame = rig.controller.build_output_frame().unwrap();
    let parsed = EthernetFrame::parse(&output_frame).unwrap();
    assert_eq!(parsed.dst, DEVICE_MAC);
    assert_eq!(parsed.src, CONTROLLER_MAC);
    rig.controller_bus.send(&output_frame).unwrap();
    let frame = rig.device_bus.receive().unwrap();
    assert!(rig.device.handle_frame(&frame).unwrap().is_none());
    assert_eq!(rig.device.output(1, 1), Some(&[9u8, 8, 7, 6][..]));
    assert_eq!(rig.device.output(1, 2), Some(&[0xAA, 0xBB][..]));
    assert_eq!(rig.device.output_iops(1, 1), Some(profinet_rs::IOPS_GOOD));

    rig.device.set_input(1, 1, &[5, 6, 7, 8]).unwrap();
    let input_frame = rig.device.build_input_frame().unwrap().unwrap();
    let parsed = EthernetFrame::parse(&input_frame).unwrap();
    assert_eq!(parsed.dst, CONTROLLER_MAC);
    assert_eq!(parsed.src, DEVICE_MAC);
    let rt = RtFrame::parse(&parsed.payload).unwrap();
    assert_eq!(rt.frame_id, 0x8000);
    assert_eq!(rt.cycle, 1);
    assert_eq!(rt.data_status, DATA_STATUS_OK);
    rig.device_to_controller(&input_frame);
    assert_eq!(rig.controller.input(1, 1), Some(&[5u8, 6, 7, 8][..]));
    assert_eq!(
        rig.controller.input_iops(1, 1),
        Some(profinet_rs::IOPS_GOOD)
    );
    assert!(rig.controller.input_fresh());

    // Second cycle increments the device cycle counter.
    let input_frame = rig.device.build_input_frame().unwrap().unwrap();
    let rt = RtFrame::parse(&EthernetFrame::parse(&input_frame).unwrap().payload).unwrap();
    assert_eq!(rt.cycle, 2);

    // Stop disables cyclic input frames.
    rig.device.set_running(false);
    assert!(rig.device.build_input_frame().unwrap().is_none());
}

#[test]
fn invalid_set_requests_are_rejected_per_block() {
    let mut rig = Rig::new();
    let original_name = rig.device.identity().name.clone();
    let request = rig
        .controller
        .build_set_name(DEVICE_MAC, 0x2000, "bad name");
    let response = rig.controller_to_device(&request).unwrap();
    let results = rig.controller.parse_set_response(&response).unwrap();
    assert_eq!(results[0].error, DcpBlockError::SetNotPossible);
    assert_eq!(rig.device.identity().name, original_name);
}

#[test]
fn malformed_frames_are_reported() {
    let mut rig = Rig::new();
    assert!(rig.device.handle_frame(&[0x00, 0x01]).is_err());

    let bad_frame = EthernetFrame::new(
        DEVICE_MAC,
        MacAddr::new([0x02, 0, 0, 0, 0, 9]),
        ETHERTYPE_PROFINET,
        vec![0x80, 0x01, 0x01],
    )
    .encode();
    rig.controller_bus.send(&bad_frame).unwrap();
    let frame = rig.device_bus.receive().unwrap();
    assert!(rig.device.handle_frame(&frame).is_err());

    let mut wrong_source =
        EthernetFrame::parse(&rig.device.build_input_frame().unwrap().unwrap()).unwrap();
    wrong_source.src = MacAddr::new([0x02, 0, 0, 0, 0, 0x77]);
    rig.controller
        .handle_input_frame(&wrong_source.encode())
        .unwrap_err();
}

#[test]
fn signal_and_stop_control() {
    let mut rig = Rig::new();
    let stop = dcp::SetBlock::control(dcp::SUBOPTION_CONTROL_STOP);
    let signal = dcp::SetBlock::control(dcp::SUBOPTION_CONTROL_SIGNAL);
    let request = rig
        .controller
        .build_set_blocks(DEVICE_MAC, 0x3000, &[stop, signal]);
    let response = rig.controller_to_device(&request).unwrap();
    let results = rig.controller.parse_set_response(&response).unwrap();
    assert!(results.iter().all(|r| r.error == DcpBlockError::NoError));
    assert!(!rig.device.is_running());
    assert_eq!(rig.device.signal_count(), 1);
}
