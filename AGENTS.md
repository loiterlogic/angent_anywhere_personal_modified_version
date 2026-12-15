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
| `server/` | API、实时通道、存储，部署在 VM 上 | Python 3.12、FastAPI、PostgreSQL、Redis、Alembic、uv |
| `server/agent_server/web/` | DSH 插件用的账号登录/授权页（单文件 HTML，Server 同源提供） | 原生 HTML/CSS/JS |
| `src/`、`index.html`、`vite.config.ts`、`DESIGN.md` | AI Studio 一起迭代的 Web 工作台前端原型（根目录，独立于 `server/`） | React 19、Vite、Tailwind v4、TypeScript |
| `connector/` | 工作设备侧进程，连接 Server 并驱动 Runtime | Python、uv |
| `android/` | Android 客户端，日常使用的主入口 | Kotlin、Gradle、JDK 17 |
| `contracts/` | 跨端契约，Connector 与 Server 的类型/协议基准 | JSON Schema |
| `docker/` | 部署用 compose 和 Dockerfile | Docker Compose |
| `logo/` | 图标资产 | — |

**不存在**的目录（已删除，别去找）：`web-next/`、`desktop-workbench/`（Web 控制台和
Electron 桌面端整体删除）、`ios/`、`web-v3/`、`desktop-v3/`、`connector-v3/`、
`desktop-next/`、`dsh-bridge/`、`dsh-bridge-next/`、`vendor/`、
`devtools/`、`_deprecated/`、`_reference/`、`.github/`。

Web 端只剩两处：根目录的 AI Studio 前端原型（`src/`，界面与交互以 `DESIGN.md` 为基准，
与 `server/` 无构建耦合）和插件登录页。插件登录页只做三件事：账号登录、
初始化（首个管理员）、OAuth 授权回调跳转。不要给它加控制台/会话界面。

根目录前端的命令（依赖用 pnpm 装，`node_modules/`、`pnpm-lock.yaml` 不入库）：
`pnpm dev`（3000 端口）、`pnpm build`、`pnpm lint`（`tsc --noEmit`）。

## 动手前必读的三个机制

### DSH 必须靠插件

`connector/connector/runtimes/dsh/` 只有一条入口：`BridgeClient` 连本机 Router 上的
`DSH_BRIDGE_SERVICE`，只有 DSH 插件注册它。**删掉或禁用插件，DSH 运行时就会失效**，
表现为客户端看不到 DSH 的项目和会话。

插件源码不在本仓库，打包在 DSH 安装目录：
`/opt/DSH NEXT/resources/app.asar.unpacked/node_modules/@agents-anywhere/dsh-bridge-next/`。
改它会被 DSH 升级覆盖，不建议改。

### Connector 的启动方式

桌面端已删除，Connector 只剩两种启动方式：

```
DSH 插件启动（日常入口） → 插件调用打包好的 Connector
CLI 手动启动             → connector/.venv/bin/anywhere-cli start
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

- **不提交 lockfile**（`yarn.lock`、`uv.lock`、`pnpm-lock.yaml` 等已被 `.gitignore` 忽略），不要加回来。
- Android 构建前按 PROJECT.md 设置 `JAVA_HOME`。
- 只运行和修改有关的 headless 检查：
  - 根目录前端：`pnpm lint && pnpm build`
  - Server：`cd server && uv run ruff check . --exclude .venv && uv run pytest -q`
    （需要 `AGENT_SERVER_TEST_DB_URL` 指向名字含 `test` 的一次性库）
  - Connector：`cd connector && uv run ruff check connector tests && uv run pytest -q`
  - Android：`cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`
- Server 测试会**清空数据库所有表**，绝不能指向 VM 上的生产库，也不要把生产 URL 带进测试进程。
- 本地联调用 `./local-up.sh`（Server + 登录页，可加 `--with-connector`）。
  **不要**用 `--reset-data`，除非用户明确要求，它会删本地数据库。
- 改了登录页要做一次真实流程验证：`/auth/config` → 登录 → `POST /oauth/authorize`
  → 跳转回调，至少用 curl 或浏览器走过一遍。Headless 编译通过不等于 OAuth 回调可用。

## 跨端修改的规则

- **契约优先**：改 API 字段、实时事件或 Runtime 协议时，先更新 `contracts/` 或 `docs/api/`，
  再同步改 Server、Connector 和客户端。
- **能力驱动**：各 Runtime 支持的功能不同，客户端应根据有效能力显示或隐藏功能，
  不要按 provider 名称写死判断。
- **Server 分层**：`core` 不能导入外层；`services` 不能导入 FastAPI、API 模块或具体 `Store`。
  由 `server/tests/test_architecture_boundaries.py` 强制检查。
- **数据库**：schema 变化需新增 Alembic 迁移 `server/migrations/versions/v2_N.py`，
  编号接着现有最大值递增，不要改已发布的迁移。
- **三端同步**：功能删除/修改要同时落到 Server、Connector 和 Android；不允许只删 UI 卡片
  而留下状态、偏好、API、字符串和死代码。手机上删掉的东西，Server/Connector 里对应支撑
  也必须一起清理。
- **删除优先**：单人自用，不用的功能就整体删掉，不要加开关保留两套路径。

## 版本号

当前 Server `2.7.0`、Android `2.7.0`。改跨端接口时要同步：
`server/pyproject.toml`、`android/app/build.gradle.kts`。Connector 的版本跟 `connector/pyproject.toml`。

## 更新日志

`CHANGELOG.md` 是上游的日志，**本项目不维护它**。用户能感知的改动写进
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
- `docs/` 里仍有上游遗留文档。不要再引用已删除的 `web-next/`、`desktop-workbench/`。

<!-- meshcall:begin -->
## MeshCall

This project uses MeshCall (typed RPC through a Router). Read
`.agents/skills/meshcall/SKILL.md` before touching services or clients.
Explore a running mesh with `meshcall router inspect`, call with
`meshcall call svc.method '{json}'`, and set `MESHCALL_STRICT=1` while
editing a service so contract warnings fail with a hint.
<!-- meshcall:end -->