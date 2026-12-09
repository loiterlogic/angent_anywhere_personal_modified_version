FROM python:3.12-slim AS server

ARG APT_MIRROR=
ARG PIP_INDEX_URL=

ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1 \
    UV_PROJECT_ENVIRONMENT=/opt/venv \
    PYTHONPATH=/app/server \
    AGENT_SERVER_HOST=0.0.0.0 \
    AGENT_SERVER_STATIC_DIR=/app/server/agent_server/web

WORKDIR /app

RUN if [ -n "$APT_MIRROR" ]; then \
        sed -i "s|http://deb.debian.org/debian|$APT_MIRROR|g; s|http://deb.debian.org/debian-security|$APT_MIRROR-security|g" /etc/apt/sources.list.d/debian.sources; \
    fi \
    && apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini git \
    && rm -rf /var/lib/apt/lists/* \
    && if [ -n "$PIP_INDEX_URL" ]; then pip config set global.index-url "$PIP_INDEX_URL"; fi \
    && pip install --no-cache-dir uv

COPY server/pyproject.toml ./server/
RUN if [ -n "$PIP_INDEX_URL" ]; then export UV_INDEX_URL="$PIP_INDEX_URL"; fi \
    && cd server && uv sync --no-dev --no-install-project

COPY server ./server

RUN mkdir -p /data
VOLUME ["/data"]

EXPOSE 8000
WORKDIR /app/server
ENTRYPOINT ["tini", "--"]
CMD ["uv", "run", "--no-sync", "python", "-m", "agent_server.main"]