CREATE TABLE IF NOT EXISTS session_runtime_projections (
    session_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    revision BIGINT NOT NULL DEFAULT 0,
    payload_json TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (session_id, kind)
);

CREATE INDEX IF NOT EXISTS session_runtime_projections_updated_idx
    ON session_runtime_projections (updated_at);
