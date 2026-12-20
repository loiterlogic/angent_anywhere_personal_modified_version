# Agentary 文档

> 本仓库是单人自用的自托管改造版，不是上游项目。文档只记录现状与历史，不构成流程约束。
> 当前状态、部署与已知问题见 [PROJECT.md](../PROJECT.md)，仓库索引见 [AGENTS.md](../AGENTS.md)，
> 改造历史见 [history.md](history.md)。Web 控制台和 Electron 桌面端已删除；唯一的网页是桌面端 OAuth 登录页，
> 本地宿主见仓库根目录 `desktop/`（Linux Tauri 2，用量/状态/设置 + daemon 托管 Connector）。

| 主题 | 文档 |
| --- | --- |
| 部署自己的服务 | [Docker](../docker/README.md) |
| Connector 网络、代理与证书排查 | [Connector 网络](connector-network.md) |
| Android 构建 | [Android](../android/README.md) |
| API | [API 索引](api/README.md)、[命名空间](api/namespace.md) |
| Plan 与 Goal | [Plan API](api/planning.md)、[Goal API](api/goals.md) |
| 设备指标 | [device-metrics](api/device-metrics.md) |
| 用量与费用 | [model-usage](api/model-usage.md) |
| 改造历史 | [history.md](history.md) |

API 路径使用 `/api/v2`，数据库修订号独立管理。
