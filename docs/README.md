# Agents Anywhere 文档

> **本仓库是单人自用的自托管改造版，不是上游项目。**
> 部署地址、凭据、已做的改造和已知限制见 [PROJECT.md](../PROJECT.md)；
> 动手规则见 [AGENTS.md](../AGENTS.md)。Web 控制台和 Electron 桌面端已删除，
> 唯一保留的网页是 DSH 插件登录页。

| 目标 | 文档 |
| --- | --- |
| 部署自己的服务 | [Docker](../docker/README.md)、[Server 架构](server-architecture.md) |
| 升级已有数据库 | [升级指南](upgrading.md) |
| Connector 走哪条网络、代理与证书排查 | [Connector 网络](connector-network.md) |
| Android 构建 | [Android](../android/README.md) |
| API | [API 索引](api/README.md)、[命名空间](api/namespace.md) |
| Runtime 和本机协议 | [Runtime protocol](runtime-protocol/README.md)、[Timeline 工具身份](runtime-protocol/timeline-identity.md)、[本机协议](../contracts/local-machine/2.0/README.md) |
| Plan 与 Goal | [Plan API](api/planning.md)、[Goal API](api/goals.md) |
| 设备指标 | [device-metrics](api/device-metrics.md) |
| 内存占用 | [worker-memory-466](worker-memory-466.md) |

API 路径使用 `/api/v2`，数据库修订号独立管理。
