-- 0003_web_push.sql: Expand channels.type CHECK constraint to include 'web_push'.
-- Executed conditionally by SqliteStore::migrate() with PRAGMA foreign_keys = OFF
-- around this migration so existing deliveries rows referencing channels(id) are preserved.

CREATE TABLE channels_v3 (
  id          TEXT PRIMARY KEY,
  type        TEXT NOT NULL CHECK (type IN ('bark','desktop','webhook','web_push')),
  name        TEXT NOT NULL,
  enabled     INTEGER NOT NULL DEFAULT 1,
  config      TEXT NOT NULL,
  session_id  TEXT REFERENCES sessions(id) ON DELETE SET NULL,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);

INSERT INTO channels_v3 (id, type, name, enabled, config, session_id, created_at, updated_at)
SELECT id, type, name, enabled, config, session_id, created_at, updated_at FROM channels;

DROP TABLE channels;
ALTER TABLE channels_v3 RENAME TO channels;

CREATE UNIQUE INDEX IF NOT EXISTS idx_channels_desktop_session
  ON channels(session_id) WHERE type = 'desktop';
