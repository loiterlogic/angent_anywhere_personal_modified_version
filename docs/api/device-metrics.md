# 设备系统指标

手机端在设备页展示工作机的实时健康数据：CPU 占用、内存占用、电量、温度、风扇转速。
数据只有工作设备上的 Connector 读得到，所以 Server 只做鉴权、归属校验和转发，
采样全部发生在 Connector 侧。

- 端点：`GET /api/v2/connectors/{connectorId}/metrics`
- 转发方法：`system.metrics`
- 文档版本：1.0（2026-12-08）

## 端点

```http
GET /api/v2/connectors/conn_abc/metrics
Authorization: Bearer <access token>
```

响应：

```json
{
  "connectorId": "conn_abc",
  "capturedAt": "2026-12-08T06:57:03.725395Z",
  "cpu": { "percent": 12.5, "cores": 32 },
  "memory": { "totalBytes": 16419524608, "usedBytes": 6521679872, "percent": 39.7 },
  "battery": { "percent": 88.0, "plugged": false, "secondsRemaining": 7200 },
  "temperature": { "celsius": 73.0, "cpuCelsius": 73.0, "gpuCelsius": 47.0 },
  "fans": { "rpm": 2700, "perFanRpm": [2500, 2700] },
  "platform": { "system": "linux" },
  "serverTime": "2026-12-08T06:57:04.001Z"
}
```

错误：

| 状态 | 含义 |
| --- | --- |
| 401 | 未认证 |
| 404 | Connector 不存在或不属于当前用户 |
| 409 | Connector 离线 |
| 501 | Connector 版本过旧，不认 `system.metrics` |
| 502 | Connector 返回了无法校验的载荷 |

## 字段

所有分节都可为 `null`。**客户端必须按「这一节有没有」渲染，不能假设字段齐全**：
台式机没有电池，很多机器没有可读的风扇节点，容器里可能什么都读不到。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `capturedAt` | string \| null | Connector 采样时刻（ISO 8601，UTC）。客户端应显示这个时间而不是本地接收时间，否则缓存会让读数看起来比实际新 |
| `cpu.percent` | number \| null | 0–100 的总 CPU 占用 |
| `cpu.cores` | int \| null | 逻辑核数 |
| `memory.totalBytes` | int \| null | 物理内存总量 |
| `memory.usedBytes` | int \| null | 已用（总量减 `MemAvailable`，不是减 `MemFree`） |
| `memory.percent` | number \| null | 0–100 的内存占用 |
| `battery.percent` | number \| null | 0–100 |
| `battery.plugged` | bool \| null | 是否接着电源 |
| `battery.secondsRemaining` | int \| null | 充满或正在充电时为 `null`，不要渲染成 0 |
| `temperature.celsius` | number \| null | 卡片主数值，优先取 CPU 温度 |
| `temperature.cpuCelsius` | number \| null | CPU 温度 |
| `temperature.gpuCelsius` | number \| null | 独显温度；没有独显时为 `null` |
| `fans.rpm` | int \| null | 当前最高风扇转速 |
| `fans.perFanRpm` | int[] | 每个风扇的转速，按升序 |
| `platform.system` | string | `linux` / `darwin` / `win32` |

## Connector 侧实现约束

采样跑在用户正在工作的那台机器上，所以成本是硬约束：

- 直接读 `hwmon` 与 `power_supply` 的 sysfs 节点，和 GNOME Vitals 扩展同源，
  **不 fork 子进程、不调用 `sensors`**。
- CPU 占用取两次 `/proc/stat` 的差值；只有冷启动或两次采样间隔过短时才退回到
  一次 100 ms 的 `psutil.cpu_percent(interval=...)`，且该阻塞读发生在工作线程里。
- 整个样本缓存 2 秒。手机连点刷新、或桌面端与手机同时刷新，都只读一次文件系统。
- 任何单个传感器读失败都只让对应字段变 `null`，不让整个调用失败。

服务端不做自己的缓存：Connector 的 2 秒窗口已经足够，再加一层只会让读数更旧。

## 为什么不是推送

指标不进 `dashboard.snapshot`，也不走 WebSocket 推送。原因是工作机的性能优先：

- 推送要求 Connector 常驻采样，即使用户根本没在看设备页；
- 设备页打开时轮询，关闭即停止，空闲时工作机零成本。

手机端因此在设备页可见时每 5 秒轮询一次，页面不可见就停。
