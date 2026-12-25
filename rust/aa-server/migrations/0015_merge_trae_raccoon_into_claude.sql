-- Merge historical trae / raccoon usage into the claude series.
--
-- The usage report now only knows codex / antigravity / dsh / claude; the two
-- retired tools keep their past facts but under the `claude` label so the
-- totals do not drop. A record that would collide with an existing claude row
-- on the (user_id, tool, origin, event_id) primary key is dropped first.
DELETE FROM public.model_usage_records AS t
USING public.model_usage_records AS c
WHERE t.tool IN ('trae', 'raccoon')
  AND c.tool = 'claude'
  AND t.user_id = c.user_id
  AND t.origin = c.origin
  AND t.event_id = c.event_id;

UPDATE public.model_usage_records
SET tool = 'claude'
WHERE tool IN ('trae', 'raccoon');
