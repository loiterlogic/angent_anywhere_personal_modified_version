# 模型渠道网关（`aa-gateway`）

本机独立 HTTP 网关，把 `trae`、`raccoon`（小浣熊）、`workbuddy`（含国际版）
三个渠道的登录态、账号池、模型清单和协议转换集中到 Rust 进程里，
对外提供 OpenAI / Anthropic 兼容接口。桌面端只负责拉起与界面管理，Android 只看只读视图。

## 目录与文件

| 路径 | 内容 |
| --- | --- |
| `rust/aa-gateway` | 网关 crate（Provider 层 + 协议层 + 本机 HTTP 服务 + 迁移 CLI） |
| `desktop/src/gateway.rs` | 桌面端拉起/停止网关、读写共享配置、导入凭据 |
| `desktop/charts/src/pages/GatewayPage.tsx` | 桌面端「模型网关」页面（Vibra UI 组件） |
| `scripts/dsh-gateway-profile.sh` | 在 DSH profile 里添加指向本网关的 `agentary-gateway` provider |
| `docs/api/gateway.md` | Server 只读接口 `/api/v2/gateway/*` |

运行时文件（权限 0600）：

- `~/.agentary/desktop/gateway.json`：白名单、账号顺序、冷却状态、端口与 API key（桌面 / Android / 网关共用）
- `~/.agentary/desktop/gateway-credentials.json`：各账号的原始凭据 JSON
- `~/.agentary/desktop/logs/gateway.log`：桌面拉起的网关日志

## 首次迁移

```bash
cd rust
cargo build -p aa-gateway
./target/debug/aa-gateway migrate
```

`migrate` 幂等，读取 DSH 插件现有文件且不删除：

- `~/.dsh/channel-pack/state.json` + `~/.dsh/.credentials.yaml` 的 `refs.<credentialRef>` → trae / raccoon
- `~/.dsh/workbuddy-vault/{cn,global}/*.json` → workbuddy

也可以直接在桌面端「模型网关」页点「从 DSH 插件导入」。

## 启动与鉴权

```bash
./aa-gateway --data-dir ~/.agentary/desktop serve
```

- 只监听 `127.0.0.1:18832`（端口在 `gateway.json` 可改）。
- 所有 `/v1/*` 与 `/control/*` 接口要求 `Authorization: Bearer <gateway.json 的 apiKey>` 或 `x-api-key`。
- 桌面端会自动拉起并守护进程；DSH 与 Claude 都用同一个 API key 接入。

## 接口

- `GET /v1/models`：只列白名单内模型，`id` 为 `渠道/模型`，字段兼容 8326 网关（`name` 不带倍率）。
- `POST /v1/chat/completions`（OpenAI，流式/非流式、tools、reasoning、图片、usage）
- `POST /v1/messages`、`POST /v1/messages/count_tokens`（Anthropic）
- `POST /v1/responses`（Responses API）
- `POST /control/refresh-models`（桌面「刷新清单」按钮）：拉取单个渠道的上游目录并写入 `gateway.json` 缓存，无定时刷新
- `POST /control/login/start` `{channel}`、`GET /control/login/status?channel=`：网页登录。`workbuddy` / `workbuddy-global` 走网关轮询上游（OAuth state），`raccoon` 走本机回环回调（`/authorize?login_source=desktop&desktop_callback=loopback&redirect=http://127.0.0.1:<port>/auth/callback&state=…` → `POST /api/web/auth/v1/login_with_authorization_code`）；成功后按账号 uid 的哈希写入号池（`raccoon-<12 hex>`），重复登录更新同一账号
- `GET /control/status`：账号冷却与目录摘要

白名单在 `/v1/models` 与每次请求校验两层生效；`gateway.json` 变更后网关按 mtime 热加载，不必重启。
未勾选的模型请求返回 `403 model_not_allowed`。

## 账号池

- `gateway.json` 里账号数组顺序即降级顺序（桌面拖拽排序）。
- 一个账号 429 时写入 `coolUntil`（界面显示冷却中）并在同一请求内换下一个；槽位满（每账号默认 2）同样换号。
- 401 先单飞刷新 token（进程内单飞 + 跨进程 `flock`，拿锁后重读磁盘新票；WorkBuddy
  还会比对并回写 DSH `workbuddy-vault` 同一 `sid` 的凭据，绝不重放已轮换的旧 refresh token）
  并用新票重试一次；只有刷新端点也拒绝（或凭据不可续期）才标记为需重新登录。
  外部重新导入新凭据后，判死标记自动清除。WorkBuddy 的 APISIX 边缘 HTML 401 视为
  上游路由/策略拦截，不当成登录态失效判死，直接换下一个账号。
- 所有账号都不可用时返回 429，附各账号原因。

## DSH 接入

```bash
scripts/dsh-gateway-profile.sh
```

脚本会备份 `~/.dsh/profiles/desktop/cordis.patch.yml`，在 `llm-pi-ai.providers` 下新增
`agentary-gateway`（`api: openai-completions`、`baseURL: http://127.0.0.1:18832/v1`；
模型列表取 `gateway.json` 的白名单）。API key 通过 `apiKeyEnv: AGENTARY_GATEWAY_KEY` 引用，
需要把 `gateway.json` 的 `apiKey` 写入 DSH 凭据库；不改现有插件、不接管 8326。

## Claude 桌面端接入

Claude 3p 由 `/etc/claude-desktop/managed-settings.json` 指定 base URL（当前是
`http://127.0.0.1:18765` 的本地桥接服务）。要切到网关，只需把
`inferenceGatewayBaseUrl` 改为 `http://127.0.0.1:18832`、`inferenceGatewayApiKey` 改为网关
API key、`modelDiscoveryEnabled` 设为 `true`（或按 `/v1/models` 静态列模型），然后重启 Claude。
`/v1/models` 的 `name` 不带倍率后缀。

## 测试

```bash
cd rust && cargo test -p aa-gateway
cd desktop/charts && npm run build
cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew :app:compileDebugKotlin
```
