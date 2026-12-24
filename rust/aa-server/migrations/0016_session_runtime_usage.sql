-- RuntimeLive live usage projection (context window tokens, per-turn usage)
-- delivered from Connector `session.usage.updated` notifications. One row per
-- session; overwritten by every newer snapshot.

CREATE TABLE IF NOT EXISTS session_runtime_usage (
    session_id   TEXT PRIMARY KEY,
    payload_json TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
