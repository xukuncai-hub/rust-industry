# profinet-rs

PROFINET 的 Rust 实现，当前交付 **可运行核心子集**：

- Ethernet II / 802.1Q 帧编解码
- **DCP**：Identify（发现）、Identify 过滤、Identify 响应；Set 设名（NameOfStation）、设 IP 参数、Control Start/Stop/Signal；Set 响应
- **RT Class 1 周期 IO**：FrameID、IO 数据 + IOPS、周期计数、DataStatus、TransferStatus
- **IO 设备（从站）** 与 **模拟 IO 控制器（主站）**，可完成发现 → 设名/IP → 周期输入输出交换
- 内存 L2 总线（测试/演示，无需 root）
- 可选 `raw` feature：Linux AF_PACKET 真实网卡发送/接收，附 DCP 扫描工具

暂不包含（后续阶段）：PROFINET RPC/CM `Connect`、Parameter End、Application Ready、报警、LLDP、GSD 解析、RT Class 2/3、IRT、冗余。**由于没有 RPC 连接建立，RT 周期帧目前只与模拟控制器（或双方另行配置 AR 的实现）交换，不能直接接管真实 PLC 的周期性 AR。**

## 快速开始（内存总线）

```rust
use profinet_rs::bus::loopback;
use profinet_rs::{ArConfig, Controller, Device, DeviceIdentity, IoModule, MacAddr};

let controller_mac = MacAddr::new([0x02, 0, 0, 0, 0, 1]);
let device_mac = MacAddr::new([0x02, 0, 0, 0, 0, 2]);
let ar = ArConfig {
    input_frame_id: 0x8000,
    output_frame_id: 0x8001,
    modules: vec![IoModule { slot: 1, subslot: 1, input_len: 4, output_len: 4 }],
};

let mut device = Device::new(device_mac, DeviceIdentity::new("pn-device"), ar.clone());
device.set_controller_mac(Some(controller_mac));
let mut controller = Controller::new(controller_mac, ar);
let (controller_bus, device_bus) = loopback();

// DCP Identify
controller_bus.send(&controller.build_identify_request(1)).unwrap();
let frame = device_bus.receive().unwrap();
let response = device.handle_frame(&frame).unwrap().unwrap();
device_bus.send(&response).unwrap();
let frame = controller_bus.receive().unwrap();
let found = controller.parse_identify_response(&frame).unwrap();
controller.set_device_mac(found.mac);

// 周期 IO
device.set_input(1, 1, &[1, 2, 3, 4]).unwrap();
controller.set_output(1, 1, &[9, 8, 7, 6]).unwrap();
let output = controller.build_output_frame().unwrap();
controller_bus.send(&output).unwrap();
device.handle_frame(&device_bus.receive().unwrap()).unwrap();
let input = device.build_input_frame().unwrap().unwrap();
device_bus.send(&input).unwrap();
controller.handle_input_frame(&controller_bus.receive().unwrap()).unwrap();
assert_eq!(controller.input(1, 1), Some(&[1u8, 2, 3, 4][..]));
assert_eq!(device.output(1, 1), Some(&[9u8, 8, 7, 6][..]));
```

完整可运行版本：

```bash
cargo run --example in_memory
```

输出示例：

```
found pn-device (02:00:00:00:00:02) vendor=profinet-rs device_id=0x0001
set name: [SetResult { option: 2, suboption: 2, error: NoError }]
set IP: [SetResult { option: 1, suboption: 2, error: NoError }]
device output: [9, 8, 7, 6]
controller input: [1, 2, 3, 4] (cycle 1)
```

## 真实网卡 DCP 扫描

```bash
# 需要 CAP_NET_RAW（root 或 setcap）
sudo cargo run --features raw --example dcp_scan -- eth0
```

在 2 秒内广播 DCP Identify，打印响应的 MAC、站名、IP、厂商名和 Device ID。这是本库目前唯一面向真实设备的路径（DCP 部分）。

## 协议实现细节

**DCP**（FrameID 0xFEFC–0xFEFF）：

