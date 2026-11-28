# nmodbus-rs

[NModbus](https://github.com/NModbus/NModbus)（C#）的 Rust 重写：同步 API、Modbus TCP / RTU、主站与从站，覆盖 NModbus 的功能码并补齐经典诊断、掩码写、FIFO、设备识别等扩展。

- `#![forbid(unsafe_code)]`，核心零依赖（串口适配用可选 `serial2`）
- 请求 PDU 使用 253 字节栈缓冲，请求路径无堆分配；`*_into` 变体直接写入调用方切片
- TCP 校验事务号 / 协议号 / 单元号；启用 `TCP_NODELAY`
- RTU 按功能码推断响应长度、CRC-16/MODBUS 查表、3.5 字符静默间隔、超时重试
- 从站数据模型可用 `MemoryStore`，也可实现 `DataStore` 对接真实 PLC/IO
- 线程安全的 TCP 从站（每连接一线程，支持多单元、广播）

## 支持范围

| 功能码 | 名称 | 主站 | 从站 |
|---|---|:---:|:---:|
| 0x01 / 0x02 | 读线圈 / 读离散输入 | ✅ | ✅ |
| 0x03 / 0x04 | 读保持寄存器 / 读输入寄存器 | ✅ | ✅ |
| 0x05 / 0x06 | 写单线圈 / 写单寄存器 | ✅ | ✅ |
| 0x07 | 读异常状态 | ✅ | ✅ |
| 0x08 | 诊断（回显、计数器、监听模式） | ✅ | ✅ |
| 0x0B / 0x0C | 通信事件计数 / 事件日志 | ✅ | ✅ |
| 0x0F / 0x10 | 写多线圈 / 写多寄存器 | ✅ | ✅ |
| 0x11 | 报告从站 ID | ✅ | ✅ |
| 0x15 | 写文件记录 | ✅ | ✅ |
| 0x16 | 掩码写寄存器 | ✅ | ✅ |
| 0x17 | 读/写多寄存器 | ✅ | ✅ |
| 0x18 | 读 FIFO 队列 | ✅ | ✅ |
| 0x2B / MEI 0x0E | 读设备识别 | ✅ | ✅ |
| 自定义 PDU | `execute_custom` / `CustomPduHandler` | ✅ | ✅ |
| 广播（单元 0） | 写单寄存器（NModbus 同名）及额外写操作 | ✅ | ✅ |

传输层：Modbus TCP、Modbus RTU（任意 `Read + Write` 流）、串口（默认 `serial` feature，8N1）。

## 快速开始

### TCP 从站 + 主站

```rust
use std::time::Duration;
use nmodbus_rs::{MemoryStore, ModbusClient, Slave, TcpSlaveServer, TcpTransport};

let mut store = MemoryStore::new();
store.holding_registers_mut()[0] = 42;

let mut server = TcpSlaveServer::bind("127.0.0.1:1502").unwrap();
let shutdown = server.shutdown_handle();
server.add_slave(Slave::new(1, store));
server.serve_in_background().unwrap();

let mut transport = TcpTransport::connect("127.0.0.1:1502").unwrap();
transport.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
let mut master = ModbusClient::new(transport);
assert_eq!(master.read_holding_registers(1, 0, 1).unwrap(), vec![42]);
shutdown.shutdown();
```

### RTU 主站（真实串口）

```rust
use nmodbus_rs::{open_serial, ModbusClient};

let mut master = ModbusClient::new(open_serial("/dev/ttyUSB0", 9_600).unwrap());
let registers = master.read_holding_registers(1, 0, 10).unwrap();
println!("{registers:?}");
```

### RTU 从站

```rust
use nmodbus_rs::{MemoryStore, RtuSlaveServer, Slave};

let mut bus = RtuSlaveServer::open_serial("/dev/ttyS0", 9_600).unwrap();
bus.add_slave(Slave::new(1, MemoryStore::new()));
bus.run().unwrap();
```

示例程序：

```bash
cargo run --example tcp_server      # 127.0.0.1:1502
cargo run --example tcp_client
cargo run --example rtu_master -- /dev/ttyUSB0 9600
```

## 与 NModbus 的 API 对照

| NModbus (C#) | nmodbus-rs |
|---|---|
| `IModbusMaster` / `ModbusIpMaster` | `ModbusClient<TcpTransport>` |
| `ModbusSerialMaster` | `ModbusClient<RtuTransport<SerialPort>>` |
| `ModbusFactory.CreateRtuMaster(port)` | `ModbusClient::new(open_serial(path, baud)?)` |
| `ReadCoils` / `ReadInputs` | `read_coils` / `read_inputs`（别名 `read_discrete_inputs`） |
| `ReadHoldingRegisters` / `ReadInputRegisters` | `read_holding_registers` / `read_input_registers` |
| `WriteSingleCoil` / `WriteSingleRegister` | `write_single_coil` / `write_single_register` |
| `WriteMultipleCoils` / `WriteMultipleRegisters` | `write_multiple_coils` / `write_multiple_registers` |
| `ReadWriteMultipleRegisters` | `read_write_multiple_registers` |
| `WriteFileRecord` | `write_file_record` |
| `ExecuteCustomMessage` | `execute_custom` |
| `ReadDeviceIdentification` / `ReadBasicDeviceIdentification` | `read_device_identification` / `read_basic_device_identification` |
| `BroadcastWriteSingleRegister` | `broadcast_write_single_register`（另有单线圈/多线圈/多寄存器广播） |
| `IModbusSlave` / `ModbusSlave` | `Slave` |
| `ISlaveDataStore` / `DefaultSlaveDataStore` | `DataStore` / `MemoryStore` |
| `ModbusTcpSlave` | `TcpSlaveServer` |
| `ModbusSerialSlave` | `RtuSlaveServer` |
| `SlaveException` + `SlaveExceptionCodes` | `Error::Exception { unit, function, code: ExceptionCode }` |

旧版 NModbus 主站中的 `ReadExceptionStatus`、`Diagnostics`、`GetCommEventCounter`、`GetCommEventLog`、`ReportSlaveId`、`MaskWriteRegister`、`ReadFifoQueue` 也已提供（部分在当前 NModbus 接口中已移除）。

## 性能

固定到同一组 CPU 核心（`taskset -c 6,7`）、`127.0.0.1` 回环、release 构建（thin LTO、`codegen-units = 1`）实测：

| 场景 | 结果 |
|---|---|
| TCP FC03 往返（16 寄存器，单连接） | **130,587 ops/s**，均值 7.6 µs，P50 7.5 µs，P99 9.1 µs |
| 从站协议核心 FC03（10 寄存器，无 I/O） | **11 ns/op**（约 9100 万次/秒） |
| CRC-16/MODBUS（253 字节帧） | **481 MiB/s** |

### 与 NModbus（C#）同机对比

条件：Intel i5-12450H / Debian 13 / 内核 6.12；两端都绑定 CPU 6、7；同一负载（FC03 读 16 个保持寄存器，5,000 次预热后测 30,000 次，TCP 回环），交替重复取中位数。C# 为 **.NET 8.0.428 + NModbus 3.0.83**（NuGet 最新稳定版），Rust 为 release 构建。

| 指标（客户端 + 自家从站） | NModbus (C#) | nmodbus-rs (Rust) | 提升 |
|---|---:|---:|---:|
| 吞吐 | 31,191 ops/s | 130,587 ops/s | **4.2×** |
| 平均延迟 | 31.5 µs | 7.6 µs | **4.1×** |
| P50 | 30.5 µs | 7.5 µs | **4.1×** |
| P99 | 45.3 µs | 9.1 µs | **5.0×** |
| 5 轮吞吐范围 | 19.4k–32.7k | 126.2k–132.0k | — |

拆分到同一 Rust 从站上，只比较客户端：

| 客户端 | 吞吐 | P50 | P99 |
|---|---:|---:|---:|
| Rust nmodbus-rs | ~131,000 ops/s | 7.5 µs | 9.2 µs |
| NModbus 3.0.83 | ~77,500 ops/s | 11.7 µs | 20.4 µs |

同一个 NModbus 客户端分别连两种从站：C# 从站 31k、Rust 从站 77k —— 传统方案的主要瓶颈在 NModbus 服务端（约 2.5× 差距）；客户端侧 Rust 约快 1.7×。

注意这是回环微基准。RTU 在 9600 波特率下每帧约 10 ms 由波特率决定，库再快也不会让总线快 4 倍；收益主要体现在 TCP/网关、高轮询频率和多从站场景。

复现：

```bash
# 完整栈基线
cargo run --release --example bench

# NModbus 本地基线（需要 .NET 8 SDK）
dotnet run -c Release --project bench-compare/csharp -- local

# 同一 Rust 从站，对比两个客户端
cargo run --release --example tcp_server
cargo run --release --example bench -- client 127.0.0.1:1502
dotnet run -c Release --project bench-compare/csharp -- client 1502
```

优化点：

- 请求 PDU 全部在栈上编码，客户端/从站热路径不分配（`read_*_into` 直接解码到调用方缓冲区）
- 位打包/解包按 LSB-first 逐位处理，线圈读写无中间对象
- CRC 使用 256 项常量表，编译期生成
- RTU 一次事务按功能码预推断帧长，减少串口读系统调用；主站与从站都遵守 3.5 字符静默间隔
- TCP 连接禁用 Nagle，响应单次 `write_all` 发出，MBAP 头严格校验
- 服务端每连接一个线程，从站状态由 `Mutex` 保护，协议处理本身不加锁

## 测试

```bash
cargo test --all-targets
# 14 个单元测试 + 3 个 TCP 端到端 + 2 个 RTU 端到端 = 19 通过

cargo test --test serial_pty -- --ignored
# 真实串口路径：socat 生成 PTY 对，8N1/9600 下读写验证，1 通过
```

TCP 测试覆盖全部功能码、最大帧（125 寄存器 / 123 寄存器 / 1968 线圈）、异常码、广播、单元隔离、4 客户端并发；RTU 测试额外覆盖 CRC 损坏、变长设备识别响应与最大 RTU ADU（255 字节）。

## 与 NModbus 的差异与限制

- 同步 API；NModbus 的 `*Async` 未移植（可用线程/异步运行时包裹）。
- 未实现 Modbus ASCII 与 Modbus UDP（NModbus 支持）。
- 未实现读文件记录（0x14）；写文件记录（0x15）已实现。
- TCP 从站每连接一线程；`ShutdownHandle` 只停止 accept 循环，不主动断开已建立连接。
- 从站设备识别在 NModbus 当前版本仅主站侧实现，本库补上了从站响应。
- 诊断子功能中的 ASCII 专用项未做特殊处理，按 NModbus 风格回显；计数器项为真实统计。
- 单元号不做 1..247 的严格限制（0 表示广播），与 NModbus 行为一致。
- RTU 依赖流的读超时来判定帧结束，使用自定义流时必须先设置。
- `serial` feature 使用 `serial2`（不依赖 libudev），默认开启。

## 工程结构

```
src/
  client.rs          主站（全部功能码）
  protocol.rs        功能码、限额、CRC、位打包
  transport/         TCP、RTU、串口适配
  server/
    data_store.rs    DataStore trait + MemoryStore
    slave.rs         从站请求处理、诊断计数、设备识别
    tcp.rs           TCP 从站服务器
    rtu.rs           RTU 从站服务器
tests/               TCP/RTU/串口端到端测试
examples/            TCP 主从站、RTU 主站、bench
```

许可：MIT OR Apache-2.0。