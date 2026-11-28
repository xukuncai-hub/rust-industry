# s7-rs

[S7.Net](https://github.com/S7NetPlus/s7netplus)（C#）的 Rust 重写：同步、无强制依赖、`#![forbid(unsafe_code)]` 的西门子 S7 客户端，走 ISO-on-TCP（TPKT/COTP/S7）。

- S7-300/400/1200/1500（以及 S7-200 / Logo 的默认 TSAP）
- COTP 连接握手、S7 通信建立、PDU 大小协商
- DB / 输入 / 输出 / 标志区 / 定时器 / 计数器
- Bit、Byte、Word、DWord、Int、DInt、Real、LReal、String、S7String、WString、DateTime、Date、DTL、Time、S5Time
- 单变量与多变量读写（对应 `ReadMultipleVars` / `Write(DataItem[])`）
- 超过 PDU 的字节读写自动分片
- 内置 S7 模拟从站（用于测试/演示）

## 快速开始

```rust
use s7_rs::{DataArea, Plc, S7Server, Value, VarType};

// 模拟 PLC：DB1 = 1024 字节
let mut server = S7Server::bind("127.0.0.1:1102").unwrap();
server.add_db(1, 1024);
std::thread::spawn(move || server.serve().unwrap());

let mut plc = Plc::with_port("127.0.0.1", 1102, 0, 1).unwrap();
plc.open().unwrap();

plc.write(DataArea::DataBlock, 1, 0, VarType::Word, Value::U16(42)).unwrap();
assert_eq!(plc.read_u16(DataArea::DataBlock, 1, 0).unwrap(), 42);
```

真实 PLC：

```rust
use s7_rs::{DataArea, Plc, VarType};

let mut plc = Plc::new("192.168.0.10", 0, 1).unwrap(); // S7-1200/1500: rack 0, slot 1
plc.open().unwrap();
let speed = plc.read(DataArea::DataBlock, 1, 0, VarType::Real, 1).unwrap();
println!("{speed:?}");
```

S7-300/400 通常为 rack 0 / slot 2。S7-1200/1500 需要在 CPU 保护设置里勾选 “Permit access with PUT/GET”。

常用示例：

```bash
cargo run --example sim_server                  # 模拟 PLC，127.0.0.1:1102
cargo run --example read_db -- 127.0.0.1 1102   # 读写、多变量、700 字节分片
cargo run --release --example bench             # 本机基准（内置从站）
cargo run --release --example bench -- client 1102
```

## 地址语法

| 写法 | 含义 |
|---|---|
| `DB1.DBX0.3` | DB1 第 0 字节第 3 位 |
| `DB1.DBB0` / `DB1.DBW0` / `DB1.DBD0` | DB1 的字节 / 字 / 双字 |
| `IB0` / `IW0` / `ID0`（也接受 `EB/EW/ED`） | 输入区 |
| `QB0` / `QW0` / `QD0`（也接受 `AB/AW/AD`、`OB/OW/OD`） | 输出区 |
| `MB0` / `MW0` / `MD0` | 标志区 |
| `I0.0` / `Q0.0` / `M10.7`（也接受 `E/A/O`） | 位地址 |
| `T5` / `C7`（也接受 `Z7`） | 定时器 / 计数器 |

`DBW` 默认解析为 `Word`，`DBD` 默认解析为 `DWord`（与 S7.Net 一致）；要按 `Real` 读取请用 `Item::new(..., VarType::Real)` 或 `plc.read(..., VarType::Real, 1)`。

## 与 S7.Net 的 API 对照

| S7.Net (C#) | s7-rs |
|---|---|
| `new Plc(CpuType.S71200, ip, 0, 1)` | `Plc::new(ip, 0, 1)` / `Plc::with_cpu(...)` |
| `new Plc(cpu, ip, port, rack, slot)` | `Plc::with_port(ip, port, rack, slot)` |
| `Open()` / `Close()` / `IsConnected` | `open()` / `close()` / `is_connected()` |
| `MaxPDUSize` | `max_pdu_size()` |
| `ReadBytes(DataType, db, start, count)` | `read_bytes(area, db, start, &mut buf)` |
| `WriteBytes(...)` | `write_bytes(...)` |
| `Read(DataType, db, start, VarType, count)` | `read(area, db, start, var_type, count)` |
| `Read("DB1.DBW0")` | `read_address("DB1.DBW0")` |
| `Write(DataType, db, start, value)` | `write(area, db, start, var_type, value)` |
| `WriteBit(...)` | `write_bit(...)` |
| `ReadMultipleVars(List<DataItem>)` | `read_items(&[Item])` |
| `Write(params DataItem[])` | `write_items(&[WriteItem])` |
| `DataType` | `DataArea` |
| `VarType` | `VarType` |
| `S7.Net.Types.*` 转换 | `Value` 变体 + `S7DateTime` / `Dtl` / `S7Date` / `S5Time` |
| `ReadStruct` / `ReadClass` | 未移植：用 `Item` 列表一次读多个字段 |
| `ReadClock` / `WriteClock` / `ReadStatus` | 未实现（SZL/Userdata） |

`Item` 对应 S7.Net 的 `DataItem`：`area/db/start/bit/var_type/count`，可由地址字符串构造：`Item::from_address("DB1.DBW0")?`。

## 验证

```bash
cargo test
# 22 个单元测试 + 5 个模拟器端到端测试 + 1 个文档测试，全部通过
```

双向互操作（本机实测）：

- **S7.Net 0.20.0（C#/.NET 8）→ s7-rs 模拟从站**：PDU 960，单/多变量读、单/多变量写、位与 Real 全部通过。
- **s7-rs 客户端 → Snap7 3.6.0 独立服务端**：协商 PDU 480，单/多变量读写、700 字节分片读写全部通过。

复现 Snap7 验证（可选）：

```bash
python3 -m venv /tmp/snap7venv
/tmp/snap7venv/bin/pip install python-snap7
/tmp/snap7venv/bin/python bench-compare/snap7_server.py     # 监听 1112
cargo run --release --example read_db -- 127.0.0.1 1112
```

## 性能

同一台机器（i5-12450H / Debian 13）、同一个 Rust 模拟从站（服务端绑核 7、客户端绑核 6）、单次字读/写，5 轮交替取中位数：

| 指标 | S7.Net 0.20.0 | s7-rs | 提升 |
|---|---:|---:|---:|
| 读 Word | 68,665 ops/s | 125,873 ops/s | **1.8×** |
| 读平均延迟 / P50 / P99 | 14.4 / 14.2 / 19.1 µs | 7.9 / 7.9 / 8.9 µs | ~1.8× / 2.1× |
| 写 Word | 67,656 ops/s | 126,059 ops/s | **1.9×** |
| 写平均延迟 / P50 / P99 | 14.6 / 14.4 / 19.5 µs | 7.9 / 7.9 / 9.2 µs | ~1.8× / 2.1× |

Rust 客户端 + 内置从站同进程（`taskset -c 6,7`）：读约 123,000 ops/s、写约 124,000 ops/s，P50 8.0 µs，P99 9.4 µs。

复现：

```bash
# Rust 模拟从站（另一个终端）
cargo run --release --example sim_server

# Rust 客户端
taskset -c 6 cargo run --release --example bench -- client 1102

# S7.Net 客户端（需要 .NET 8 SDK）
taskset -c 6 dotnet run -c Release --project bench-compare/csharp -- 1102
```

说明：这是回环微基准，实际 S7-1200/1500 的响应时间由 PLC 扫描周期和网络决定，库开销通常不是主要部分；差异主要来自 C# 每次调用的对象/数组分配与协议栈开销。

## 设计要点

- 请求/响应 PDU 严格按 S7 帧格式编码；校验 TPKT 长度、COTP PDU 类型、S7 消息类型、错误类/错误码、逐项返回码。
- COTP TSDU 支持分段重组。
- 读取按 S7.Net 的方式：位读先读所在字节再本地取位（PLC 的位读响应会归一化成 0/1）。
- 字节读写按协商 PDU 自动分片（读 `PDU-18`、写 `PDU-35`）。
- 多变量请求会先检查 PDU 上限，避免 S7.Net 的运行时异常路径。
- 数据类型转换集中在 `types.rs`：BCD 时间、DTL、IEC 日期、S5TIME、S7 STRING/WSTRING 等。
- 无 `unsafe`、无强制依赖；纯 `std` TCP。

## 限制

- 同步 API；未提供 S7.Net 的 `*Async`（可用线程包装）。
- 未实现反射式 `ReadStruct` / `ReadClass`，请用 `read_items` 组合字段。
- 未实现 `ReadClock` / `WriteClock` / `ReadStatus`（SZL/Userdata）。
- 定时器/计数器：读支持（`T5`、`C7`）；写只支持普通字节区。
- 多变量请求不会自动拆分，超过 PDU 会返回 `Error::PduLimit`（与 S7.Net 的断言行为对应）。
- 模拟器仅供测试/演示，未做安全加固；真实 PLC 需允许 PUT/GET。
- S7 STRING 使用 ASCII 编码（非 ASCII 字符写为 `?`）；WSTRING 使用 UTF-16BE。

## 工程结构

```
src/
  client.rs    Plc 客户端（连接、读写、多变量、类型便捷方法）
  protocol.rs  TPKT/COTP/S7 帧编解码、PDU 解析
  address.rs   DataArea / Item / 地址字符串解析
  types.rs     VarType、Value、S7 时间/字符串类型转换
  sim.rs       测试用 S7 从站模拟器
examples/      sim_server、read_db、bench
tests/         端到端测试（模拟器）
bench-compare/ S7.Net 对比基准 + Snap7 服务端脚本
```

许可：MIT OR Apache-2.0。