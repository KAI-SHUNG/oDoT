# API Changelog

## v1.0.0 (Draft)

- Initial `/api/v1` protocol definition (`protocol`).
- Added `web_push` notification channel (`ChannelType::WebPush`, `WebPushConfig`) and `GET /api/v1/channels/web-push/public-key` for iOS 16.4+ PWA / browser native notifications.
- `openapi.json` will be generated and kept in sync by `odot-server openapi`.
