#!/usr/bin/env bash

set -Eeuo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUST_DIR="${ROOT_DIR}/rust"
COMPOSE_FILE="${ROOT_DIR}/docker/docker-compose.local.yml"
ENV_FILE="${AGENTS_ANYWHERE_ENV_FILE:-${ROOT_DIR}/.env.local}"
ENV_FILE_EXPLICIT=false
CONNECTOR_CONFIG_EXPLICIT=false
LISTEN_HOST_CLI=""
SKIP_INSTALL=false
WITH_CONNECTOR=false
SERVER_RELOAD=false
RESET_DATA=false
SHUTTING_DOWN=false
SERVICE_PIDS=()
SERVICE_NAMES=()

export PATH="$HOME/.cargo/bin:$PATH"

usage() {
  cat <<'EOF'
Start the local Agents Anywhere stack (Rust aa-server + PostgreSQL).

Usage:
  ./local-up.sh [options]

Options:
  --env-file PATH       Load environment overrides from PATH
  --listen [HOST]       Bind the Server (HOST defaults to 0.0.0.0)
  --public              Alias for --listen 0.0.0.0
  --skip-install        Skip cargo build
  --with-connector      Also start the local Connector
  --connector-config P  Connector config used with --with-connector
  --reload              Accepted for compatibility; aa-server has no source reload
  --no-reload           Disable source reload (default)
  --access-log          Accepted for compatibility (structured logs)
  --reset-data          Remove the local PostgreSQL volume first
  -h, --help            Show this help

The stack uses Docker PostgreSQL; Redis is no longer required. Ctrl-C stops the
applications; PostgreSQL stays running for the next launch.
EOF
}

fail() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}

CONNECTOR_CONFIG="${AGENT_CONNECTOR_CONFIG:-${HOME}/.agents-anywhere/connector.json}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --env-file) ENV_FILE="$2"; ENV_FILE_EXPLICIT=true; shift 2 ;;
    --listen)
      LISTEN_HOST_CLI="0.0.0.0"
      if [[ $# -ge 2 && "$2" != -* ]]; then LISTEN_HOST_CLI="$2"; shift 2; else shift; fi ;;
    --public) LISTEN_HOST_CLI="0.0.0.0"; shift ;;
    --skip-install) SKIP_INSTALL=true; shift ;;
    --with-connector) WITH_CONNECTOR=true; shift ;;
    --connector-config) CONNECTOR_CONFIG="$2"; CONNECTOR_CONFIG_EXPLICIT=true; shift 2 ;;
    --reload) SERVER_RELOAD=true; shift ;;
    --no-reload) SERVER_RELOAD=false; shift ;;
    --access-log) shift ;;
    --reset-data) RESET_DATA=true; shift ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
  esac
done

if [[ -f "${ENV_FILE}" ]]; then
  set -a
  # shellcheck disable=SC1090
  source "${ENV_FILE}"
  set +a
elif [[ "${ENV_FILE_EXPLICIT}" == true ]]; then
  fail "environment file not found: ${ENV_FILE}"
fi

if [[ -z "${AGENT_SERVER_SECRET:-}" ]]; then
  command -v openssl >/dev/null 2>&1 || fail "openssl is required to generate the local Server secret"
  AGENT_SERVER_SECRET="$(openssl rand -hex 32)"
  (
    umask 077
    touch "${ENV_FILE}"
    chmod 600 "${ENV_FILE}"
    printf '\nAGENT_SERVER_SECRET=%s\n' "${AGENT_SERVER_SECRET}" >>"${ENV_FILE}"
  )
  printf '[local] Generated and saved the Server secret to %s\n' "${ENV_FILE}"
