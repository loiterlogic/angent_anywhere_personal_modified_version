# 这个项目现在是什么

> 这份文件描述**本仓库的实际状态**，不是上游 Agents Anywhere 的状态。
> 任何人（包括 Agent）动手前先读这里，再看 [AGENTS.md](AGENTS.md)。

## 一句话

从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere) 复制来的
Apache-2.0 项目，已经裁剪成**单人自用的自托管部署**：一台 GCP VM 跑 Server，
本机 Connector 由 DSH 插件启动，手机 App 通过 VM 看会话和下达指令。

**我们不是上游开发者，不向上游提 PR，也不跟随上游更新。**

## 线上服务

| 项 | 值 |
| --- | --- |
| 地址 | `https://34-180-83-53.sslip.io`（Caddy 终止 TLS → 本机 `127.0.0.1:5174`） |
| 管理员邮箱 | `admin@local.test` |
| 管理员密码 | `<已移除，见服务器上的 deploy.env>` |
| 健康检查 | `GET /api/v2/health/ready` → `{"status":"ready"}` |
| 数据库 | PostgreSQL 17（Docker 卷 `agents-anywhere-pg-next`） |
| 缓存 | Redis 8（Docker 卷 `agents-anywhere-redis-next`） |

GCP 实例 `origin-tokyo`（`project-dca2fb27-3f4d-439c-882` / `asia-northeast1-a` / `e2-medium`），
静态 IP `34.180.83.53`。US 原实例 `origin` 与旧静态 IP `aaip` 已删除，
回滚点只剩快照 `aa-pre-tokyo`。
SSH：`ssh -i ~/.ssh/google_compute_engine chen@34.180.83.53`。

## 保留了什么、删了什么

保留（都在用）：

| 目录 | 作用 |
| --- | --- |
| `server/` | 后端，部署在 VM 上；同时提供插件登录页 |
| `server/agent_server/web/` | 单文件登录/授权页（无构建步骤），Server 同源提供 |
| `connector/` | 工作设备侧进程 |
| `android/` | Android 客户端，日常主入口 |
| `contracts/` | 跨端契约 |
| `docker/` | 部署用 compose 和 Dockerfile |
| `logo/` | 图标资产 |

已删除：`web-next/`（Web 控制台）、`desktop-workbench/`（Electron 桌面端）、`devtools/`、
`desktop-local-up.sh`、`dev-control.sh`，以及更早的 `ios/`、`web-v3/`、`desktop-v3/`、
`connector-v3/`、`desktop-next/`、`dsh-bridge/`、`dsh-bridge-next/`、
`vendor/`、`_deprecated/`、`_reference/`、`.github/`、`docs/releases/` 等。

**不要**试图恢复它们，也不要按上游文档去找这些目录。

> 注意：`dsh-bridge-next/` 从本仓库删了，但 **DSH 插件仍然必须装**，见下一节。

## 三个必须知道的机制

### 1. DSH 必须靠插件，没有替代方案

`connector/connector/runtimes/dsh/runtime.py` 只有一条入口：`BridgeClient` 通过 MeshCall
连本机 Router 上的 `DSH_BRIDGE_SERVICE`，**只有 DSH 插件注册这个服务**。

这和 Codex/Claude 不同——那两个由 Connector 直接起 CLI 子进程，不需要插件。
DSH 是已运行的 GUI，AA 只能作为插件挂进去读它的会话存储。

插件装 DSH 里，配置文件在 `~/.dsh/profiles/desktop/desktop-next.cordis.patch.json`。

### 2. Connector 的启动方式

桌面端已删除，不再有“桌面端和插件互斥接管”那套。现在只有：

```
只开 DSH      → 插件自己起打包好的 Connector（日常）
手动 CLI      → connector/.venv/bin/anywhere-cli start
```

两者共用**同一个 connector 身份** `conn_-hxrAnWXxP_t9w`，所以手机端看到的是同一台设备。

bridge 端点：`~/.agents-anywhere/dsh-bridge/connector.json`，记录当前持有者的 pid。

### 3. 凭据分散在四个地方，改地址要一起改

这是最容易踩坑的地方。切换服务器地址时**四个文件都必须一致**：

| 位置 | 作用 |
| --- | --- |
| `~/.agents-anywhere/dsh-bridge-next/settings.json` | 插件启动读它，和 account 的地址比对 |
| `~/.agents-anywhere/dsh-bridge-next/account.json` | 登录账号 |
| `~/.agents-anywhere/dsh-bridge-next/bindings/<hash>.json` | 设备凭据 |
| `~/.agents-anywhere/dsh-bridge-next/connector/connector.json` | 插件启动时用上面三者**重写** |

