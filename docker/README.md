# Docker

自托管部署只需要一个镜像：FastAPI Server 同时提供 API、WebSocket，以及 DSH 插件用的
网页登录页（`server/agent_server/web/index.html`）。没有独立的 Web 前端构建，
也没有 Electron 桌面端。

## 镜像

`docker/Dockerfile` 构建生产镜像：安装 `server/` 依赖，把登录页一起打进去。

```bash
docker build -f docker/Dockerfile -t agents-anywhere-server:latest .
```

`docker/Dockerfile.dev` 额外安装开发依赖，启动时先跑数据库迁移，再以
`0.0.0.0:8000` 启动 uvicorn（不挂载源码，源码改动需要重建镜像；VM 上的开发模式
另用 Compose override 挂载源码，见仓库根目录的 `sync-to-vm.sh`）。

```bash
docker build -f docker/Dockerfile.dev -t agents-anywhere:dev .
docker run --rm -it -p 5174:8000 -v agents-anywhere-data:/data \
  -e AGENT_SERVER_DB_URL=postgresql+asyncpg://agents:password@host.docker.internal:5432/agents_anywhere \
  -e AGENT_SERVER_REDIS_URL=redis://host.docker.internal:6379/0 \
  -e AGENT_SERVER_SECRET=change-me-before-production \
  agents-anywhere:dev
```

打开 `http://127.0.0.1:5174/` 会看到插件登录页。

## Compose

`docker/docker-compose.postgres.yml` 跑 PostgreSQL 17、Redis 8 和 Server：

```bash
POSTGRES_PASSWORD=change-me \
AGENT_SERVER_SECRET=change-me-too \
docker compose -f docker/docker-compose.postgres.yml up --build
```

服务：

- `postgres-next`：PostgreSQL 17
- `redis-next`：跨实例协调、Pub/Sub、Timeline 序列号与写缓冲
- `migrate-next`：启动前跑一次数据库迁移
- `server-next`：FastAPI 后端 + 插件登录页，对外端口 `${AGENTS_ANYWHERE_WEB_PORT:-5174}`

常用变量：

- `AGENT_SERVER_PUBLIC_ORIGIN`：反向代理后的公网地址，OAuth 回调会用它
- `AGENT_SERVER_FILES_BACKEND` / `AGENT_SERVER_FILES_S3_*`：文件存储，默认本地 `/data/agent-server.files`
- `REDIS_MAXMEMORY`（默认 `256mb`）、`REDIS_MAXMEMORY_POLICY=noeviction`
- `AGENT_SERVER_TIMELINE_REVISION_LEASE_SIZE`（默认 `4096`）
- `AGENT_SERVER_WORKERS` / `AGENT_SERVER_EVENT_WORKERS`：默认 1 / 2，单机不需要调大

## 本地

根目录的 `./local-up.sh` 会起 PostgreSQL/Redis 容器（`docker/docker-compose.local.yml`）
和源码里的 Server，登录页由 Server 自己提供：`http://127.0.0.1:8000/`。