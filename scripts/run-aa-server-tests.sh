#!/usr/bin/env bash
# Run aa-server PostgreSQL integration tests against a disposable database.
#
# Provisioning uses postgres:17-alpine in Docker. The Rust `aa-server migrate`
# command creates the schema from the embedded v2.64 baseline; Python/Alembic
# is not required. Never point this at production.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
container="${AA_TEST_PG_CONTAINER:-aa-rust-test-pg}"
port="${AA_TEST_PG_PORT:-55434}"

if [[ -n "${AA_TEST_DATABASE_URL:-}" ]]; then
  db_url="$AA_TEST_DATABASE_URL"
else
  if ! docker ps -a --format '{{.Names}}' | grep -qx "$container"; then
    docker run -d --name "$container" \
      -e POSTGRES_USER=agents_anywhere \
      -e POSTGRES_PASSWORD=agents_anywhere_dev_password \
      -e POSTGRES_DB=aa_rust_test \
      -p "127.0.0.1:${port}:5432" \
      postgres:17-alpine >/dev/null
  fi
  docker start "$container" >/dev/null
  ready=0
  for _ in $(seq 1 100); do
    if docker exec "$container" pg_isready -U agents_anywhere -d aa_rust_test >/dev/null 2>&1; then
      ready=1
      break
    fi
    sleep 0.2
  done
  if [[ "$ready" != 1 ]]; then
    echo "PostgreSQL test container did not become ready" >&2
    exit 1
  fi
  db_url="postgres://agents_anywhere:agents_anywhere_dev_password@127.0.0.1:${port}/aa_rust_test"

  # Start from an empty schema so the embedded baseline path is exercised.
  docker exec "$container" psql -q -U agents_anywhere -d aa_rust_test \
    -c "DROP SCHEMA public CASCADE; CREATE SCHEMA public;"
fi

cd "$root/rust"
AGENT_SERVER_DB_URL="$db_url" cargo run -q -p aa-server -- migrate
AA_TEST_DATABASE_URL="$db_url" cargo test -p aa-server --test postgres_data_plane -- --test-threads=1 "$@"