两个陷阱：

- `settings.json` 和 `account.json` 的 `apiBaseUrl` 不一致时，插件会把 account **置空**
  （`manager.ts` 里的 `if (account.apiBaseUrl !== settings.apiBaseUrl) account = null`）。
  表现是「怎么改都没用，重启后登录态又没了」。
- `bindings/` 的文件名是 `sha256(apiBaseUrl + "\n" + userId)` 的十六进制。
  账号一换，文件名就不匹配，内容改对了也读不到。

## 插件登录页

Web 控制台已删除，**唯一保留的网页**是 `server/agent_server/web/index.html`：

- 插件打开 `http://<server>/#/plugin-oauth?...`（PKCE + loopback 回调
  `http://127.0.0.1:<端口>/oauth/callback`）。
- 页面处理：服务器初始化（首个管理员）、邮箱密码登录、OAuth 授权确认/取消。
- 也兼容 `#/mobile-oauth` / `#/desktop-oauth` 的旧授权链接；其它路径只显示一句提示。
- 没有会话界面、没有侧边栏、没有构建步骤；改它就是改一个 HTML 文件。
- 登录后插件会回调本机端口拿 token，然后自己启动 Connector。**不需要 Web 端在线。**

HTTPS/本机来源下用 `crypto.subtle` 算 PBKDF2 verifier。当前部署是 HTTPS（Caddy 终止 TLS），
所以走的是 verifier 路径；只有直接在 `http://` 来源打开时才会退化为一次明文密码提交。

验证方式：浏览器打开 `https://34-180-83-53.sslip.io/` 应看到登录卡片；用管理员账号走完授权，
插件应能拿到 token。

## 已做的改造

### Antigravity 桌面桥接手机端增强（2026-12-09）

手机端可以直接操作本机正在运行的 Antigravity 桌面版（`antigravity-desktop` runtime），
不需要安装 `agy` CLI：

- **新建会话可选模型**：Gemini 4 Neon / Carbon / Hydrogen、Claude Opus 5.5 / Sonnet 5.5
  的常用档位（高/中/超高等）。桥接 sidecar 的 `new-conversation` 接受 `model`，
  适配器现在把它映射成 ACP `configOptions`，手机端新建会话页会显示模型选择。
- **实时步骤**：适配器轮询官方 transcript（约 0.5s），把 `thinking`、回复正文、
  工具调用参数和后续 `GENERIC` 工具结果都转成 ACP 时间线；手机端不再只看到最终回复。
- **历史会话**：桌面已有会话可只读导入并继续聊；后台每轮同步会重新读取原生
  transcript，GUI 里继续的对话最迟约 30 秒同步到手机端。
- **验证**：本机 API 端到端跑通——runtime 能力返回 `catalog.model`，准备目录返回
  Neon / Carbon / Hydrogen / Opus / Sonnet 档位，新建会话选 `gemini-4-hydrogen-medium`
  后官方 transcript 记录同模型，工具调用与 `echo AA_TOOL_OK` 输出进入 AA timeline。
- 仍然**不支持**远程中断和审批转发（官方 `agentapi` 没有这两个接口），模型也只能在
  新建会话时选择。

相关源码恢复到 `antigravity-bridge/`，说明见
[antigravity-bridge/README.md](antigravity-bridge/README.md)。Connector 的
`antigravity`（官方 `agy acp`）和 `antigravity-desktop` 两个 profile 都声明了
`catalog.model`，新的准备流程会把 ACP `session/new` 返回的模型目录传给手机。

### 设备电源控制（2026-12-09，v2.3.0）

手机上可以控制工作机的电源行为，三件事分开做，不合并成一个「高性能模式」：

- **保持唤醒**：Connector 拉起 `systemd-inhibit`（macOS `caffeinate`、Windows
  `SetThreadExecutionState`）子进程，进程退出即释放，不抑制关机。
- **关闭显示器**：只关屏，机器照常跑；X11 `xset`、GNOME Wayland `ScreenSaver.SetActive`、
  wlroots `wlopm`、macOS `pmset displaysleepnow`、Windows `SC_MONITORPOWER`。
- **电源方案**：`performance` / `balanced` / `power-saver`，Linux 走 `powerprofilesctl`。

新 RPC：`system.power.state|inhibit|displayOff|profile`；新端点
`/api/v2/connectors/{id}/power*`；接口文档见 [docs/api/device-power.md](docs/api/device-power.md)。
**不做**内存清理和自动杀进程：`drop_caches` 有害，启发式清理会误杀正在跑的任务。


### 服务器地址指向自建 VM

