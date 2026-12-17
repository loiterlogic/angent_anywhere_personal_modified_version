-- Search only indexes message text.
--
-- The previous `idx_timeline_items_text_trgm` covered the whole `payload_json`
-- column. DSH writes large `tool` payloads (diffs, file contents) on every tool
-- call, and each of those writes rewrote that 158 MB GIN index: a single 225 kB
-- tool row took ~3 s, so a full inventory or snapshot batch outlasted the
-- reverse proxy's 60 s timeout. Message text is a few MB in total, so the
-- search index stays small and tool output no longer pays for it.
--
-- `\u0000` cannot be converted to text, so a payload that carries one is
-- indexed as an empty string instead of failing the write.

DROP INDEX IF EXISTS idx_timeline_items_text_trgm;

CREATE INDEX IF NOT EXISTS idx_timeline_items_message_trgm
    ON timeline_items USING gin (
        (CASE WHEN strpos(payload_json, '\u0000') > 0 THEN ''
              ELSE payload_json::jsonb -> 'content' ->> 'text' END) gin_trgm_ops
    )
    WHERE type = 'message';
