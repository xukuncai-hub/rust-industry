//! End-to-end tests over real loopback TCP sockets.

use std::net::SocketAddr;
use std::thread;
use std::time::Duration;

use nmodbus_rs::{
    DataStore, DeviceIdCategory, Error, ExceptionCode, MemoryStore, ModbusClient, ShutdownHandle,
    Slave, TcpSlaveServer, TcpTransport,
};

struct TestServer {
    addr: SocketAddr,
    shutdown: ShutdownHandle,
    join: Option<thread::JoinHandle<nmodbus_rs::Result<()>>>,
}

impl TestServer {
    fn start(build: impl FnOnce(&mut TcpSlaveServer)) -> Self {
        let mut server = TcpSlaveServer::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let shutdown = server.shutdown_handle();
        build(&mut server);
        let join = server.serve_in_background().unwrap();
        Self {
            addr,
            shutdown,
            join: Some(join),
        }
    }

    fn client(&self) -> ModbusClient<TcpTransport> {
        client_to(self.addr, Duration::from_secs(2))
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.shutdown();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn client_to(addr: SocketAddr, timeout: Duration) -> ModbusClient<TcpTransport> {
    let mut transport = TcpTransport::connect(addr).unwrap();
    transport.set_read_timeout(Some(timeout)).unwrap();
    ModbusClient::new(transport)
}

fn demo_store() -> MemoryStore {
    let mut store = MemoryStore::new();
    for (index, coil) in store.coils_mut()[..16].iter_mut().enumerate() {
        *coil = index % 2 == 0;
    }
    for (index, input) in store.discrete_inputs_mut()[..16].iter_mut().enumerate() {
        *input = index % 3 == 0;
    }
    for (index, register) in store.holding_registers_mut()[..32].iter_mut().enumerate() {
        *register = 100 + index as u16;
    }
    for (index, register) in store.input_registers_mut()[..32].iter_mut().enumerate() {
        *register = 900 + index as u16;
    }
    store.fifo_mut().extend_from_slice(&[11, 22, 33]);
    store.server_id_mut().clear();
    store.server_id_mut().extend_from_slice(b"unit-one");
    store.set_device_id(0x04, b"Bench");
    store
}

#[test]
fn tcp_full_function_surface() {
    let server = TestServer::start(|server| {
        server.add_slave(Slave::new(1, demo_store()));
        let mut store7 = MemoryStore::new();
        store7.holding_registers_mut()[0] = 7000;
        server.add_slave(Slave::new(7, store7));
    });
    let mut master = server.client();

    // 0x01 / 0x02 reads
    assert_eq!(
        master.read_coils(1, 0, 8).unwrap(),
        vec![true, false, true, false, true, false, true, false]
    );
    assert_eq!(
        master.read_inputs(1, 0, 8).unwrap(),
        vec![true, false, false, true, false, false, true, false]
    );
    let mut coil_slice = [false; 4];
    master.read_coils_into(1, 0, &mut coil_slice).unwrap();
    assert_eq!(coil_slice, [true, false, true, false]);

    // 0x03 / 0x04 reads
    assert_eq!(
        master.read_holding_registers(1, 0, 4).unwrap(),
        vec![100, 101, 102, 103]
    );
    assert_eq!(
        master.read_input_registers(1, 0, 4).unwrap(),
        vec![900, 901, 902, 903]
    );
    let mut register_slice = [0u16; 3];
    master
        .read_input_registers_into(1, 5, &mut register_slice)
        .unwrap();
    assert_eq!(register_slice, [905, 906, 907]);

    // 0x05 / 0x06 writes
    master.write_single_coil(1, 1, true).unwrap();
    assert!(master.read_coils(1, 1, 1).unwrap()[0]);
    master.write_single_register(1, 100, 555).unwrap();
    assert_eq!(master.read_holding_registers(1, 100, 1).unwrap(), vec![555]);

    // 0x0F / 0x10 multiple writes
    let coil_values: Vec<bool> = (0..16).map(|i| i % 2 == 0).collect();
    master.write_multiple_coils(1, 100, &coil_values).unwrap();
    assert_eq!(master.read_coils(1, 100, 16).unwrap(), coil_values);

    let register_values: Vec<u16> = (0..10).map(|i| 500 + i).collect();
    master
        .write_multiple_registers(1, 200, &register_values)
        .unwrap();
    assert_eq!(
        master.read_holding_registers(1, 200, 10).unwrap(),
        register_values
    );

    // 0x17 read/write multiple registers (write happens first)
    let read_back = master
        .read_write_multiple_registers(1, 0, 4, 300, &[9, 8, 7])
        .unwrap();
    assert_eq!(read_back, vec![100, 101, 102, 103]);
    assert_eq!(
        master.read_holding_registers(1, 300, 3).unwrap(),
        vec![9, 8, 7]
    );

    // 0x16 mask write: (0x0012 & 0x00F2) | (0x0025 & !0x00F2) == 0x0017
    master.write_single_register(1, 400, 0x0012).unwrap();
    master.mask_write_register(1, 400, 0x00F2, 0x0025).unwrap();
    assert_eq!(
        master.read_holding_registers(1, 400, 1).unwrap(),
        vec![0x0017]
    );

    // 0x18 FIFO, 0x11 report slave id, 0x07 exception status
    assert_eq!(master.read_fifo_queue(1, 0).unwrap(), vec![11, 22, 33]);
    assert_eq!(master.report_slave_id(1).unwrap(), b"unit-one");
    assert_eq!(master.read_exception_status(1).unwrap(), 0);

    // 0x08 diagnostics and 0x0B/0x0C counters
    assert!(master.return_query_data(1, 0xBEEF).unwrap());
    assert_eq!(master.diagnostics(1, 0x0002, 0).unwrap(), 0);
    let (status, events) = master.get_comm_event_counter(1).unwrap();
    assert_eq!(status, 0);
    assert!(events > 0);
    let log = master.get_comm_event_log(1).unwrap();
    assert_eq!(log.status, 0);
    assert!(log.message_count > 0);
    assert!(log.events.is_empty());

    // 0x15 write file record (echo response)
    master
        .write_file_record(1, 3, 1, &[0x12, 0x34, 0x56, 0x78])
        .unwrap();

    // 0x2B / MEI 0x0E device identification
    let basic = master.read_basic_device_identification(1).unwrap();
    assert_eq!(basic.len(), 3);
    assert_eq!(basic[&0x00], "nmodbus-rs");
    let regular = master
        .read_device_identification(1, DeviceIdCategory::Regular, 0)
        .unwrap();
    assert_eq!(regular[&0x04], "Bench");
    let raw = master
        .read_device_identification_raw(1, DeviceIdCategory::Specific, 0x04)
        .unwrap();
    assert_eq!(raw[&0x04], b"Bench".to_vec());
    let page = master
        .read_device_id_page(1, DeviceIdCategory::Regular, 0)
        .unwrap();
    assert_eq!(page.objects.len(), 4);
    assert!(!page.more_follows);

    // Broadcast reaches every slave and produces no response.
    master.broadcast_write_single_register(600, 4242).unwrap();
    master
        .broadcast_write_multiple_registers(610, &[1, 2, 3])
        .unwrap();
    master.broadcast_write_single_coil(620, true).unwrap();
    assert_eq!(
        master.read_holding_registers(1, 600, 1).unwrap(),
        vec![4242]
    );
    assert_eq!(
        master.read_holding_registers(7, 600, 1).unwrap(),
        vec![4242]
    );
    assert_eq!(
        master.read_holding_registers(1, 610, 3).unwrap(),
        vec![1, 2, 3]
    );
    assert_eq!(master.read_coils(1, 620, 1).unwrap(), vec![true]);

    // Unit isolation
    assert_eq!(master.read_holding_registers(1, 0, 1).unwrap(), vec![100]);
    assert_eq!(master.read_holding_registers(7, 0, 1).unwrap(), vec![7000]);

    // Slave exceptions
    let error = master
        .execute_custom(1, &[0x03, 0xFF, 0xFF, 0x00, 0x02])
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Exception {
            unit: 1,
            code: ExceptionCode::IllegalDataAddress,
            ..
        }
    ));
    let error = master.execute_custom(1, &[0x63]).unwrap_err();
    assert!(matches!(
        error,
        Error::Exception {
            function: 0x63,
            code: ExceptionCode::IllegalFunction,
            ..
        }
    ));
    let error = master
        .execute_custom(1, &[0x03, 0x00, 0x00, 0x00, 0x00])
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Exception {
            code: ExceptionCode::IllegalDataValue,
            ..
        }
    ));

    // Client-side validation
    assert!(matches!(
        master.read_holding_registers(1, 0, 126),
        Err(Error::InvalidArgument(_))
    ));
    assert!(matches!(
        master.read_coils(1, 0, 0),
        Err(Error::InvalidArgument(_))
    ));
    assert!(matches!(
        master.read_coils(1, 0xFFFF, 2),
        Err(Error::InvalidArgument(_))
    ));

    // Unknown unit id: the server stays silent, the client times out.
    let mut silent = client_to(server.addr, Duration::from_millis(200));
    assert!(silent
        .read_holding_registers(99, 0, 1)
        .unwrap_err()
        .is_timeout());
}

#[test]
fn tcp_concurrent_clients() {
    let server = TestServer::start(|server| {
        server.add_slave(Slave::new(1, MemoryStore::new()));
    });

    let mut workers = Vec::new();
    for worker in 0..4u16 {
        let addr = server.addr;
        workers.push(thread::spawn(move || {
            let mut master = client_to(addr, Duration::from_secs(5));
            for index in 0..100u16 {
                let register = 1000 + worker * 100 + index;
                let value = worker * 1000 + index;
                master.write_single_register(1, register, value).unwrap();
                assert_eq!(
                    master.read_holding_registers(1, register, 1).unwrap(),
                    vec![value]
                );
            }
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }

    let mut master = server.client();
    for worker in 0..4u16 {
        let values = master
            .read_holding_registers(1, 1000 + worker * 100, 100)
            .unwrap();
        for (index, value) in values.iter().enumerate() {
            assert_eq!(*value, worker * 1000 + index as u16);
        }
    }
}

#[test]
fn memory_store_file_records() {
    let mut store = MemoryStore::new();
    store.write_file_record(2, 5, &[0xAA, 0xBB]).unwrap();
    assert_eq!(store.file_records()[&(2, 5)], vec![0xAA, 0xBB]);
}