- `android/app/build.gradle.kts` 的 `officialServerUrl` → `https://34-180-83-53.sslip.io`
- DSH 插件的凭据按上一节四个文件配置

### 迁到东京 + 加 TLS（2026-12-08）

国内直连原来的 `us-central1-f` 单次请求 230–300ms，晚间还有丢包重传，手机上表现为「一直转圈」。

- 实例从 `us-central1-f` / `e2-standard-2` 迁到 `asia-northeast1-a` / `e2-medium`
  （实际内存占用约 1.1GB / 8GB，2 核 4GB 够用，月费反而比原配置低）。
  做法：`docker stop` 三个容器 → 快照 `aa-pre-tokyo` → 东京建盘 → 新实例 `origin-tokyo` 挂静态 IP
  `34.180.83.53`。旧实例与旧 IP 已删除，回滚点是快照 `aa-pre-tokyo`。
- 域名用 **sslip.io 通配解析**：`34-180-83-53.sslip.io` 自动解析到该静态 IP，不需要注册和备案。
- TLS 由 **Caddy**（`/usr/local/bin/caddy`，systemd `caddy.service`，配置 `/etc/caddy/Caddyfile`）
  反代到 `127.0.0.1:5174`，证书来自 Let's Encrypt，自动续期，无需手工维护。
- `:5174` 明文端口仍然保留，只用于本机排障；客户端一律走 `https://`。
- 迁移后实测 TCP 连接 80–120ms（原 230–300ms）。
- **IP 变了，插件四处凭据必须一起改**：`bindings/` 的文件名变成
  `sha256("https://34-180-83-53.sslip.io\n" + userId)` = `e7b5aee9…json`，旧文件留了 `.bak-tokyo`。
- Connector 当前是用 CLI 手工拉起的：`anywhere-cli start --config connector/connector.json`，
  stdout 在 `~/connector-start.log`。**重启 DSH 后插件会接管**，那时会按三个文件重写 `connector.json`。

### 删除 Web 控制台与桌面端

- `web-next/`、`desktop-workbench/` 整体删除；Dockerfile 不再构建 Next.js，
  compose 只剩 PostgreSQL / Redis / Server。
- 登录页改为 Server 自带的静态文件，`AGENT_SERVER_STATIC_DIR` 默认指向
  `server/agent_server/web`，Docker 镜像里也指向同一路径。

### 删除模型网关 / Tokens Anywhere

“模型网关”原来让 Server 统一保存各 Runtime 的模型接入配置（通道、Base URL、API Key、
协议），再把配置下发给 Connector；附带连通性探测和 Tokens Anywhere 的令牌刷新。
单人自用、模型直接在 DSH/Codex 里配，这套东西没有价值，已整体删除：

- Server：`api/model_config.py`、`api/tokens_link.py`、`services/model_config.py`、
  `services/model_channels.py`、`services/tokens_link.py`、`infra/model_gateway_probe.py`、
  Tokens 客户端/缓存、通道对账后台任务、dashboard 快照里的 `modelConfig` 字段。
- 数据库：`server/migrations/versions/v2_58.py` 删除 13 张网关/令牌表，以及
  `device_runtimes` 上两个只服务网关的列。
- Connector：各 Runtime 读取 `modelGateway` 的下发分支删除。
- Android：设置里的「模型网关」入口、`ui/screens/modelconfig/`、`feature/modelconfig/`、
  `ModelConfigApi/Dtos` 等全部删除。

### 会话默认接管

- 不再有「接管」开关。会话创建时 `takeover=True`（repository 默认值），
  `v2_57` 把存量会话全部回填为已接管。
- Android 打开会话时若快照仍显示未接管，会自动调一次 `enableTakeover`。
- 「换模型」入口从顶栏移到输入框底部，显示当前模型和思考强度，点击打开原来的
  模型/强度/权限面板。

### 手机端设置精简

- 删除「语言」：固定中文（`MainActivity.attachBaseContext` 强制 `zh-CN`），
  语言偏好与文案一起删。
- 删除「侧边栏显示」：固定项目视图，会话视图分支、偏好键和切换 UI 一起删。
- 删除「版本 / 检查更新」：整个应用内更新功能删除（ViewModel、安装器、对话框、
  清单里的安装 Receiver、下载常量）。个人应用，换版本直接装 APK。
- 首页右上角搜索入口删除（从未上线，只是占位）。

### 手机端首页与会话

- **终端功能整体删除**：`ui/screens/terminal/`、`feature/terminal/`、Terminal API/DTO、
  文件页里的终端页签、仓库自带的 `com/termux/view`、termux Gradle 依赖和前台服务。
