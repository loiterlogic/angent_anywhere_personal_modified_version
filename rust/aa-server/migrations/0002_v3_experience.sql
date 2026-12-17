-- Phase 7 experience modules: full-text search indexes and usage budgets.

CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE INDEX IF NOT EXISTS idx_sessions_title_trgm
    ON sessions USING gin (title gin_trgm_ops);

CREATE INDEX IF NOT EXISTS idx_timeline_items_text_trgm
    ON timeline_items USING gin (payload_json gin_trgm_ops);

CREATE INDEX IF NOT EXISTS idx_tasks_title_trgm
    ON tasks USING gin (title gin_trgm_ops);

CREATE TABLE IF NOT EXISTS usage_budgets (
    user_id                TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    period                 TEXT NOT NULL DEFAULT 'month',
    limit_cny              NUMERIC(20, 6) NOT NULL,
    thresholds_json        TEXT NOT NULL DEFAULT '[80,100]',
    enabled                INTEGER NOT NULL DEFAULT 1,
    last_notified_period   TEXT,
    last_notified_threshold INTEGER,
    updated_at             TEXT NOT NULL
);
