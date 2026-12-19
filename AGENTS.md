# Agents Anywhere — 仓库速览

单人自用的自托管工具，从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere)
裁剪而来（Apache-2.0）。**文档只记录现状，不是流程约束**；改法、验证范围按任务需要自行决定。

## 目录

| 目录 | 内容 |
| --- | --- |
| `rust/` | `aa-server`（Server，Axum + sqlx + PostgreSQL）与 `aa-connector`（Connector，Rust 单二进制）；`aa-contract` / `aa-core` 为契约与纯核心 |
| `rust/aa-server/web/index.html` | DSH 插件登录/授权页，`include_str!` 内嵌进 `aa-server`（`GET /`、`GET /login`） |
| `android/` | Android 客户端（Kotlin / Compose），日常主入口 |
| `dsh-plugin/` | DSH 插件（登录、Connector 二进制管理与用量），负责拉起 Connector |
| `contracts/` | 跨端协议 JSON Schema 与 fixtures |
| `docker/` | Server 镜像与 compose |
| `docs/` | API 说明与历史记录（`docs/history.md` 为改造历史） |

`PROJECT.md` 记录线上服务、部署方式、环境坑和已知问题。已删除的目录（Python `server/`、
`connector/`、`web-next/`、`desktop-workbench/`、`src/`、`ios/` 等）不在仓库里，也不用去找。

## 常用命令

```bash
# Rust（按需跑单个 crate 或全量）
cd rust && cargo test -p aa-connector
./scripts/check-rust.sh                 # fmt + clippy + test 全量
./scripts/run-aa-server-tests.sh        # 一次性 PostgreSQL 容器跑集成测试

# DSH 插件（脚本见 dsh-plugin/package.json）
cd dsh-plugin && yarn build && yarn test

# Android
cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug
```

本地联调 `./local-up.sh`（可加 `--with-connector`；`--reset-data` 会删本地库）。
部署同步 `./sync-to-vm.sh`（`--prod` 重建镜像）。

## 几个现状事实

- DSH 运行时依赖 `dsh-plugin` 注册本机 MeshCall Router 上的 `DSH_BRIDGE_SERVICE`；
  Connector 侧桥在 `rust/aa-connector/src/{mesh,runtime/dsh.rs}`。
- Connector 由 DSH 插件启动或 `anywhere-cli start --config <connector.json>` 手动启动，
  两种方式共用同一个 connector 身份。
- 改服务器地址涉及 `~/.agents-anywhere/dsh-bridge-next/` 下四个文件，必须一致
  （细节见 `PROJECT.md`）。
- `scripts/run-aa-server-tests.sh` 会清空测试数据库，不要指向生产库。
- 不提交凭据、签名证书、`deploy.env`、构建产物；当前版本号统一 `3.0.0`。
- 改动后按需同步 `contracts/`、Server、Connector、Android 与文档；没有强制的检查门禁。