- **文件首页入口删除**，但对话里的文件浏览和预览照常。
- **设备入口移到首页顶栏**；系统指标条在首页顶栏下方一行铺开（CPU/内存/电量/温度/风扇），
  点一下进设备页。
- **会话通知**：正常结束、出错、开始等待用户回答时发系统通知，点击打开对应会话。
  规则在 `SessionNotificationPlanner`（纯函数、有单测）。
- **后台投递**：前台服务 `SessionMonitorService` 持有一条 dashboard WebSocket；
  关闭通知或退出登录时自行停止。代价是通知开启期间有一条常驻通知。
- **设备健康数据**：Connector `system.metrics` RPC + Server
  `GET /api/v2/connectors/{id}/metrics`（契约见 [docs/api/device-metrics.md](docs/api/device-metrics.md)）。
  读 sysfs，不 fork 子进程，样本缓存 2 秒；手机端只在设备页可见时轮询。

## 一个改不掉的限制

DSH 插件面板第一个按钮「登录 Agents Anywhere Cloud」**写死**指向官方云
（`manager.ts` 里 `target === 'cloud'` 直接用 `CLOUD_API_BASE_URL`），改配置无效。

**要连自己的服务器，只能用下面那个「连接到你自己的 Agents Anywhere 服务实例」输入框。**
别点第一个，点了会切回官方云。

插件登录成功后显示的「Web onboarding / 继续设置」链接指向已删除的页面，点了会看到
登录页的提示文字；设备配对直接在插件面板里完成即可。

## 后台性能

2026-12 实测（VM，Server + PostgreSQL + Redis 三个容器）：

- 删除网关前 Server 容器 RSS 约 **243 MiB**；清理并重建后降到 **191.7 MiB**
  （Redis 7.5 MiB、PostgreSQL 48 MiB），空闲 CPU 约 5%。单 worker + 2 个事件 worker。
- 删除模型网关后少了两条常驻后台任务：Tokens 令牌保活循环和模型通道对账器；
  其中对账器在空闲时也会被事件唤醒，是纯 CPU 浪费。
- 删除 Next.js 后容器里不再有 Node 进程，内存和启动时间都下降。

调参入口在 `docker/docker-compose*.yml`：`AGENT_SERVER_WORKERS`（默认 1）、
`AGENT_SERVER_EVENT_WORKERS`（默认 2）、数据库连接池大小。单机不要加 worker，
多 worker 只会成倍增加内存。`AGENT_SERVER_MALLOC_TRIM_INTERVAL_SECONDS` 可开启
周期 `malloc_trim`，默认关闭。

## 怎么部署和改代码

### 本机改 → 同步到 VM

```bash
./sync-to-vm.sh          # 只同步（server 的 .py 改动会自动热重载）
./sync-to-vm.sh --dev    # 同步 + 重启（开发模式，源码挂载）
./sync-to-vm.sh --prod   # 同步 + 重建镜像（改了 Dockerfile / 登录页 / 依赖）
```

VM 上是**开发模式**：`server/agent_server` 挂进容器，uvicorn 开 `--reload`。
改一行 `.py` 约 5 秒后自动重启；**登录页是挂载目录里的静态文件，刷新浏览器即可**。

VM 上的脚本：

| 脚本 | 用途 |
| --- | --- |
| `~/agents-anywhere/dev.sh` | 源码挂载 + 热重载，日常改后端 |
| `~/agents-anywhere/prod.sh` | 用镜像内代码重建，改了 Dockerfile/依赖后用 |
| `~/agents-anywhere/docker-compose.vm-dev.yml` | 开发覆盖（挂载源码、指定登录页目录） |

配置在 `~/agents-anywhere/deploy.env`（含密码，**不要提交**）。

### 构建 Android APK

```bash
cd android
JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug
# 产物：app/build/outputs/apk/debug/app-debug.apk
```

产物统一放到 `dist/`（已 gitignore）。

## 环境坑

**yarn 已不需要**：仓库里没有 JS 前端，构建 Android 用系统 JDK 17/21 + Gradle。
`yarn-env.sh` 只是本机残留，未提交。

**compose override 的相对路径**：`docker-compose.vm-dev.yml` 里的挂载必须写**绝对路径**，
相对路径会按第一个 compose 文件的目录解析，挂错位置容器直接崩。

**登录页必须用插件打开的地址**：插件生成的是 `http://<server>/#/plugin-oauth?...`。
手工只打开 `/` 会看到「请在插件里重新打开」的提示，这是正常的。

