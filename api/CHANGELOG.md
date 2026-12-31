# API Changelog

## v1.0.0 (Draft)

- Initial `/api/v1` protocol definition (`protocol`).
- Added `web_push` notification channel (`ChannelType::WebPush`, `WebPushConfig`) and `GET /api/v1/channels/web-push/public-key` for iOS 16.4+ PWA / browser native notifications.
- Added backward-compatible `SseEvent::TestNotification` (`event: test_notification`) for synthetic channel test notifications targeting Home without fabricating a random `ItemId`, plus shared `NotificationPayload` / `DeepLinkRoute` (`protocol::routes`) and additive `target`/`actions`/`is_test` fields in Web Push JSON payloads.
- Added additive `is_snooze` boolean field (default `false`) on `Reminder` so clients can hide snoozed items from focus surfaces until their snooze time arrives, and broadcast `SseEvent::Changed` when `POST /api/v1/notifications/{id}/snooze` updates an item.
- Added additive optional `device_id` field on `WebPushConfig` and `DesktopConfig` for stable cross-rotation / cross-relogin device identity deduplication, plus channel expiration detection (offline desktop test reports `502` without disabling valid sessions; expired desktop sessions, invalid Bark device keys, and HTTP 410 webhooks auto-disable).
- `openapi.json` will be generated and kept in sync by `odot-server openapi`.