elif [[ ${#AGENT_SERVER_SECRET} -lt 32 || "${AGENT_SERVER_SECRET}" == "agent-server-dev-secret" ]]; then
  fail "AGENT_SERVER_SECRET must contain at least 32 characters and must not use the development default"
fi
export AGENT_SERVER_SECRET

if [[ "${CONNECTOR_CONFIG_EXPLICIT}" != true ]]; then
  CONNECTOR_CONFIG="${AGENT_CONNECTOR_CONFIG:-${HOME}/.agents-anywhere/connector.json}"
fi

LISTEN_HOST="${AGENTS_ANYWHERE_LISTEN_HOST:-127.0.0.1}"
if [[ -n "${LISTEN_HOST_CLI}" ]]; then
  LISTEN_HOST="${LISTEN_HOST_CLI}"
  SERVER_HOST="${LISTEN_HOST}"
fi
SERVER_HOST="${SERVER_HOST:-${LISTEN_HOST}}"
SERVER_PORT="${SERVER_PORT:-8000}"
LOCAL_ACCESS_HOST="127.0.0.1"
LOCAL_DIR="${AGENTS_ANYWHERE_LOCAL_DIR:-${ROOT_DIR}/.local-dev}"
LOG_DIR="${LOCAL_DIR}/logs"
RUN_DIR="${LOCAL_DIR}/run"
AGENT_SERVER_FILES_LOCAL_ROOT="${AGENT_SERVER_FILES_LOCAL_ROOT:-${LOCAL_DIR}/files}"
POSTGRES_PORT="${AGENTS_ANYWHERE_POSTGRES_PORT:-55432}"
POSTGRES_PASSWORD="${POSTGRES_PASSWORD:-agents_anywhere_dev_password}"
AGENT_SERVER_DB_URL="${AGENT_SERVER_DB_URL:-postgresql://agents_anywhere:${POSTGRES_PASSWORD}@127.0.0.1:${POSTGRES_PORT}/agents_anywhere}"
LOCAL_SERVER_URL="http://${LOCAL_ACCESS_HOST}:${SERVER_PORT}"
AGENTS_ANYWHERE_API="${AGENTS_ANYWHERE_API:-${LOCAL_SERVER_URL}}"
SERVER_PUBLIC_ORIGIN="${AGENT_SERVER_PUBLIC_ORIGIN:-${LOCAL_SERVER_URL}}"
SERVER_BINARY="${RUST_DIR}/target/debug/aa-server"
CONNECTOR_BINARY="${RUST_DIR}/target/debug/anywhere-cli"

if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
  RESET=$'\033[0m'; RED=$'\033[31m'; GREEN=$'\033[32m'; YELLOW=$'\033[33m'; CYAN=$'\033[36m'
else
  RESET=""; RED=""; GREEN=""; YELLOW=""; CYAN=""
fi

require_command() {
  command -v "$1" >/dev/null 2>&1 || fail "missing command: $1"
}

assert_port_available() {
  local port="$1" name="$2"
  if nc -z 127.0.0.1 "${port}" >/dev/null 2>&1; then
    fail "port ${port} is already in use (${name})"
  fi
}

for command in cargo curl docker nc pgrep ps; do
  require_command "${command}"
done
docker compose version >/dev/null 2>&1 || fail "Docker Compose v2 is required"
docker info >/dev/null 2>&1 || fail "Docker is not running. Start Docker, then run ./local-up.sh again"

if [[ "${RESET_DATA}" == true ]]; then
  printf '%s[setup]%s Removing local PostgreSQL data volume...\n' "${YELLOW}" "${RESET}"
  docker compose -f "${COMPOSE_FILE}" down --remove-orphans --volumes
fi

assert_port_available "${SERVER_PORT}" "server"
if [[ -z "$(docker compose -f "${COMPOSE_FILE}" ps --status running -q postgres)" ]]; then
  assert_port_available "${POSTGRES_PORT}" "postgres"
fi

mkdir -p "${LOG_DIR}" "${RUN_DIR}" "${AGENT_SERVER_FILES_LOCAL_ROOT}"
chmod 700 "${LOCAL_DIR}"

cleanup() {
  local status=$?
  if [[ "${SHUTTING_DOWN}" == true ]]; then
    return
  fi
  SHUTTING_DOWN=true
  trap - EXIT INT TERM
  printf '\n%s[local]%s Stopping services...\n' "${YELLOW}" "${RESET}"
  local pid
  for pid in "${SERVICE_PIDS[@]-}"; do
    [[ -n "${pid}" ]] && kill -TERM "${pid}" >/dev/null 2>&1 || true
  done
  sleep 0.5
  for pid in "${SERVICE_PIDS[@]-}"; do
    if [[ -n "${pid}" ]] && kill -0 "${pid}" >/dev/null 2>&1; then
      kill -KILL "${pid}" >/dev/null 2>&1 || true
    fi
  done
  exit "${status}"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [[ "${SKIP_INSTALL}" != true ]]; then
  printf '%s[setup]%s Building aa-server...\n' "${CYAN}" "${RESET}"
  (cd "${RUST_DIR}" && cargo build -p aa-server --bin aa-server)
fi
[[ -x "${SERVER_BINARY}" ]] || fail "missing ${SERVER_BINARY}; run without --skip-install"

printf '%s[setup]%s Starting PostgreSQL...\n' "${CYAN}" "${RESET}"
AGENTS_ANYWHERE_POSTGRES_PORT="${POSTGRES_PORT}" \
POSTGRES_PASSWORD="${POSTGRES_PASSWORD}" \
  docker compose -f "${COMPOSE_FILE}" up -d --wait

printf '%s[setup]%s Applying embedded schema migrations...\n' "${CYAN}" "${RESET}"
AGENT_SERVER_DB_URL="${AGENT_SERVER_DB_URL}" "${SERVER_BINARY}" migrate

start_service() {
  local name="$1" color="$2" directory="$3"
  shift 3
  local log_file="${LOG_DIR}/${name}.log"
  : >"${log_file}"
  (
    cd "${directory}"
    exec "$@"
  ) >"${log_file}" 2>&1 &
  SERVICE_PIDS+=("$!")
  SERVICE_NAMES+=("${name}")
}

check_services() {
  local index
  for ((index = 0; index < ${#SERVICE_PIDS[@]}; index++)); do
    if ! kill -0 "${SERVICE_PIDS[$index]}" >/dev/null 2>&1; then
      local name="${SERVICE_NAMES[$index]}"
      printf '%s[local]%s %s stopped unexpectedly. Last log lines:\n' "${RED}" "${RESET}" "${name}" >&2
      tail -n 40 "${LOG_DIR}/${name}.log" >&2 || true
      return 1
    fi
  done
}

wait_for_url() {
  local name="$1" url="$2" attempt=0
  while ((attempt < 60)); do
    check_services || fail "${name} stopped during startup"
    if curl --fail --silent --output /dev/null "${url}"; then
      printf '%s[ready]%s %-9s %s\n' "${GREEN}" "${RESET}" "${name}" "${url}"
      return
    fi
    attempt=$((attempt + 1))
    sleep 1
  done
  fail "${name} did not become ready: ${url}"
}

if [[ "${SERVER_RELOAD}" == true ]]; then
  printf '%s[local]%s --reload is not supported by aa-server; restart manually after edits.\n' "${YELLOW}" "${RESET}"
fi

start_service server "${CYAN}" "${RUST_DIR}" \
  env \
  "AGENT_SERVER_DB_URL=${AGENT_SERVER_DB_URL}" \
  "AGENT_SERVER_HOST=${SERVER_HOST}" \
  "AGENT_SERVER_PORT=${SERVER_PORT}" \
  "AGENT_SERVER_SECRET=${AGENT_SERVER_SECRET}" \
  "AGENT_SERVER_FILES_LOCAL_ROOT=${AGENT_SERVER_FILES_LOCAL_ROOT}" \
  "AGENT_SERVER_PUBLIC_ORIGIN=${SERVER_PUBLIC_ORIGIN}" \
  "${SERVER_BINARY}"

if [[ "${WITH_CONNECTOR}" == true ]]; then
  if [[ -z "${AGENT_CONNECTOR_ID:-}" || -z "${AGENT_CONNECTOR_TOKEN:-}" ]]; then
    [[ -f "${CONNECTOR_CONFIG}" ]] || fail \
      "--with-connector requires AGENT_CONNECTOR_ID and AGENT_CONNECTOR_TOKEN, or config ${CONNECTOR_CONFIG}"
  fi
  if [[ "${SKIP_INSTALL}" != true ]]; then
    printf '%s[setup]%s Building aa-connector...\n' "${CYAN}" "${RESET}"
    (cd "${RUST_DIR}" && cargo build -p aa-connector --bin anywhere-cli)
  fi
  CONNECTOR_ARGS=(start --config "${CONNECTOR_CONFIG}")
  if [[ -n "${AGENT_CONNECTOR_ID:-}" && -n "${AGENT_CONNECTOR_TOKEN:-}" ]]; then
    CONNECTOR_ARGS+=(--server-url "${LOCAL_SERVER_URL}" --connector-id "${AGENT_CONNECTOR_ID}" --connector-token "${AGENT_CONNECTOR_TOKEN}")
  fi
  start_service connector "${YELLOW}" "${RUST_DIR}" "${CONNECTOR_BINARY}" "${CONNECTOR_ARGS[@]}"
fi

wait_for_url server "${LOCAL_SERVER_URL}/api/v2/health"

printf '\n%s[local]%s Stack is ready.\n' "${GREEN}" "${RESET}"
printf '  Server:     %s\n' "${AGENTS_ANYWHERE_API}"
printf '  Login:      %s/\n' "${AGENTS_ANYWHERE_API}"
printf '  PostgreSQL: 127.0.0.1:%s/agents_anywhere\n' "${POSTGRES_PORT}"
printf '  Logs:       %s\n' "${LOG_DIR}"
printf '  Stop:       Ctrl-C\n\n'

while true; do
  check_services || fail "a service stopped unexpectedly"
  sleep 1
done
