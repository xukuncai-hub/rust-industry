//! End-to-end tests against the built-in S7 simulator.

use std::net::SocketAddr;
use std::thread;
use std::time::Duration;

use s7_rs::{
    DataArea, Dtl, Error, Item, MemoryHandle, Plc, RwErrorCode, S7Date, S7DateTime, S7Server,
    ShutdownHandle, Value, VarType, WriteItem,
};

struct TestServer {
    addr: SocketAddr,
    memory: MemoryHandle,
    shutdown: ShutdownHandle,
    join: Option<thread::JoinHandle<s7_rs::Result<()>>>,
}

impl TestServer {
    fn start(pdu_size: u16) -> Self {
        let mut server = S7Server::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let memory = server.memory_handle();
        let shutdown = server.shutdown_handle();
        server.add_db(1, 4096);
        server.set_pdu_size(pdu_size);
        let join = server.serve_in_background().unwrap();
        Self {
            addr,
            memory,
            shutdown,
            join: Some(join),
        }
    }

    fn plc(&self) -> Plc {
        let mut plc = Plc::with_port("127.0.0.1", self.addr.port(), 0, 1).unwrap();
        plc.set_read_timeout(Duration::from_secs(2)).unwrap();
        plc.set_write_timeout(Duration::from_secs(2)).unwrap();
        plc.open().unwrap();
        plc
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

#[test]
fn read_write_all_areas() {
    let server = TestServer::start(960);
    let mut plc = server.plc();
    assert_eq!(plc.max_pdu_size(), 960);

    // Byte-level access
    let pattern: Vec<u8> = (0..32).map(|index| index as u8).collect();
    plc.write_bytes(DataArea::DataBlock, 1, 0, &pattern)
        .unwrap();
    assert_eq!(server.memory.db(1).unwrap()[..32], pattern);
    let mut read_back = [0u8; 32];
    plc.read_bytes(DataArea::DataBlock, 1, 0, &mut read_back)
        .unwrap();
    assert_eq!(read_back, pattern[..]);

    // Scalar types
    plc.write_u16(DataArea::DataBlock, 1, 40, 0x1234).unwrap();
    assert_eq!(plc.read_u16(DataArea::DataBlock, 1, 40).unwrap(), 0x1234);
    plc.write_i16(DataArea::DataBlock, 1, 42, -1234).unwrap();
    assert_eq!(plc.read_i16(DataArea::DataBlock, 1, 42).unwrap(), -1234);
    plc.write_u32(DataArea::DataBlock, 1, 44, 0xDEAD_BEEF)
        .unwrap();
    assert_eq!(
        plc.read_u32(DataArea::DataBlock, 1, 44).unwrap(),
        0xDEAD_BEEF
    );
    plc.write_i32(DataArea::DataBlock, 1, 48, -100_000).unwrap();
    assert_eq!(plc.read_i32(DataArea::DataBlock, 1, 48).unwrap(), -100_000);
    plc.write_f32(DataArea::DataBlock, 1, 52, 3.5).unwrap();
    assert_eq!(plc.read_f32(DataArea::DataBlock, 1, 52).unwrap(), 3.5);
    plc.write_f64(DataArea::DataBlock, 1, 56, 2.25).unwrap();
    assert_eq!(plc.read_f64(DataArea::DataBlock, 1, 56).unwrap(), 2.25);

    // Bits and address strings
    plc.write_bit(DataArea::DataBlock, 1, 30, 3, true).unwrap();
    assert!(plc.read_bit(DataArea::DataBlock, 1, 30, 3).unwrap());
    assert_eq!(plc.read_address("DB1.DBX30.3").unwrap(), Value::Bool(true));
    plc.write_address("DB1.DBW60", Value::U16(0xABCD)).unwrap();
    assert_eq!(plc.read_address("DB1.DBW60").unwrap(), Value::U16(0xABCD));
    assert_eq!(&server.memory.db(1).unwrap()[60..62], &[0xAB, 0xCD]);

    // Markers, inputs, outputs
    plc.write_bit(DataArea::Memory, 0, 10, 0, true).unwrap();
    assert_eq!(plc.read_address("M10.0").unwrap(), Value::Bool(true));
    plc.write_bytes(DataArea::Input, 0, 0, &[1, 2, 3, 4])
        .unwrap();
    let mut inputs = [0u8; 4];
    plc.read_bytes(DataArea::Input, 0, 0, &mut inputs).unwrap();
    assert_eq!(inputs, [1, 2, 3, 4]);
    plc.write_bytes(DataArea::Output, 0, 2, &[9, 8]).unwrap();
    let mut outputs = [0u8; 2];
    plc.read_bytes(DataArea::Output, 0, 2, &mut outputs)
        .unwrap();
    assert_eq!(outputs, [9, 8]);
}

#[test]
fn strings_and_date_types() {
    let server = TestServer::start(960);
    let mut plc = server.plc();

    let c_string = Item::new(DataArea::DataBlock, 1, 100, VarType::String).with_count(10);
    plc.write_item(&c_string, Value::String("hello".into()))
        .unwrap();
    assert_eq!(
        plc.read_item(&c_string).unwrap(),
        Value::String("hello".into())
    );

    let s7_string = Item::new(DataArea::DataBlock, 1, 120, VarType::S7String).with_count(10);
    plc.write_item(&s7_string, Value::S7String("world".into()))
        .unwrap();
    assert_eq!(
        plc.read_item(&s7_string).unwrap(),
        Value::S7String("world".into())
    );
    let db = server.memory.db(1).unwrap();
    assert_eq!(&db[120..125], &[10, 5, b'w', b'o', b'r']);

    let wstring = Item::new(DataArea::DataBlock, 1, 140, VarType::S7WString).with_count(5);
    plc.write_item(&wstring, Value::WString("温度".into()))
        .unwrap();
    assert_eq!(
        plc.read_item(&wstring).unwrap(),
        Value::WString("温度".into())
    );

    let date_time = S7DateTime {
        year: 2026,
        month: 11,
        day: 28,
        hour: 13,
        minute: 45,
        second: 30,
        millisecond: 120,
        weekday: 7,
    };
    let dt_item = Item::new(DataArea::DataBlock, 1, 160, VarType::DateTime);
    plc.write_item(&dt_item, Value::DateTime(date_time))
        .unwrap();
    assert_eq!(plc.read_item(&dt_item).unwrap(), Value::DateTime(date_time));

    let dtl = Dtl {
        year: 2026,
        month: 11,
        day: 28,
        weekday: 7,
        hour: 13,
        minute: 45,
        second: 30,
        nanosecond: 123_456_789,
    };
    let dtl_item = Item::new(DataArea::DataBlock, 1, 180, VarType::DateTimeLong);
    plc.write_item(&dtl_item, Value::Dtl(dtl)).unwrap();
    assert_eq!(plc.read_item(&dtl_item).unwrap(), Value::Dtl(dtl));

    let date = S7Date::from_ymd(2026, 11, 28).unwrap();
    let date_item = Item::new(DataArea::DataBlock, 1, 200, VarType::Date);
    plc.write_item(&date_item, Value::Date(date)).unwrap();
    assert_eq!(plc.read_item(&date_item).unwrap(), Value::Date(date));

    let time_item = Item::new(DataArea::DataBlock, 1, 202, VarType::Time);
    plc.write_item(&time_item, Value::Time(1_500)).unwrap();
    assert_eq!(plc.read_item(&time_item).unwrap(), Value::Time(1_500));

    server.memory.set_timer(0, 0x0123);
    let timer = plc.read_address("T0").unwrap();
    match timer {
        Value::Timer(s5) => assert!((s5.milliseconds - 1_230.0).abs() < f64::EPSILON),
        other => panic!("unexpected timer value {other:?}"),
    }
    server.memory.set_counter(1, 0x1234);
    assert_eq!(plc.read_address("C1").unwrap(), Value::Counter(0x1234));
}

#[test]
fn multi_variable_read_write() {
    let server = TestServer::start(960);
    let mut plc = server.plc();
    server.memory.write_db(
        1,
        0,
        &[0x11, 0x11, 0x00, 0x00, 0x3F, 0xC0, 0x00, 0x00, 0x04],
    );
    server.memory.set_markers(vec![0; 128]);

    let items = [
        Item::new(DataArea::DataBlock, 1, 0, VarType::Word),
        Item::new(DataArea::DataBlock, 1, 4, VarType::Real),
        Item::bit(DataArea::DataBlock, 1, 8, 2).unwrap(),
    ];
    let values = plc.read_items(&items).unwrap();
    assert_eq!(values[0], Value::U16(0x1111));
    assert_eq!(values[1], Value::F32(1.5));
    assert_eq!(values[2], Value::Bool(true));

    let writes = [
        WriteItem::new(
            Item::new(DataArea::DataBlock, 1, 10, VarType::Word),
            Value::U16(0x2222),
        )
        .unwrap(),
        WriteItem::new(
            Item::new(DataArea::DataBlock, 1, 12, VarType::Real),
            Value::F32(2.5),
        )
        .unwrap(),
        WriteItem::new(
            Item::bit(DataArea::DataBlock, 1, 16, 1).unwrap(),
            Value::Bool(true),
        )
        .unwrap(),
    ];
    plc.write_items(&writes).unwrap();

    let db = server.memory.db(1).unwrap();
    assert_eq!(&db[10..12], &[0x22, 0x22]);
    assert_eq!(&db[12..16], &2.5f32.to_be_bytes());
    assert_eq!(db[16] & 0b10, 0b10);

    let marker = Item::new(DataArea::Memory, 0, 4, VarType::Byte);
    plc.write_item(&marker, Value::U8(0x5A)).unwrap();
    assert_eq!(server.memory.markers()[4], 0x5A);
}

#[test]
fn pdu_240_splits_large_transfers() {
    let server = TestServer::start(240);
    let mut plc = server.plc();
    assert_eq!(plc.max_pdu_size(), 240);

    let pattern: Vec<u8> = (0..700).map(|index| (index * 7) as u8).collect();
    plc.write_bytes(DataArea::DataBlock, 1, 100, &pattern)
        .unwrap();
    let db = server.memory.db(1).unwrap();
    assert_eq!(&db[100..800], &pattern[..]);

    let mut read_back = vec![0u8; 700];
    plc.read_bytes(DataArea::DataBlock, 1, 100, &mut read_back)
        .unwrap();
    assert_eq!(read_back, pattern);
}

#[test]
fn reports_item_and_connection_errors() {
    let server = TestServer::start(960);
    let mut plc = server.plc();

    let error = plc
        .read(DataArea::DataBlock, 99, 0, VarType::Byte, 1)
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Item {
            code: RwErrorCode::ObjectDoesNotExist,
            ..
        }
    ));

    let error = plc
        .read(DataArea::DataBlock, 1, 4095, VarType::Word, 1)
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Item {
            code: RwErrorCode::AddressOutOfRange,
            ..
        }
    ));

    let error = plc
        .write(DataArea::DataBlock, 99, 0, VarType::Word, Value::U16(1))
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Item {
            code: RwErrorCode::ObjectDoesNotExist,
            ..
        }
    ));

    let mut disconnected = Plc::new("127.0.0.1", 0, 1).unwrap();
    assert!(matches!(
        disconnected.read_u16(DataArea::DataBlock, 1, 0),
        Err(Error::NotConnected)
    ));

    plc.close();
    assert!(!plc.is_connected());
}
