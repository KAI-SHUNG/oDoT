-- 0004_web_push_identity.sql: Unique partial index on Web Push subscription identity hash
-- so concurrent/repeated registrations for the same browser endpoint resolve to one channel
-- without scanning and decrypting all channels.
-- `SqliteStore::migrate()` adds the `subscription_key` column conditionally and backfills
-- existing `web_push` rows before executing this index statement.

CREATE UNIQUE INDEX IF NOT EXISTS idx_channels_web_push_sub_key
  ON channels(subscription_key) WHERE type = 'web_push' AND subscription_key IS NOT NULL;
