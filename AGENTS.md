# Agents Anywhere — Agent 工作指南

本文件写给在本仓库中工作的编码 Agent。**先读 [PROJECT.md](PROJECT.md)**，那里有部署地址、凭据、
已做的改造和已知限制；本文件只讲动手规则。

## 这个仓库是什么

从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere) 复制的
Apache-2.0 项目，已裁剪成**单人自用的自托管部署**。

- **不是上游开发者**，不向上游提 PR，不跟随上游更新。
- 仓库已删除大量上游目录（iOS、v3 系列、Web 前端、Electron 桌面端、dsh-bridge 源码等），
  **不要按上游文档或网上资料去找它们**，也不要试图恢复。
- 上游文档（`docs/` 里带 proposal、plan、migration 字样的）多数已删除。剩下的页面
  可能与当前代码不符，使用前和源码核对。

## 目录地图

| 目录 | 内容 | 技术栈 |
| --- | --- | --- |
| `rust/` | 生产 Server / Connector（`aa-server`、`aa-connector`）、契约与纯核心 | Rust、Axum、sqlx、SQLite |
| `rust/aa-server/web/` | DSH 插件用的账号登录/授权页（单文件 HTML，编译时内嵌进 `aa-server`，`GET /`、`GET /login` 提供） | 原生 HTML/CSS/JS |
| `android/` | Android 客户端，日常使用的主入口 | Kotlin、Gradle、JDK 17 |
| `dsh-plugin/` | DSH 插件（登录、Connector 二进制管理与用量），负责拉起可选的 Connector 进程 | TypeScript、Node.js、Yarn |
| `contracts/` | 跨端契约，Connector 与 Server 的类型/协议基准 | JSON Schema |
| `docker/` | 部署用 compose 和 Dockerfile | Docker Compose |
| `logo/` | 图标资产 | — |

**不存在**的目录（已删除，别去找）：`server/`、`connector/`（历史 Python Server / Connector
参考实现，Phase 8 整体删除）、`web-next/`、`desktop-workbench/`（Web 控制台和 Electron 桌面端
整体删除）、`src/`（AI Studio 前端原型已删除）、`ios/`、`web-v3/`、`desktop-v3/`、`connector-v3/`、
`desktop-next/`、`dsh-bridge/`、`dsh-bridge-next/`、`vendor/`、
`devtools/`、`_deprecated/`、`_reference/`、`.github/`、`antigravity-bridge/`。

Web 端只剩插件登录页（`rust/aa-server/web/index.html`，`aa-server` 编译时内嵌同一页面）。
插件登录页只做三件事：账号登录、初始化（首个管理员）、OAuth 授权回调跳转。
不要给它加控制台/会话界面。个人自用已删除终端/Shell、邮件验证码、外部 OAuth IdP、
tokens-anywhere、管理员用量统计、根目录 React 前端原型与上游日志。

## 动手前必读的三个机制

### DSH 必须靠插件

DSH 运行时通过本机 MeshCall Router 上的 `DSH_BRIDGE_SERVICE` 接入，**只有 DSH 插件注册这个服务**
（`dsh-plugin/src/host/dsh-runtime/`）。Rust `aa-connector` 侧由原生 MeshCall 桥
（`rust/aa-connector/src/mesh/`、`src/runtime/dsh.rs`）提供 `aa.dsh.v2.Sync` / `aa.local.v2.Logs`。
**删掉或禁用插件，DSH 运行时就会失效**，表现为客户端看不到 DSH 的项目和会话。

插件源码在本仓库 `dsh-plugin/`；DSH 安装目录下的 `@agents-anywhere/dsh-bridge-next` 是已安装的
插件包（由 DSH 管理），改它会被 DSH 升级覆盖，不建议直接改。

### Connector 的启动方式

桌面端已删除，Connector 只剩两种启动方式：

```
DSH 插件启动（日常入口） → 插件调用打包好的 aa-connector 二进制（`rpc --config <stateRoot>/connector/connector.json`）
CLI 手动启动             → rust/target/{debug,release}/anywhere-cli start --config <connector.json>
```

不再是“桌面端和插件互斥接管”那套。插件仍会用同一个 connector 身份
`conn_-hxrAnWXxP_t9w`，所以手机端看到的是同一台设备。

### 改服务器地址要改四处

