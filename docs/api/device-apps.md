# 设备应用（远程启动桌面应用）

设备应用让用户从手机等客户端查看工作设备上可启动的桌面应用，并远程把应用拉起来。典型场景：人在外面，用手机让家里/工位电脑打开 Antigravity、Codex 桌面等 GUI 应用，回到电脑前接着用。它不创建 Agent 会话，只负责「发现 + 启动 + 反馈」。

能力边界：

- 只启动**当前登录用户桌面会话**里的 GUI 应用；Connector 以无头服务运行时如果没有图形会话，启动会失败并返回明确错误。
- 不做进程管理（停止、重启）；重复启动由应用自身的单实例机制处理（多数 Electron/IDE 应用会聚焦已有窗口）。
- 不上传应用列表到 Server 持久化；列表是 Connector 的实时读取，与 runtime catalog 同一模式。

## 客户端接口

### 列出可启动应用

```text
GET /api/v2/connectors/{connectorId}/apps
```

```json
{
  "connectorId": "conn_x",
  "apps": [
    {
      "appId": "antigravity",
      "name": "Antigravity",
      "icon": "antigravity",
      "running": false
    }
  ],
  "serverTime": "2026-12-04T08:00:00Z"
}
```

- `appId`：设备内稳定的应用标识（Linux 为 desktop entry 文件名去掉 `.desktop`；Windows/macOS 见 Connector 实现）。
- `name`：应用显示名（跟随设备语言环境）。
- `icon`：图标名或 data URL，可为 `null`；客户端没有图标时显示默认占位。
- `running`：Connector 尽力检测的「当前是否在运行」，检测不到时为 `false`，客户端只作展示参考。

设备离线返回 409；Connector 版本不支持返回 502（`code` 为 Connector 错误码）。设备不存在或不属于当前用户返回 404。

### 启动应用

```text
POST /api/v2/connectors/{connectorId}/apps/{appId}/launch
```

请求体可为空 `{}`。响应：

```json
{
  "connectorId": "conn_x",
  "appId": "antigravity",
  "launched": true,
  "alreadyRunning": false,
  "serverTime": "2026-12-04T08:00:00Z"
}
```

- `launched`：Connector 已把应用进程拉起（或应用已在运行并聚焦）。
- `alreadyRunning`：启动前检测到应用已在运行；此时启动命令通常只是聚焦已有窗口。
- 未知 `appId` 返回 404（detail `app not found`）；无图形会话等环境错误返回 502，`detail.message` 说明原因。

## Server 与 Connector

Server 不解析应用列表内容，只做鉴权、归属校验和转发：

```json
{ "method": "apps.list", "params": {} }
{ "method": "apps.launch", "params": { "appId": "antigravity" } }
```

Connector 返回分别为 `{"apps": [...]}` 与 `{"appId": ..., "launched": true, "alreadyRunning": false}`。旧版 Connector 不认识这两个方法时返回错误，Server 透传为 502，客户端提示「设备上的 Connector 需要更新」。

## Connector 实现要点

- Linux：扫描 `XDG_DATA_DIRS`/`XDG_DATA_HOME` 与 `~/.local/share/applications` 的 `.desktop` 文件，过滤 `NoDisplay=true`、`Hidden=true`、无 `Exec` 的条目；启动用 `gtk-launch <appId>`（继承 systemd 用户环境时）或解析 `Exec` 后以 `start_new_session` 脱离 Connector 进程组，注入 `DISPLAY`/`WAYLAND_DISPLAY`（从运行中的用户图形会话探测，Connector 自身环境没有时）。
- 启动的应用不随 Connector 退出而终止；Connector 不追踪应用生命周期。
- `running` 检测按可执行名匹配当前用户进程，尽力而为。