**VM 开发模式的静态目录**：镜像里的 `AGENT_SERVER_STATIC_DIR` 指向镜像内旧路径时，
override 要把它改成 `/app/server/agent_server/web`，否则会继续服务旧的 Web 构建。
VM 上的 `docker-compose.vm-dev.yml` 已包含该环境变量（备份在同目录 `.bak`）。

**插件自带的 Connector 比仓库旧，缺 `system.metrics`**：手机点开设备指标时 Server 返回
502 `unsupported connector method: system.metrics`，UI 显示「返回的指标无法解析」。
插件会把 `lib/bundled-connector` 复制到
`~/.agents-anywhere/dsh-bridge-next/connector-source/<digest>/` 再运行，且按 digest 复用、
不会每次重建。已在该 materialized 副本里补了三处（原文件备份为 `*.bak-metrics`）：
`connector/local/system_metrics.py`、`local/ops.py` 的 sampler 接线、
`server/local_rpc.py` 的 `system.metrics` 分派。插件包自带的源在
`/opt/DSH NEXT/.../lib/bundled-connector`（root 所有，未改），**DSH 插件重新安装/升级
导致 materialized 目录重建后，这个补丁会丢**，需要重新同步仓库 `connector/` 的代码。
当前 Connector 是用其 control RPC 手工拉起的（`connector-manual.log`），不是插件子进程；
重启 DSH 后插件会自己拉起同一份已打补丁的代码。

**桌面端会抢走 Connector 凭据**：2026-12-08 18:04 桌面端 AppImage 启动后把
`conn_-hxrAnWXxP_t9w` 的 token 轮换成桌面自己的，插件的 binding 随即失效
（日志里 `connector.start_failed`，`/connector/auth` 返回 401）。桌面端已从仓库删除，
但本机 `~/Applications/AgentsAnywhere.AppImage` 还在；只要它再启动就会再抢一次。
已把桌面 `~/.config/Agents Anywhere/connector/connector.json` 里的有效 token 回填到
插件的 `bindings/<hash>.json` 和 `connector/connector.json`（原文件备份为 `*.bak-cred`），
`/connector/auth` 恢复 200。彻底避免的办法是删掉那个 AppImage，或以后只让插件启动
Connector。

## 验证过什么、没验证什么

已验证：

- Server 健康检查 200，`schemaVersion` 已到 `2.58`
- 管理员登录、API 鉴权、项目/会话查询
- Android APK 构建成功（`assembleDebug` + `testDebugUnitTest` 通过）
- 桌面端已不再构建，相关目录和部署脚本已移除
- `v2_57`（会话接管回填）和 `v2_58`（删 13 张网关表 + 2 列）已在真实库执行：
  `alembic_version = v2_58`，`sessions` 中 `takeover=0` 的行数归零，相关表/列查询为空
- `GET /` 与 `/login` 返回新的插件登录页（200，17 KB 单文件）
- 用管理员账号跑通登录页依赖的 API 序列：`/auth/config` → `password-salt` →
  PBKDF2 verifier 登录 → `POST /oauth/authorize`（批准返回 code，取消返回
  `error=access_denied`，state 原样带回）
- 迁移前用 `pg_dump -Fc` 备份到 VM 的 `~/aa-before-gateway.dump`
- Connector 测试：`uv run pytest -q` 1608 通过、11 失败（11 个在改动前的干净
  worktree 上同样失败）；`create_app()` 可导入、路由 37 条

**未验证**：

- 插件登录页**没在真实 DSH 插件里走完整授权**（浏览器 UI 未实际操作，只验证了 API 序列）。
- Android APK **没装到真机**。会话通知、后台服务、设备指标条、新的模型胶囊
  都只过了 headless 单测和编译，**没有在真机上跑过**。通知需要系统授权，
  后台监听是否被厂商 ROM 杀掉也未知。
- Android 自动 `enableTakeover` 与服务端回填的配合没有联机验证。
- Server 的 pytest 没跑：本机没有测试数据库，`AGENT_SERVER_TEST_DB_URL` 未设置。

**已通过端到端验证**：`GET /api/v2/connectors/{id}/metrics` 用真实 Server 路由 +
真实 Connector 采样器跑通，返回本机真实数据（CPU 8.8% / 32 核、内存 67%、
CPU 73°C、GPU 46°C、双风扇 2500+2700 rpm、电池 100% 充电中）。

## 提交规范

仓库已 git init，初始提交是清理前的完整快照。提交信息用 Conventional Commits。

**不要提交**：`dist/`、`node_modules/`、`.venv/`、`deploy.env`、`android/local.properties`、
`yarn-env.sh`。

本文档已不再包含密码和 token；凭据只存在于服务器上的 `~/agents-anywhere/deploy.env`，
**不要写回仓库**。