插件凭据分散在 `~/.agents-anywhere/dsh-bridge-next/` 下的 `settings.json`、`account.json`、
`bindings/<sha256(地址+userId)>.json`、`connector/connector.json`，**必须一致**。
细节和两个陷阱见 [PROJECT.md](PROJECT.md#3-凭据分散在四个地方改地址要一起改)。

插件登录页本身不需要配置：它从当前页面的 origin 推导 API 地址。

## 开发与验证

每个子项目单独安装依赖、单独检查，**没有统一构建命令**。

- **不提交 lockfile**（`yarn.lock`、`pnpm-lock.yaml` 等已被 `.gitignore` 忽略），不要加回来。
- Android 构建前按 PROJECT.md 设置 `JAVA_HOME`。
- 只运行和修改有关的 headless 检查：
  - Rust：`cd rust && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
    （PostgreSQL 集成测试用一次性测试库，见 `scripts/run-aa-server-tests.sh`）
  - DSH 插件：`cd dsh-plugin && node scripts/check-build.ts`（需先构建）与
    `cd dsh-plugin && node --import tsx --test tests/unit/*.test.ts`
    （完整检查见 `dsh-plugin/package.json` 的 `scripts`：`typecheck`、`build`、`test`）
  - Android：`cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`
- Rust Server 集成测试会**清空测试数据库所有表**，绝不能指向 VM 上的生产库，也不要把生产 URL
  带进测试进程。
- 本地联调用 `./local-up.sh`（Rust `aa-server` + PostgreSQL，可加 `--with-connector`）。
  **不要**用 `--reset-data`，除非用户明确要求，它会删本地数据库。
- 改了登录页要做一次真实流程验证：`/auth/config` → 登录 → `POST /oauth/authorize`
  → 跳转回调，至少用 curl 或浏览器走过一遍。Headless 编译通过不等于 OAuth 回调可用。
- 仓库已不再包含 Python `server/`、`connector/` 子项目；`rust/` 与 `dsh-plugin/` 使用 Rust、
  Node 工具链，`scripts/sync-runtime-error-messages.py` 是仅剩的 Python 辅助脚本。

## 跨端修改的规则

- **契约优先**：改 API 字段、实时事件或 Runtime 协议时，先更新 `contracts/` 或 `docs/api/`，
  再同步改 Server、Connector 和客户端。
- **能力驱动**：各 Runtime 支持的功能不同，客户端应根据有效能力显示或隐藏功能，
  不要按 provider 名称写死判断。
- **Server 分层**：`rust/aa-server` 的 `core`/纯逻辑层不能反向依赖路由层或具体存储；新增代码
  保持在现有 `repo/`（存储）、`routes/`（HTTP）、纯函数模块的分层内。旧的 Python 分层检查
  （`server/tests/test_architecture_boundaries.py`）已随 Python 目录删除，改 Rust 时按同样原则自律。
- **数据库**：schema 变化在 `rust/aa-server/migrations/000N_*.sql` 新增内嵌迁移并登记到 `migrations.rs`，不要改已发布迁移；`aa-server migrate` 是唯一迁移入口，支持空库建库与 Alembic v2_64 接管。
- **三端同步**：功能删除/修改要同时落到 Server、Connector 和 Android；不允许只删 UI 卡片
  而留下状态、偏好、API、字符串和死代码。手机上删掉的东西，Server/Connector 里对应支撑
  也必须一起清理。
- **删除优先**：单人自用，不用的功能就整体删掉，不要加开关保留两套路径。

## 版本号

当前 Server / Connector / DSH 插件 / Android 均为 `3.0.0`。改跨端接口时要同步：
`rust/Cargo.toml`（workspace）、`dsh-plugin/package.json`、`android/app/build.gradle.kts`。

## 更新日志

`CHANGELOG.md` 是上游的日志，**本项目不维护它**（个人自用清理时已删除）。用户能感知的改动写进
[PROJECT.md](PROJECT.md) 的「已做的改造」一节，或者直接告诉用户。

## 提交规范

- 提交信息用 Conventional Commits，带作用域：`feat(server): ...`、`fix(android): ...`、`docs: ...`。
  正文中英文均可。
- 一个提交只做一件事。不要顺手提交调试产物、截图、日志。
- **不要提交**：`dist/`、`node_modules/`、`.venv/`、`deploy.env`、`android/local.properties`、
  `yarn-env.sh`。**不要提交凭据**、签名证书、`.env` 文件。注意 PROJECT.md 里目前有明文密码，
  仓库若要公开或分享，先删掉那节。

## 文档

- 面向用户的说明以中文为主。README 有中英三份（`README.md` / `README.zh-CN.md` /
  `README.en.md`），改一份要同步其他份。
- README 里已不再有官网、App Store、Docker Hub 下载链接；以 [PROJECT.md](PROJECT.md) 为准。
- 功能或接口变化后，更新对应的 README 或 PROJECT.md，不要让文档描述已不存在的行为。
- `docs/` 只保留当前有效的说明与 `docs/performance/` 的历史记录；旧 proposal、plan、migration
  文档已在清理中删除。历史记录里的 `server/...`、`connector/...` 路径属于已删除的 Python 实现。
  不要再引用已删除的 `web-next/`、`desktop-workbench/`。

<!-- meshcall:begin -->
## MeshCall

This project uses MeshCall (typed RPC through a Router). Read
`.agents/skills/meshcall/SKILL.md` before touching services or clients.
Explore a running mesh with `meshcall router inspect`, call with
`meshcall call svc.method '{json}'`, and set `MESHCALL_STRICT=1` while
editing a service so contract warnings fail with a hint.
<!-- meshcall:end -->
