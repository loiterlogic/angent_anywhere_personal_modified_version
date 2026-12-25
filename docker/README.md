# Docker

自托管部署只需要一个镜像：Rust `aa-server` 同时提供 API、WebSocket，以及桌面端 OAuth
登录页（`rust/aa-server/web/index.html`，编译时用 `include_str!` 内嵌进二进制，兼容 `#/desktop-oauth` 路径）。
没有独立的 Web 前端构建，也没有 Electron 桌面端，不再包含 Python Server、uvicorn 或 Redis。
历史 Python `server/`、`connector/` 参考实现已删除（2026-12-17 Phase 8）。

## 镜像

`docker/Dockerfile` 是多阶段构建：`rust:1.90-slim-bookworm` 里 `cargo build --release -p aa-server --bin aa-server`，
运行时镜像只拷贝该二进制到 `/usr/local/bin/aa-server`。

Dockerfile 使用 BuildKit cache mount 缓存 Cargo registry（`/usr/local/cargo/registry`）与
`/app/rust/target`，重复构建或只改少量源码时依赖与未受影响的 crate 直接复用缓存，只重编受影响部分。
缓存放不进镜像层，因此编译出的二进制在同一条 RUN 内复制到 `/usr/local/bin/aa-server`，最终镜像仍只有该二进制和运行时依赖。

```bash
DOCKER_BUILDKIT=1 docker build -f docker/Dockerfile -t agentary-server:3.0 .
```

新版 Docker 默认启用 BuildKit；如果被关闭，需要按上面的命令显式加 `DOCKER_BUILDKIT=1`。

`docker/Dockerfile.dev` 构建后先跑 `aa-server migrate`，再以 `0.0.0.0:8000` 启动 `aa-server`
（不挂载源码，源码改动需要重建镜像）。

```bash
docker build -f docker/Dockerfile.dev -t agentary:dev .
docker run --rm -it -p 5174:8000 -v agentary-data:/data \
  -e AGENT_SERVER_DB_URL=postgresql://agents:password@host.docker.internal:5432/agentary \
  -e AGENT_SERVER_SECRET=change-me-before-production \
  agentary:dev
```

打开 `http://127.0.0.1:5174/` 会看到桌面端登录页。

## Compose

`docker/docker-compose.postgres.yml` 跑 PostgreSQL 17、迁移和 Rust Server（不再有 Redis）：

```bash
POSTGRES_PASSWORD=change-me \
AGENT_SERVER_SECRET=change-me-too \
docker compose -f docker/docker-compose.postgres.yml up --build
```

服务：

- `postgres-next`：PostgreSQL 17
- `migrate-next`：启动前跑 `aa-server migrate`（内嵌迁移，含 v2_64 基线接管）
- `server-next`：Rust `aa-server`（API + 实时通道 + 内嵌桌面端登录页），对外端口 `${AGENTARY_WEB_PORT:-5174}`

常用变量：

- `AGENT_SERVER_DB_URL`：PostgreSQL 连接串（必填）
- `AGENT_SERVER_SECRET`：至少 32 字符的随机密钥
- `AGENT_SERVER_HOST` / `AGENT_SERVER_PORT`：监听地址与端口（默认 `0.0.0.0:8000`）
- `AGENT_SERVER_FILES_BACKEND` / `AGENT_SERVER_FILES_LOCAL_ROOT`：文件存储，目前仅支持本地后端，默认 `/data/agent-server.files`
- `AGENT_SERVER_DB_POOL_SIZE`：数据库连接池大小（默认 10）
- `RUST_LOG`：日志级别（默认 `info`）

`docker/docker-compose.8cpu.yml` 在基础配置之上放大连接池（`POSTGRES_MAX_CONNECTIONS`、`AGENT_SERVER_DB_POOL_SIZE`）。

## 本地

根目录的 `./local-up.sh` 会起 PostgreSQL 容器（`docker/docker-compose.local.yml`）
并编译运行 `rust/target/debug/aa-server`，加 `--with-connector` 还会编译并启动
`rust/target/debug/aa-connector`（Rust Connector）。登录页由 `aa-server` 内嵌提供：
`http://127.0.0.1:8000/`。不要加 `--reset-data`，除非明确要清空本地数据库。
