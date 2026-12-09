# 设备电源控制

手机端控制工作机（Connector 所在的电脑）的电源行为：保持唤醒、关闭显示器、切换电源方案。
三件事**故意分成三个接口**，不合并成一个「高性能模式」按钮：保持唤醒是为不丢正在跑的任务，
关屏是省屏幕那部分电但机器照常干活，电源方案则是在电量和性能之间二选一 —— 合成一个开关
必然既要省电又要提速，自相矛盾。

- 端点前缀：`GET/POST /api/v2/connectors/{connectorId}/power*`
- 转发方法：`system.power.state`、`system.power.inhibit`、`system.power.displayOff`、`system.power.profile`
- 文档版本：1.0（2026-12-09）

采样与执行都发生在工作设备上的 Connector，Server 只做鉴权、归属校验和转发 ——
和我们处理设备指标（[device-metrics](device-metrics.md)）的方式一致。

## 端点

```http
GET  /api/v2/connectors/conn_abc/power
POST /api/v2/connectors/conn_abc/power/inhibit    {"active": true}
POST /api/v2/connectors/conn_abc/power/display
POST /api/v2/connectors/conn_abc/power/profile    {"profile": "performance"}
```

四个端点都返回同一份电源状态：

```json
{
  "connectorId": "conn_abc",
  "platform": "linux",
  "supported": { "inhibit": true, "displayOff": true, "profile": true },
  "inhibited": true,
  "inhibitSince": "2026-12-09T04:31:12.004Z",
  "profile": "balanced",
  "availableProfiles": ["performance", "balanced", "power-saver"]
}
```

错误：

| 状态 | 含义 |
| --- | --- |
| 401 | 未认证 |
| 404 | Connector 不存在或不属于当前用户 |
| 409 | Connector 离线；或该主机做不到（`unsupported_platform`、`no_graphical_session`） |
| 422 | 参数不合法（`profile` 不在白名单、`active` 不是布尔） |
| 501 | Connector 版本过旧，不认 `system.power.*` |
| 502 | Connector 返回了无法校验的载荷，或主机命令执行失败（`command_failed`、`profile_failed`） |

## 字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `platform` | string \| null | `linux` / `darwin` / `win32` |
| `supported.inhibit` | bool | 该主机能否阻止睡眠。Linux 依赖 `systemd-inhibit`，macOS 依赖 `caffeinate`，Windows 恒为 true |
| `supported.displayOff` | bool | 能否关闭显示器。Linux 需要图形会话：X11 用 `xset`，Wayland 用 `gdbus`（GNOME）或 `wlopm` |
| `supported.profile` | bool | 能否切换电源方案。Linux 依赖 `powerprofilesctl`，Windows 用 `powercfg`，macOS 用 `pmset` |
| `inhibited` | bool | 当前这个 Connector **是否正持有**睡眠抑制 |
| `inhibitSince` | string \| null | 持有中为 ISO 8601 时间戳，否则为 null。注意这不是「距离多少秒」，客户端应显示时刻或自行换算 |
| `profile` | string \| null | 当前电源方案；主机读不到时为 null，不要渲染成「平衡」 |
| `availableProfiles` | string[] | 该主机支持的方案名；`supported.profile` 为 false 时为空数组 |

客户端必须按 `supported` 渲染：某主机没装 `powerprofilesctl` 时 `supported.profile` 为 false
且 `availableProfiles` 为空，这时不要显示方案选择器，而不是显示一个点了会报错的按钮。

## 语义

**保持唤醒**：`active: true` 时 Connector 拉起一个 `systemd-inhibit --what=idle:sleep --mode=block`
（macOS 为 `caffeinate -i -m`）子进程，进程存活期间系统不因空闲休眠，也不响应挂起；
`active: false` 杀掉该子进程释放。Linux 上刻意不抑制 `shutdown`，系统关机照常进行。
Windows 用 `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)`，并且**不**加
`ES_DISPLAY_REQUIRED` —— 否则屏幕也常亮，就和「关屏省电」冲突了。

抑制的生命周期就是 Connector 进程的生命周期：进程退出即自动释放，不需要客户端补一次「关闭」。
这也意味着 Connector 重启后 `inhibited` 会回到 false，客户端回到设备页时应重新读一次状态。

**关闭显示器**：只发送「关屏」动作，**不关机器**。面板会在本机任意输入后恢复，所以服务端没有
「开屏」接口，也读不到「屏幕当前是否亮着」；`/power/display` 返回的是关屏之后的电源状态快照。
X11 用 `xset dpms force off`；GNOME Wayland 没有关屏 CLI，改用
`org.gnome.ScreenSaver.SetActive`；wlroots 系（Sway 等）用 `wlopm --off`。

**电源方案**：`profile` 只接受 `performance`、`balanced`、`power-saver` 三个值，服务端先按
白名单校验再转发，Connector 侧再校验一次 —— 参数不会拼进命令行，所有命令都由固定常量组成、
以 argv 数组执行，不经 shell。

不要用 `drop_caches` 之类的手段「腾内存」：页缓存由内核按需回收，清掉只会让下一次读文件重新走磁盘，
净效果为负。这个接口因此不提供任何内存清理操作。

## Connector 侧实现约束

- 命令一律 `asyncio.create_subprocess_exec` + argv 数组，5 秒超时，`stderr` 非空且退出码非 0 时为
  `command_failed`。
- 关屏需要图形会话的环境变量。Connector 可能由插件或 systemd 拉起、环境里没有 `DISPLAY`，
  因此复用 `connector.local.apps` 里的会话探测逻辑从桌面会话补全 `DISPLAY` / `WAYLAND_DISPLAY`
  / `DBUS_SESSION_BUS_ADDRESS`，探测不到时报 `no_graphical_session`，不猜。
- 抑制子进程被外部杀掉时，下一次 `state` 会发现它已退出并报告 `inhibited: false`。
- 任何单个能力不可用只让对应 `supported` 变 false，不让整个调用失败。

## 契约与版本

新增的 RPC 方法是 `system.power.state` / `.inhibit` / `.displayOff` / `.profile`，方法是增量扩展，
旧 Connector 不支持时返回 `unsupported_method`，Server 映射为 501。
Server、Connector、Android 三端版本同步升到 2.3.0。