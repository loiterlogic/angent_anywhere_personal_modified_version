#!/usr/bin/env bash
# P3 isolated upgrade + restore drill against a disposable database.
#
# 1. Drop and recreate `aa_p3_drill` (never the production database).
# 2. Migrate to 0013 only, seed representative rows (users, connectors,
#    sessions, projects, usage facts, prices, goals, plans, workflows).
# 3. Snapshot before/after row counts, then apply 0014 (drop usage_budgets and
#    instance_settings).
# 4. Restore the pre-upgrade dump into a second database and verify the same
#    counts and the dropped tables come back.
set -euo pipefail

container="${AA_TEST_PG_CONTAINER:-aa-rust-test-pg}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$root/.box-agent-scratch/p3"
mkdir -p "$work"

q() { docker exec "$container" psql -qtAX -U agentary -d "$1" -c "$2"; }

docker exec "$container" psql -q -U agentary -d postgres -c \
  "DROP DATABASE IF EXISTS aa_p3_drill;" -c "CREATE DATABASE aa_p3_drill;"

# Schema at 0013: run the 0000..0013 files in order (skip 0014).
for f in "$root"/rust/aa-server/migrations/00{00..09}_*.sql \
         "$root"/rust/aa-server/migrations/001{0..3}_*.sql; do
  docker exec -i "$container" psql -q -v ON_ERROR_STOP=1 -U agentary -d aa_p3_drill -f - < "$f"
done

docker exec -i "$container" psql -q -v ON_ERROR_STOP=1 -U agentary -d aa_p3_drill <<'SQL'
INSERT INTO users (id, password_hash, role, disabled, email, email_verified_at, display_name, created_at, updated_at)
VALUES ('u_drill', 'hash', 'admin', 0, 'drill@test.local', '2026-01-01T00:00:00Z', 'Drill', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');

INSERT INTO connectors (id, user_id, name, connector_kind, device_os, status, last_seen_at, token_hash, token_prefix, revoked, created_at, updated_at)
VALUES ('c_drill', 'u_drill', 'Drill Connector', 'cli', 'linux', 'online', '2026-01-01T00:00:00Z', 'hash', 'tok', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');

INSERT INTO projects (id, user_id, connector_id, name, workspace_path, workspace_key, pinned, created_at, updated_at, manually_created)
VALUES ('p_drill', 'u_drill', 'c_drill', 'Drill', '/tmp/drill', '/tmp/drill', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', false);

INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, status, seq, updated_seq, created_at, updated_at, project_id)
VALUES ('s_drill', 'c_drill', 'codex', 'codex', 'ext_drill', 'idle', 0, 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'p_drill');

INSERT INTO session_goals (session_id, goal_id, status, source_revision, payload, created_at, updated_at)
VALUES ('s_drill', 'g_drill', 'active', 1, '{"objective":"keep"}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');

INSERT INTO usage_budgets (user_id, period, limit_cny, thresholds_json, enabled, updated_at)
VALUES ('u_drill', 'month', 100, '[80,100]', 1, '2026-01-01T00:00:00Z');

INSERT INTO instance_settings (key, value, updated_at)
VALUES ('registration_open', 'true', '2026-01-01T00:00:00Z');
SQL

tables="SELECT string_agg(table_name, ',' ORDER BY table_name) FROM information_schema.tables WHERE table_schema='public'"
before_tables="$(q aa_p3_drill "$tables")"
before_counts="$(q aa_p3_drill "SELECT (SELECT count(*) FROM users)||'/'||(SELECT count(*) FROM connectors)||'/'||(SELECT count(*) FROM projects)||'/'||(SELECT count(*) FROM sessions)||'/'||(SELECT count(*) FROM session_goals)")"

docker exec "$container" sh -c 'pg_dump -U agentary -d aa_p3_drill --format=custom --no-owner --no-privileges' > "$work/aa_p3_before.dump"

docker exec -i "$container" psql -q -v ON_ERROR_STOP=1 -U agentary -d aa_p3_drill -f - < \
  "$root/rust/aa-server/migrations/0014_drop_unused_budget_registration.sql"

after_tables="$(q aa_p3_drill "$tables")"
after_counts="$(q aa_p3_drill "SELECT (SELECT count(*) FROM users)||'/'||(SELECT count(*) FROM connectors)||'/'||(SELECT count(*) FROM projects)||'/'||(SELECT count(*) FROM sessions)||'/'||(SELECT count(*) FROM session_goals)")"

docker exec "$container" psql -q -U agentary -d postgres -c \
  "DROP DATABASE IF EXISTS aa_p3_restore;" -c "CREATE DATABASE aa_p3_restore;"
docker exec -i "$container" sh -c 'pg_restore -U agentary -d aa_p3_restore --no-owner --no-privileges' < "$work/aa_p3_before.dump"
restored_tables="$(q aa_p3_restore "$tables")"
restored_counts="$(q aa_p3_restore "SELECT (SELECT count(*) FROM users)||'/'||(SELECT count(*) FROM connectors)||'/'||(SELECT count(*) FROM projects)||'/'||(SELECT count(*) FROM sessions)||'/'||(SELECT count(*) FROM session_goals)")"

echo "before counts: $before_counts"
echo "after  counts: $after_counts"
echo "restore counts: $restored_counts"
echo "budget table after upgrade: $(q aa_p3_drill "SELECT to_regclass('public.usage_budgets')::text")"
echo "budget table after restore: $(q aa_p3_restore "SELECT to_regclass('public.usage_budgets')::text")"
echo "settings table after upgrade: $(q aa_p3_drill "SELECT to_regclass('public.instance_settings')::text")"
echo "settings table after restore: $(q aa_p3_restore "SELECT to_regclass('public.instance_settings')::text")"

[[ "$before_counts" == "$after_counts" ]] || { echo "row counts changed by cleanup" >&2; exit 1; }
[[ "$before_counts" == "$restored_counts" ]] || { echo "restore row counts differ" >&2; exit 1; }
[[ "$(q aa_p3_drill "SELECT to_regclass('public.usage_budgets')::text")" == "" ]] || { echo "usage_budgets survived" >&2; exit 1; }
[[ "$(q aa_p3_drill "SELECT to_regclass('public.instance_settings')::text")" == "" ]] || { echo "instance_settings survived" >&2; exit 1; }
[[ "$(q aa_p3_restore "SELECT to_regclass('public.usage_budgets')::text")" != "" ]] || { echo "usage_budgets not restored" >&2; exit 1; }
[[ "$(q aa_p3_restore "SELECT to_regclass('public.instance_settings')::text")" != "" ]] || { echo "instance_settings not restored" >&2; exit 1; }
echo "P3 drill OK (tables before: $before_tables)"
