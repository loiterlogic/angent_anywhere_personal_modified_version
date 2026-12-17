# 重构基线（Phase 0，2026-12-15）

> **历史文档说明（2026-12-17 Phase 8）**：Python 参考实现 `server/`、`connector/` 已从仓库删除；
> 下文中的 `server/...`、`connector/...`、`uv run`、`pytest` 等路径与命令仅作历史记录，
> 当前生产实现是 `rust/aa-server`、`rust/aa-connector` 与 `dsh-plugin/`（见 PROJECT.md）。

本机环境：Linux，2 CPU / 1 GiB 测试目标配额（本次压测未额外限制容器，仅使用同一台机器和一次性 PostgreSQL 17 测试库），一次性测试库 `aa-test-pg`（`127.0.0.1:55432/agents_anywhere_test`）。所有脚本在 `server/` 下通过应用托管 Python 运行。

## Server 混合压测

脚本：`server/scripts/bench_dashboard_mixed.py`（500 会话、10,000 条用量、每轮 8 个并发报表读、30 轮），原始输出见 [`refactor-baseline-server.json`](./refactor-baseline-server.json)。

| 路径 | 耗时 (s) | SQL 条数 | Dashboard 载荷 (bytes) | Dashboard P95 (ms) | 写入 P95 (ms) | 报表 P95 (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `full_unmerged` | 3.545 | 2,100 | 12,154,521 | 154.353 | 123.702 | 161.750 |
| `precise_merged` | 1.413 | 540 | 28,170 | 6.807 | 13.145 | 49.144 |

上述是一次观察值，用于后续阶段同环境对比；它不等同于公网端到端延迟。本轮未修改生产服务，也未运行 Android Macrobenchmark 或 Connector 65,500 条扫描（后续阶段补齐）。

## 已落地的 Phase 0 止血修复

- Server：标题推导统一空白标题判定；无首条用户消息的会话持久化为内部 `TITLE_SOURCE_EMPTY` 标记以避免每次列表读取重复扫描；时间线写入事务直接投影首条用户消息标题，消除读路径隐式写库。覆盖测试：`server/tests/test_session_inventory.py`。
- Android：页面与前台服务现在通过 `DashboardConnectionBroker` 共享同一条 Dashboard WebSocket；后加入的订阅者按序重放最后一次完整快照。新增单测 `DashboardConnectionBrokerTest`。
