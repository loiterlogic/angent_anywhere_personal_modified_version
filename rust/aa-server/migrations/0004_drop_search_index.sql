-- Search feature removed: drop the message trigram index so timeline writes do not maintain it.
DROP INDEX IF EXISTS idx_timeline_items_message_trgm;