- DCP 头：ServiceID、ServiceType、XID、ResponseDelayFactor、DataLength（10 字节）
- 块：Option、SubOption、Length；Identify 响应块带 2 字节 BlockInfo，Set 请求块带 2 字节 Qualifier，Set 响应为 Control/Response 块（3 字节结果）
- 标准块：IP 参数（IP/掩码/网关）、站名、厂商名、Device ID、Device Role、Device Options、Control
- Identify 过滤：站名（大小写不敏感）、MAC、IP 参数、Device ID、Role、Device Options；All 选择器（0xFF/0xFF）
- 支持的 Set：设名（含合法性校验）、设 IP、Start/Stop/Signal/Factory Reset；逐块返回 NoError / 子项不支持 / 设置失败
- DCP Get 目前返回 “Not Supported”；Identify 响应延迟未实现（立即应答）

**RT Class 1**：

```
Ethernet | [VLAN] | 0x8892 | FrameID | IO data + IOPS | Cycle | DataStatus | TransferStatus
```

- IO data 按 `ArConfig.modules` 顺序，每个非空子模块 = 数据 + 1 字节 IOPS；IOPS 0x80 为 GOOD
- DataStatus 默认 0x25（Primary + DataValid + StationProblem 位，与 p-net 正常态一致）
- 周期计数由各端发送时递增；设备在 DCP Control Stop 后停止发送输入帧
- 帧内不包含独立 IOCS；完整 AR 的 offset 布局将在 RPC connect 阶段加入

## API 概览

| 类型 | 作用 |
|---|---|
| `MacAddr` | MAC 解析/格式化、广播、PROFINET 组播地址 |
| `EthernetFrame` | 带可选 VLAN 的 Ethernet II 帧 |
| `DeviceIdentity` | DCP 可见身份（站名、IP、厂商、Device ID、Role、Options） |
| `Device` | IO 设备：DCP 应答、设名/IP、RT 输入输出、周期输入帧 |
| `Controller` | 模拟控制器：DCP 发现/配置、RT 输出帧、解析输入帧 |
| `ArConfig` / `IoModule` | FrameID 与子模块数据长度（out-of-band 配置） |
| `RtFrame` | RT 周期帧编解码 |
| `bus::loopback` | 内存 L2 总线 |
| `raw::RawSocket` | `raw` feature：AF_PACKET 收发 |

## 测试

```bash
cargo test
# 11 个单元测试 + 6 个端到端测试 + 1 个文档测试 = 18 通过

cargo clippy --all-targets --all-features -- -D warnings   # 干净
cargo check --features raw --all-targets                   # raw 适配编译通过
```

端到端覆盖：DCP 发现、设名、设 IP、Identify 过滤、Control Start/Stop/Signal、无效名称逐块报错、RT 双周期输入输出、IOPS/DataStatus、截断帧与错误源 MAC。

**验证边界**：本机没有 PROFINET IO 设备/PLC，也没有 CAP_NET_RAW 授权，因此未做真实硬件联调；DCP 扫描工具已编译，但需在有权限的机器上验证。RT 帧与真实设备的兼容性要等 RPC Connect 阶段。

## 与完整 PROFINET 从站栈（Darra.Profinet.Slave 等）的差距

| 能力 | 当前 | 说明 |
|---|---|---|
| DCP Identify / Set 名称 / IP | ✅ | 真实 DCP 帧格式 |
| DCP Get / Hello | ❌ | 下一阶段 |
| RPC Connect / Write / Parameter End / App Ready | ❌ | 真实 PLC 建立 AR 必需 |
| RT Class 1 周期数据 | ✅（AR 离线配置） | 帧格式与状态字节可用 |
| 报警 / LLDP / GSD / 诊断 | ❌ | 下一阶段 |
| RT Class 2/3、IRT、冗余 | ❌ | 不在首版 |
| 多设备网络与 AR 管理 | ❌ | 当前内存总线为一对一 |
| 硬实时/周期调度 | 调用方驱动 | 库不接管网卡定时器 |

## 工程结构

```
src/
  eth.rs      Ethernet II + VLAN
  dcp.rs      DCP 头/块、Identify、Set、过滤、身份
  rt.rs       RT Class 1 帧、IOPS/DataStatus、AR 配置
  device.rs   IO 设备状态机
  controller.rs 模拟 IO 控制器
  bus.rs      内存 L2 总线
  raw.rs      AF_PACKET（raw feature）
examples/     in_memory、dcp_scan
tests/e2e.rs  端到端测试
```

许可：MIT OR Apache-2.0。