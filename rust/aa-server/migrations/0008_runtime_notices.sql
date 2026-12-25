-- RuntimeLive notice projection delivered from Connector ingest.
-- Notices are non-durable runtime facts: rows never advance sessions.seq,
-- and clients rebuild them from snapshots or recovery. Revisions stop older
-- notifications from overwriting a newer notice state.

CREATE TABLE IF NOT EXISTS session_runtime_notices (
    session_id   TEXT NOT NULL,
    notice_id    TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    revision     BIGINT NOT NULL DEFAULT 1,
    updated_seq  BIGINT NOT NULL DEFAULT 0,
    updated_at   TEXT NOT NULL,
    PRIMARY KEY (session_id, notice_id)
);

CREATE INDEX IF NOT EXISTS session_runtime_notices_session_idx
    ON session_runtime_notices (session_id, updated_seq, notice_id);
