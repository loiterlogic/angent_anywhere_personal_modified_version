-- Phase 2 expand-only schema additions. Applied by `aa-server migrate`.
-- The Python/Alembic baseline (v2_64) stays authoritative until Phase 3 retires it;
-- this migration only adds tables and never rewrites existing rows.

CREATE TABLE IF NOT EXISTS aa_request_idempotency (
    scope            TEXT NOT NULL,
    idempotency_key  TEXT NOT NULL,
    request_hash     TEXT NOT NULL,
    status_code      INTEGER NOT NULL,
    response_json    TEXT NOT NULL,
    created_at       TEXT NOT NULL,
    PRIMARY KEY (scope, idempotency_key)
);

CREATE INDEX IF NOT EXISTS aa_request_idempotency_created_idx
    ON aa_request_idempotency (created_at);

-- Rows older than the retention window are removed by `aa-server migrate`.
-- Kept tiny on purpose: only request retries/duplicates read this table.
