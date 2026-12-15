# Connector 合成性能基准

在 `connector/` 下运行（使用已安装 Connector 依赖的 Python 3.12）：

```sh
PYTHONPATH=. .venv/bin/python scripts/benchmark_usage_scan.py
PYTHONPATH=. /usr/bin/time -f 'peak_rss_kib=%M' .venv/bin/python scripts/benchmark_usage_scan.py --no-trace
PYTHONPATH=. .venv/bin/python scripts/benchmark_codex_inventory.py
```

两支脚本均自行生成临时文件和 SQLite，不读真实日志、不访问网络。对比旧代码时，用同一支脚本，但让 `PYTHONPATH` 指向旧 Connector 的包目录；旧用量源若尚未提交，需使用改动前的本地快照。

| 合成场景 | 改动前 | 改动后 |
| --- | ---: | ---: |
| 用量：65,000 个同文件调用各带一条 legacy 镜像，另加 500 个单调用文件，冷扫 Python 峰值 | 151.033 MiB | 0.784 MiB |
| 同上，无追踪的进程 RSS 高水位 | 199,520 KiB | 42,732 KiB |
| 同上，冷扫打开耐久队列 / 临时 SQLite | 502 / 0 | 1 / 1 |
| 同上，冷扫墙时（无追踪，单次观察） | 5.627 s | 6.557 s |
| 同上，温扫日志打开次数 | 0 | 0 |
| 库存：500 活跃 + 500 归档，单轮文件签名读取 | 3,000 | 1,000 |
| 同上，rollout / 历史 SQLite 打开 | 1,000 / 1,000 | 500 / 500 |
| 同上，列表页与会话总数 | 10 页 / 1,000 个 | 10 页 / 1,000 个 |

用量两轮冷扫都排队 65,500 条，按记录 ID 排序后的精确 payload 哈希均是 `81dcf1fde7abc8953cd92619b4661295e687bd356004814ebf5cb4bb7ce849a0`。合成大文件以少量临时磁盘 I/O 换内存；不能据此推断所有工作机都更快。发生增长、替换或轮转时仍重读完整日志，以保持跨行上下文、镜像去重和稳定记录 ID。未变文件不打开内容。

库存没有减少上游分页请求。已有的候选比较与 Server `begin` 后确认扫描不能直接合并，否则可能用旧库存覆盖期间到达的新事件。周期事件刷新也不再触发 DSH、Pi 或 ACP 的全量恢复；此项用回归测试直接验证调用次数，断线恢复仍单独触发。
