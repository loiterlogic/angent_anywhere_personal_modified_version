# Agents Anywhere（单人自用改造版）

从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere)
复制并裁剪而来的自托管部署，只保留自己实际使用的部分：

- **Server**（`rust/aa-server`）：部署在一台 VM 上，提供 API、实时通道、会话存储，以及 DSH 插件登录页。
- **Connector**（`rust/aa-connector`）：跑在工作电脑上，由 DSH 插件启动（或单独用 CLI 启动），把本机的 Codex / DSH / Antigravity 桌面（Bridge）/ 小浣熊会话提供给 Server。
- **Android**（`android/`）：日常使用的手机端。
- **DSH 插件**（`dsh-plugin/`）：账号登录、Connector 管理（随包 Rust 二进制）与用量。
- **DSH 插件登录页**：由 Server 同源提供（`rust/aa-server/web/index.html`，编译时内嵌），只处理账号登录和授权回调，不是 Web 控制台。

**没有** Web 控制台和 Electron 桌面客户端；这两部分已删除。历史 Python `server/`、`connector/`
参考实现也已删除。`contracts/`、`docker/`、`logo/` 是协议、部署和图标资产。

## 怎么跑

1. 在 VM 上启动 Server（Compose，见 [docker/README.md](docker/README.md)）。
2. 在 DSH 里打开插件，连接自己的 Server 地址；插件会打开浏览器登录页，登录后插件会启动本机 Connector。
3. 手机 App 连接同一个 Server 地址，即可查看和接管会话。

部署地址、账号、改造记录与环境坑见 [PROJECT.md](PROJECT.md)；动手规则见 [AGENTS.md](AGENTS.md)。

## 开发与验证

各子项目独立安装依赖、独立检查，没有统一构建命令：

- Rust（Server / Connector / 契约）：`cd rust && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
  （PostgreSQL 集成测试用 `scripts/run-aa-server-tests.sh` 的一次性测试库）
- DSH 插件：`cd dsh-plugin && node scripts/check-build.ts`（需先构建）；单测 `node --import tsx --test tests/unit/*.test.ts`
- Android：`cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`

同步到 VM：`./sync-to-vm.sh`（`--prod` 重建镜像）。

## 许可

基于 Apache-2.0 的 Agents Anywhere 修改，保留原项目版权与许可。
