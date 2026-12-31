-- 0005_channel_dedup.sql: Generalized unique partial index across all channel types
-- (bark, web_push, webhook, desktop) on `(type, subscription_key)` so repeated or concurrent
-- registrations for the same destination/device resolve idempotently to one channel without
-- exposing secrets in indexes or logs.
-- Supersedes the narrower `web_push`-only index from migration 0004 to avoid maintaining two
-- overlapping unique B-trees on `web_push` rows.
-- Pre-0005 rows with `subscription_key IS NULL` are backfilled and deduplicated on startup
-- by `ChannelService::reconcile_channel_identities()`.

DROP INDEX IF EXISTS idx_channels_web_push_sub_key;

CREATE UNIQUE INDEX IF NOT EXISTS idx_channels_type_dedup_key
  ON channels(type, subscription_key) WHERE subscription_key IS NOT NULL;
