CREATE TABLE IF NOT EXISTS session_attachment_uploads (
    upload_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    name TEXT NOT NULL,
    media_type TEXT NOT NULL,
    size BIGINT NOT NULL,
    sha256 TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (upload_id, file_id)
);

CREATE INDEX IF NOT EXISTS session_attachment_uploads_created_idx
    ON session_attachment_uploads (created_at);
