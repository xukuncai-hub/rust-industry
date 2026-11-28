//! End-to-end tests over RTU framing on a Unix socket pair.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use nmodbus_rs::{
    DeviceIdCategory, Error, ExceptionCode, MemoryStore, ModbusClient, RtuSlaveServer,
    RtuTransport, Slave,
};

fn start_rtu(store: MemoryStore) -> ModbusClient<RtuTransport<UnixStream>> {
    let (client, server) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    server
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();

    thread::spawn(move || {
        let mut bus = RtuSlaveServer::new(server, 115_200);
        bus.add_slave(Slave::new(1, store));
        let _ = bus.run();
    });

    ModbusClient::new(RtuTransport::new(client, 115_200))
}

#[test]
fn rtu_full_function_surface() {
    let mut store = MemoryStore::new();
    for (index, register) in store.holding_registers_mut()[..140].iter_mut().enumerate() {
        *register = index as u16;
    }
    for (index, coil) in store.coils_mut()[..16].iter_mut().enumerate() {
        *coil = index % 2 == 0;
    }
    store.fifo_mut().extend_from_slice(&[7, 8, 9]);
    store.server_id_mut().clear();
    store.server_id_mut().extend_from_slice(b"rtu-unit");
    store.set_device_id(0x04, b"RTU bench");

    let mut master = start_rtu(store);

    // Basic reads and writes
    assert_eq!(
        master.read_holding_registers(1, 0, 4).unwrap(),
        vec![0, 1, 2, 3]
    );
    assert_eq!(
        master.read_coils(1, 0, 6).unwrap(),
        vec![true, false, true, false, true, false]
    );
    master.write_single_register(1, 10, 0xCAFE).unwrap();
    assert_eq!(
        master.read_holding_registers(1, 10, 1).unwrap(),
        vec![0xCAFE]
    );
    master.write_single_coil(1, 1, true).unwrap();
    assert_eq!(master.read_coils(1, 0, 2).unwrap(), vec![true, true]);

    // Maximum-size RTU reads/writes: 125 registers, 123 registers, 1968 coils.
    let pattern: Vec<u16> = (0..123).map(|i| i as u16 + 1).collect();
    master.write_multiple_registers(1, 500, &pattern).unwrap();
    let mut expected = pattern.clone();
    expected.extend_from_slice(&[0, 0]);
    assert_eq!(
        master.read_holding_registers(1, 500, 125).unwrap(),
        expected
    );

    let coils = vec![true; 1968];
    master.write_multiple_coils(1, 1000, &coils).unwrap();
    let read_back = master.read_coils(1, 1000, 2000).unwrap();
    assert!(read_back[..1968].iter().all(|value| *value));
    assert!(read_back[1968..].iter().all(|value| !*value));

    // 0x17 read/write, 0x16 mask write
    let read_back = master
        .read_write_multiple_registers(1, 0, 2, 600, &[61, 62])
        .unwrap();
    assert_eq!(read_back, vec![0, 1]);
    assert_eq!(
        master.read_holding_registers(1, 600, 2).unwrap(),
        vec![61, 62]
    );
    master.write_single_register(1, 700, 0x0012).unwrap();
    master.mask_write_register(1, 700, 0x00F2, 0x0025).unwrap();
    assert_eq!(
        master.read_holding_registers(1, 700, 1).unwrap(),
        vec![0x0017]
    );

    // Diagnostics / counters / FIFO / report id / exception status
    assert!(master.return_query_data(1, 0x1234).unwrap());
    let (status, events) = master.get_comm_event_counter(1).unwrap();
    assert_eq!(status, 0);
    assert!(events > 0);
    assert_eq!(master.read_fifo_queue(1, 0).unwrap(), vec![7, 8, 9]);
    assert_eq!(master.report_slave_id(1).unwrap(), b"rtu-unit".to_vec());
    assert_eq!(master.read_exception_status(1).unwrap(), 0);

    // 0x15 write file record over RTU (echo, variable-length framing)
    master
        .write_file_record(1, 1, 2, &[0xDE, 0xAD, 0xBE, 0xEF])
        .unwrap();

    // Device identification (multi-object, variable-length RTU response)
    let basic = master.read_basic_device_identification(1).unwrap();
    assert_eq!(basic[&0x00], "nmodbus-rs");
    let regular = master
        .read_device_identification(1, DeviceIdCategory::Regular, 0)
        .unwrap();
    assert_eq!(regular[&0x04], "RTU bench");

    // Broadcast write then read back
    master.broadcast_write_single_register(800, 8888).unwrap();
    assert_eq!(
        master.read_holding_registers(1, 800, 1).unwrap(),
        vec![8888]
    );

    // Exceptions
    let error = master
        .execute_custom(1, &[0x03, 0xFF, 0xFF, 0x00, 0x02])
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Exception {
            code: ExceptionCode::IllegalDataAddress,
            ..
        }
    ));
    let error = master.execute_custom(1, &[0x63]).unwrap_err();
    assert!(matches!(
        error,
        Error::Exception {
            code: ExceptionCode::IllegalFunction,
            ..
        }
    ));
}

#[test]
fn rtu_rejects_bad_crc() {
    let (client, mut server) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();

    thread::spawn(move || {
        let mut request = [0u8; 8];
        server.read_exact(&mut request).unwrap();
        let mut response = [0x01u8, 0x03, 0x04, 0x00, 0x2A, 0x00, 0x2B, 0x00, 0x00];
        let crc = nmodbus_rs::protocol::crc16(&response[..7]);
        response[7] = crc as u8;
        response[8] = (crc >> 8) as u8;
        response[7] ^= 0xFF;
        server.write_all(&response).unwrap();
    });

    let mut master = ModbusClient::new(RtuTransport::new(client, 115_200));
    let error = master.read_holding_registers(1, 0, 2).unwrap_err();
    assert!(matches!(error, Error::BadCrc { .. }));
}
