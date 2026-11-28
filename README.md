# rust-industry

> **项目状态：WIP / 持续完善中，并非完成品。**
> 接口、协议覆盖、测试和文档都会继续调整；请勿直接用于生产、安全联锁或未经评估的工业现场。EtherCAT 尚未开始。

Rust 工业通信库的实验性合集。每个子目录是一个独立 crate，可单独使用。

| 项目 | 说明 | 状态 | 对标 |
|---|---|---|---|
| [nmodbus-rs](./nmodbus-rs) | Modbus TCP / RTU，主站 + 从站，完整功能码、诊断、设备识别 | 可用，持续完善 | NModbus（C#） |
| [s7-rs](./s7-rs) | 西门子 S7 客户端：DB/输入/输出/标志区/定时器/计数器、多变量、ISO-on-TCP | 可用，持续完善 | S7.Net / s7netplus（C#） |
| [profinet-rs](./profinet-rs) | PROFINET 核心子集：DCP 发现/设名/IP、RT Class 1 周期 IO、设备与模拟控制器 | 早期核心子集 | Darra.Profinet.Slave（C#，分阶段对标） |

EtherCAT 主站计划后续加入。

## 项目状态（WIP）

这是个人学习与工程验证项目，**不是完成品，也没有工业认证**。当前真实状态：

- `nmodbus-rs`：TCP/RTU 主站与从站核心已完成并通过模拟器及 Arduino Nano USB-TTL 台架测试（14 项功能、连续轮询 0 错误）；但尚无 Modbus ASCII / UDP / 异步，且未在真实 RS-485 多从站、隔离、EMC 环境下验证。
- `s7-rs`：读写核心已通过内置模拟器与 Snap7 独立服务端验证；尚未在真实西门子 PLC 上做长时间联调，也未实现 `ReadClock/WriteClock/ReadStatus` 和反射式 `ReadStruct/ReadClass`。
- `profinet-rs`：仅是可运行核心子集，RT 帧目前只与模拟控制器交换；RPC Connect、报警、LLDP、GSD、IRT 等均未实现，**不能直接接管真实 PLC 的周期 AR**。
- `EtherCAT`：尚未开始。
- README 中的性能数字都是实验室回环微基准，不代表工业现场吞吐、实时性或可靠性。

## 测试与示例

```bash
cd nmodbus-rs && cargo test
cd ../s7-rs && cargo test
cd ../profinet-rs && cargo test
```

```bash
# Modbus TCP 演示
cd nmodbus-rs && cargo run --example tcp_server
# S7 模拟器 + 客户端
cd s7-rs && cargo run --example sim_server
cd s7-rs && cargo run --example read_db -- 127.0.0.1 1102
# PROFINET 内存总线全流程
cd profinet-rs && cargo run --example in_memory
```

## 实验性性能数据（非工业现场指标）

同机回环、固定 CPU 核心、交替多轮取中位数：

- **nmodbus-rs vs NModbus 3.0.83**：TCP FC03 读 16 寄存器，130,587 vs 31,191 ops/s（约 **4.2×**），P99 9.1 vs 45.3 µs。
- **s7-rs vs S7.Net 0.20.0**：同一 Rust 从站上，读 Word 125,873 vs 68,665 ops/s（约 **1.8×**），写 Word 约 **1.9×**。
- 详细条件与复现方式见各项目 README。

## 范围说明

- `nmodbus-rs`：同步 API，未实现 Modbus ASCII / UDP / 异步。
- `s7-rs`：同步 API；未移植反射式 `ReadStruct/ReadClass`、`ReadClock/ReadStatus`。
- `profinet-rs`：当前为可运行核心子集；未实现 RPC Connect、报警、LLDP、GSD、IRT，RT 帧暂只与模拟控制器交换，未做真实 PLC 联调。
- 所有库均带单元/端到端测试；PROFINET 真实网卡访问需 `CAP_NET_RAW`。

## 许可

MIT OR Apache-2.0，见 [LICENSE-MIT](./LICENSE-MIT) 与 [LICENSE-APACHE](./LICENSE-APACHE)。