# Agentary（单人自用改造版）

从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere)
复制并裁剪而来的自托管部署，只保留自己实际使用的部分：

- **Server**（`rust/aa-server`）：部署在一台 VM 上，提供 API、实时通道、会话存储，以及桌面端登录页。
- **Connector**（`rust/aa-connector`）：跑在工作电脑上，由桌面应用托管（或单独用 CLI 启动），把本机的 Codex / DSH（官方 `dsh --profile acp`）/ Antigravity 桌面（Bridge）/ 小浣熊会话提供给 Server。
- **桌面应用**（`desktop/`）：Linux only 的 Tauri 2 轻量宿主（无对话界面），提供用量统计、设备/Connector 状态、账号与运行时设置，并由常驻 daemon 托管内置 Connector 与托盘。
- **Android**（`android/`）：日常使用的手机端。
- **桌面端登录页**：由 Server 同源提供（`rust/aa-server/web/index.html`，编译时内嵌），只处理账号登录和授权回调，不是 Web 控制台。

**没有** Web 控制台；桌面应用只做服务托管与用量查看，不提供对话。历史 Python `server/`、`connector/`
参考实现已删除。`contracts/` 与 `docker/` 分别保留协议 fixtures/错误文案和部署资产。

## 怎么跑

1. 在 VM 上启动 Server（Compose，见 [docker/README.md](docker/README.md)）。
2. 打开桌面应用（`~/Applications/Agentary.AppImage` 或 `./desktop/dist/Agentary.AppImage`），输入自己的 Server 地址并通过浏览器完成登录；应用 daemon 会托管本机 Connector（DSH 会话由 Connector 直接以官方 `dsh --profile acp` 接入，无需 DSH 插件）。
3. 手机 App 连接同一个 Server 地址，即可查看和接管会话。

部署地址、账号、环境坑与已知问题见 [PROJECT.md](PROJECT.md)；仓库速览见 [AGENTS.md](AGENTS.md)。

## 常用命令

各子项目独立安装依赖、独立构建：

- Rust：`./scripts/check-rust.sh`（fmt + clippy + test）；PostgreSQL 集成测试用 `scripts/run-aa-server-tests.sh`
- 桌面应用：`cd desktop && cargo build --release`；`./desktop/build-appimage.sh` 打包 `desktop/dist/Agentary.AppImage`；`./desktop/install.sh` 安装到 `~/Applications/Agentary.AppImage`
- Android：`cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`

同步到 VM：`./sync-to-vm.sh`（`--prod` 重建镜像）。

## 许可

基于 Apache-2.0 的 Agentary 修改，保留原项目版权与许可。
