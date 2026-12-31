use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use protocol::*;
use server::{
    AppState, build_app,
    clock::MockClock,
    config::Config,
    security::{SecretBox, VapidKeyPair, hash_password},
    store::SqliteStore,
};
use std::sync::Arc;
use tower::ServiceExt;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

struct TestEnv {
    app: axum::Router,
    state: AppState,
    clock: Arc<MockClock>,
    password: String,
}

async fn setup_test_env() -> TestEnv {
    let password = "test-secret-password".to_string();
    let mut cfg = Config::default();
    cfg.auth.password_hash = hash_password(&password).unwrap();

    let store = SqliteStore::connect_memory().await.unwrap();
    store.migrate().await.unwrap();

    let start_ts: Timestamp = "2026-12-12T10:00:00+08:00".parse().unwrap();
    let clock = Arc::new(MockClock::new(start_ts));
    let state = AppState::new(
        cfg,
        store,
        clock.clone(),
        SecretBox::generate(),
        VapidKeyPair::generate(),
    );
    let app = build_app(state.clone());

    TestEnv {
        app,
        state,
        clock,
        password,
    }
}

async fn json_req(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = if let Some(b) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&b).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };

    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let val = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            serde_json::Value::String(String::from_utf8_lossy(&bytes).to_string())
        })
    };
    (status, val)
}

async fn login_token(env: &TestEnv) -> String {
    let (status, val) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        &[],
        Some(serde_json::json!({
            "password": env.password,
            "device": { "name": "test-cli", "kind": "cli" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let resp: LoginResponse = serde_json::from_value(val).unwrap();
    assert!(resp.token.starts_with("dtd_s_"));
    resp.token
}

#[tokio::test]
async fn system_and_auth_flow() {
    let env = setup_test_env().await;

    let (status, val) = json_req(&env.app, Method::GET, "/api/v1/meta", None, &[], None).await;
    assert_eq!(status, StatusCode::OK);
    let meta: MetaResponse = serde_json::from_value(val).unwrap();
    assert_eq!(meta.name, "oDoT");
    assert_eq!(meta.api_version.0, 1);

    // Wrong password -> 401
    let (status, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        &[],
        Some(serde_json::json!({
            "password": "wrong",
            "device": { "name": "bad", "kind": "cli" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Valid login + session + logout
    let token = login_token(&env).await;
    let (status, _) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/auth/session",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/auth/logout",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Revoked token -> 401
    let (status, _) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/auth/session",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn items_crud_idempotency_optimistic_lock_and_sync() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // Create inbox todo with idempotency key
    let body = serde_json::json!({ "title": "买牛奶" });
    let (s1, v1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[("idempotency-key", "key-001")],
        Some(body.clone()),
    )
    .await;
    assert_eq!(s1, StatusCode::CREATED);
    let item1: Item = serde_json::from_value(v1).unwrap();
    assert_eq!(item1.title, "买牛奶");
    assert!(item1.schedule.is_none());

    // Replay same idempotency key returns identical item
    let (s2, v2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[("idempotency-key", "key-001")],
        Some(body),
    )
    .await;
    assert_eq!(s2, StatusCode::CREATED);
    let item1_replay: Item = serde_json::from_value(v2).unwrap();
    assert_eq!(item1_replay.id, item1.id);

    // Quick create event with time range
    let (sq, vq) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items/quick",
        Some(&token),
        &[],
        Some(serde_json::json!({ "text": "明天 14:00-15:00 牙医 #生活 @提前15分钟" })),
    )
    .await;
    assert_eq!(sq, StatusCode::CREATED);
    let quick: QuickCreateResponse = serde_json::from_value(vq).unwrap();
    assert_eq!(quick.item.kind, ItemKind::Event);
    assert_eq!(quick.item.title, "牙医");
    assert_eq!(quick.item.tags, vec!["生活"]);
    assert_eq!(quick.item.reminders.len(), 1);

    // Optimistic lock mismatch -> 412 with current item
    let (s412, v412) = json_req(
        &env.app,
        Method::PATCH,
        &format!("/api/v1/items/{}", item1.id),
        Some(&token),
        &[("if-match", "\"99\"")],
        Some(serde_json::json!({ "title": "冲突更新" })),
    )
    .await;
    assert_eq!(s412, StatusCode::PRECONDITION_FAILED);
    assert_eq!(v412["current"]["id"], item1.id.to_string());

    // Complete item & verify incremental sync
    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/complete", item1.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sc, StatusCode::OK);
    let done_item: Item = serde_json::from_value(vc).unwrap();
    assert_eq!(done_item.status, ItemStatus::Done);

    let (ss, vs) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/sync?since=0",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(ss, StatusCode::OK);
    let sync: SyncResponse = serde_json::from_value(vs).unwrap();
    assert_eq!(sync.changes.len(), 2);
    assert!(sync.next_rev >= 3);
}

#[tokio::test]
async fn scheduler_fires_reminder_and_delivers_to_bark() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // Mock Bark server
    let bark_mock = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/push"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 200,
            "message": "success"
        })))
        .expect(1)
        .mount(&bark_mock)
        .await;

    // Register Bark channel
    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "bark",
            "name": "Test iPhone",
            "enabled": true,
            "config": {
                "server": bark_mock.uri(),
                "device_key": "secret-bark-device-key-9999",
                "level": "time_sensitive"
            }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);
    // Secret must be redacted in response
    let ch: Channel = serde_json::from_value(vc).unwrap();
    match ch.config {
        ChannelConfig::Bark(b) => assert!(b.device_key.contains('…')),
        _ => panic!("expected bark config"),
    }

    // Create item with reminder firing in 10 minutes (10:10)
    let (si, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "event",
            "title": "喝水",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T10:10:00+08:00",
                "tz": "Asia/Shanghai"
            },
            "reminders": [{ "trigger": { "type": "before", "minutes": 0 } }]
        })),
    )
    .await;
    assert_eq!(si, StatusCode::CREATED);

    // Advance clock by 11 minutes and tick scheduler once
    env.clock.advance_secs(11 * 60);
    let claimed = env.state.scheduler.tick_once().await;
    assert_eq!(claimed, 1);

    // Verify notification recorded and delivered
    let (sn, vn) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/notifications",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sn, StatusCode::OK);
    let notifs: Vec<Notification> = serde_json::from_value(vn).unwrap();
    assert_eq!(notifs.len(), 1);
    assert_eq!(notifs[0].title, "喝水");
    assert_eq!(notifs[0].deliveries[0].state, DeliveryState::Sent);
}

#[tokio::test]
async fn fts_search_atomic_batch_and_restore_reminders() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // Create two items: one with long Chinese/English title (FTS5 trigram) and one with reminder
    let (s1, v1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "季度复盘会议纪要",
            "notes": "Quarterly review notes",
            "tags": ["工作"],
            "schedule": { "type": "date", "date": "2026-12-12" }
        })),
    )
    .await;
    assert_eq!(s1, StatusCode::CREATED);
    let item1: Item = serde_json::from_value(v1).unwrap();

    let (s2, v2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "event",
            "title": "喝水",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T12:00:00+08:00",
                "tz": "Asia/Shanghai"
            },
            "reminders": [{ "trigger": { "type": "before", "minutes": 0 } }]
        })),
    )
    .await;
    assert_eq!(s2, StatusCode::CREATED);
    let item2: Item = serde_json::from_value(v2).unwrap();
    assert_eq!(item2.reminders[0].state, ReminderState::Pending);

    // 1. FTS5 search (>= 3 chars)
    let (sf1, vf1) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/items?view=all&q=Quarterly",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sf1, StatusCode::OK);
    let list1: ListItemsResponse = serde_json::from_value(vf1).unwrap();
    assert_eq!(list1.items.len(), 1);
    assert_eq!(list1.items[0].id, item1.id);

    // 2. Short-query fallback (< 3 chars)
    let (sf2, vf2) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/items?view=all&q=%E5%96%9D%E6%B0%B4",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sf2, StatusCode::OK);
    let list2: ListItemsResponse = serde_json::from_value(vf2).unwrap();
    assert_eq!(list2.items.len(), 1);
    assert_eq!(list2.items[0].id, item2.id);

    // 3. Atomic batch: if second op fails (unknown id), first op MUST roll back
    let missing_id = ItemId::new();
    let (sb, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items/batch",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "ops": [
                { "op": "complete", "id": item1.id },
                { "op": "complete", "id": missing_id }
            ]
        })),
    )
    .await;
    assert_eq!(sb, StatusCode::NOT_FOUND);
    let (_, check_v1) = json_req(
        &env.app,
        Method::GET,
        &format!("/api/v1/items/{}", item1.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    let item1_after: Item = serde_json::from_value(check_v1).unwrap();
    assert_eq!(item1_after.status, ItemStatus::Open);

    // 4. Delete cancels reminder, restore reactivates future reminder
    let (sd, _) = json_req(
        &env.app,
        Method::DELETE,
        &format!("/api/v1/items/{}", item2.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sd, StatusCode::NO_CONTENT);

    let (sr, vr) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/restore", item2.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sr, StatusCode::OK);
    let restored: Item = serde_json::from_value(vr).unwrap();
    assert!(restored.deleted_at.is_none());
    assert_eq!(restored.reminders[0].state, ReminderState::Pending);
}

#[tokio::test]
async fn session_rename_and_channel_list_redaction() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    let (ss, vs) = json_req(&env.app, Method::GET, "/api/v1/sessions", Some(&token), &[], None).await;
    assert_eq!(ss, StatusCode::OK);
    let sessions: Vec<SessionInfo> = serde_json::from_value(vs).unwrap();
    assert_eq!(sessions.len(), 1);

    let (sr, vr) = json_req(
        &env.app,
        Method::PATCH,
        &format!("/api/v1/sessions/{}", sessions[0].id),
        Some(&token),
        &[],
        Some(serde_json::json!({ "name": "My Workstation" })),
    )
    .await;
    assert_eq!(sr, StatusCode::OK);
    let renamed: SessionInfo = serde_json::from_value(vr).unwrap();
    assert_eq!(renamed.name, "My Workstation");
    assert!(renamed.current);

    let (sc, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "bark",
            "name": "iPhone",
            "enabled": true,
            "config": {
                "server": "https://api.day.app",
                "device_key": "super-secret-bark-key-123456",
                "level": "time_sensitive"
            }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);

    let (sl, vl) = json_req(&env.app, Method::GET, "/api/v1/channels", Some(&token), &[], None).await;
    assert_eq!(sl, StatusCode::OK);
    let channels: Vec<Channel> = serde_json::from_value(vl).unwrap();
    assert_eq!(channels.len(), 1);
    match &channels[0].config {
        ChannelConfig::Bark(b) => {
            assert!(b.device_key.contains('…'));
            assert!(!b.device_key.contains("super-secret"));
        }
        _ => panic!("expected bark"),
    }
}

#[tokio::test]
async fn api_token_is_read_only_for_channels() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // Create a channel with normal session
    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "bark",
            "name": "iPhone",
            "enabled": true,
            "config": {
                "server": "https://api.day.app",
                "device_key": "secret-device-key-1234",
                "level": "active"
            }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);
    let ch: Channel = serde_json::from_value(vc).unwrap();

    // Create an API token
    let (st, vt) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/tokens",
        Some(&token),
        &[],
        Some(serde_json::json!({ "name": "Script Token" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let api_token = vt["token"].as_str().unwrap().to_string();

    // GET /channels is allowed
    let (sg, _) = json_req(&env.app, Method::GET, "/api/v1/channels", Some(&api_token), &[], None).await;
    assert_eq!(sg, StatusCode::OK);

    // POST / PATCH / DELETE / test are forbidden for API tokens
    let (sp, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&api_token),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "PC",
            "enabled": true,
            "config": {}
        })),
    )
    .await;
    assert_eq!(sp, StatusCode::FORBIDDEN);

    let (su, _) = json_req(
        &env.app,
        Method::PATCH,
        &format!("/api/v1/channels/{}", ch.id),
        Some(&api_token),
        &[],
        Some(serde_json::json!({ "name": "Hacked" })),
    )
    .await;
    assert_eq!(su, StatusCode::FORBIDDEN);

    let (sd, _) = json_req(
        &env.app,
        Method::DELETE,
        &format!("/api/v1/channels/{}", ch.id),
        Some(&api_token),
        &[],
        None,
    )
    .await;
    assert_eq!(sd, StatusCode::FORBIDDEN);

    let (stest, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/channels/{}/test", ch.id),
        Some(&api_token),
        &[],
        None,
    )
    .await;
    assert_eq!(stest, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn desktop_notification_wakes_on_reconnect_and_retries_until_acked() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // Fetch current session id
    let (_, vs) = json_req(&env.app, Method::GET, "/api/v1/sessions", Some(&token), &[], None).await;
    let sessions: Vec<SessionInfo> = serde_json::from_value(vs).unwrap();
    let sid = sessions[0].id;

    // Register Desktop channel bound to current session
    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "WORK-PC",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);
    let ch: Channel = serde_json::from_value(vc).unwrap();

    // Create item with reminder at 10:10
    let (si, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "桌面提醒测试",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T10:10:00+08:00",
                "tz": "Asia/Shanghai"
            },
            "reminders": [{ "trigger": { "type": "before", "minutes": 0 } }]
        })),
    )
    .await;
    assert_eq!(si, StatusCode::CREATED);

    // Fire while desktop is OFFLINE -> delivery stays Queued with attempts=0
    env.clock.advance_secs(11 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 1);

    let (_, vn0) = json_req(&env.app, Method::GET, "/api/v1/notifications", Some(&token), &[], None).await;
    let notifs0: Vec<Notification> = serde_json::from_value(vn0).unwrap();
    assert_eq!(notifs0.len(), 1);
    assert_eq!(notifs0[0].deliveries[0].state, DeliveryState::Queued);
    assert_eq!(notifs0[0].deliveries[0].attempts, 0);

    // Desktop reconnects -> wakes queued deliveries immediately without waiting 60s
    let mut rx = env.state.hub.subscribe();
    env.state.hub.mark_connected(sid);
    env.state.reminders.on_session_connected(sid).await;
    env.state.scheduler.tick_once().await;

    // SSE notification event must have been published to this session
    let ev = rx.try_recv().expect("expected SSE notification on reconnect");
    assert_eq!(ev.target_session, Some(sid));
    let notif_id = match ev.event {
        SseEvent::Notification { id, .. } => id,
        other => panic!("expected Notification SSE event, got {other:?}"),
    };

    // Un-acked push stays Queued (attempts=1) pending ack timeout
    let (_, vn1) = json_req(&env.app, Method::GET, "/api/v1/notifications", Some(&token), &[], None).await;
    let notifs1: Vec<Notification> = serde_json::from_value(vn1).unwrap();
    assert_eq!(notifs1[0].deliveries[0].state, DeliveryState::Queued);
    assert_eq!(notifs1[0].deliveries[0].attempts, 1);

    // Client acknowledges notification -> transitions to Acked
    let (sa, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/notifications/{notif_id}/ack"),
        Some(&token),
        &[],
        Some(serde_json::json!({ "channel_id": ch.id, "action": "shown" })),
    )
    .await;
    assert_eq!(sa, StatusCode::NO_CONTENT);

    let (_, vn2) = json_req(&env.app, Method::GET, "/api/v1/notifications", Some(&token), &[], None).await;
    let notifs2: Vec<Notification> = serde_json::from_value(vn2).unwrap();
    assert_eq!(notifs2[0].deliveries[0].state, DeliveryState::Acked);
}

#[tokio::test]
async fn unfinished_todo_repeats_hourly_and_stops_when_completed() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // Create a Todo with default reminders (on-time at 10:10)
    let (si, vi) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "未完成每小时提醒",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T10:10:00+08:00",
                "tz": "Asia/Shanghai"
            }
        })),
    )
    .await;
    assert_eq!(si, StatusCode::CREATED);
    let todo: Item = serde_json::from_value(vi).unwrap();
    assert_eq!(todo.reminders.len(), 1);
    assert_eq!(todo.reminders[0].trigger, Trigger::Before { minutes: 0 });

    // Fire initial on-time reminder at 10:11 -> schedules a 1-hour follow-up
    env.clock.advance_secs(11 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 1);

    // 30 minutes later: not due yet
    env.clock.advance_secs(30 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 0);

    // Another 31 minutes later (61 min after first fire): follow-up fires!
    env.clock.advance_secs(31 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 1);

    // Complete the todo -> cancels the newly scheduled hourly follow-up
    let (sc, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/complete", todo.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sc, StatusCode::OK);

    // Advance 2 hours: no more reminders fire
    env.clock.advance_secs(120 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 0);
}

#[tokio::test]
async fn completed_or_deleted_item_expires_queued_desktop_deliveries() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    let (_, vs) =
        json_req(&env.app, Method::GET, "/api/v1/sessions", Some(&token), &[], None).await;
    let sessions: Vec<SessionInfo> = serde_json::from_value(vs).unwrap();
    let sid = sessions[0].id;

    let (sc, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "WORK-PC",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);

    let (s1, v1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "已完成不应再弹窗",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T10:10:00+08:00",
                "tz": "Asia/Shanghai"
            },
            "reminders": [{ "trigger": { "type": "before", "minutes": 0 } }]
        })),
    )
    .await;
    assert_eq!(s1, StatusCode::CREATED);
    let item1: Item = serde_json::from_value(v1).unwrap();

    let (s2, v2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "已删除不应再弹窗",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T10:10:00+08:00",
                "tz": "Asia/Shanghai"
            },
            "reminders": [{ "trigger": { "type": "before", "minutes": 0 } }]
        })),
    )
    .await;
    assert_eq!(s2, StatusCode::CREATED);
    let item2: Item = serde_json::from_value(v2).unwrap();

    // Fire while desktop is offline -> deliveries queued
    env.clock.advance_secs(11 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 2);

    // Complete item1 and delete item2 while desktop is still offline
    let (sc1, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/complete", item1.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sc1, StatusCode::OK);

    let (sd2, _) = json_req(
        &env.app,
        Method::DELETE,
        &format!("/api/v1/items/{}", item2.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sd2, StatusCode::NO_CONTENT);

    // Desktop comes online: must receive NO notification events
    let mut rx = env.state.hub.subscribe();
    env.state.hub.mark_connected(sid);
    env.state.reminders.on_session_connected(sid).await;
    env.state.scheduler.tick_once().await;

    while let Ok(ev) = rx.try_recv() {
        assert!(
            !matches!(ev.event, SseEvent::Notification { .. }),
            "completed/deleted items must never push desktop notifications"
        );
    }

    let (_, vn) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/notifications",
        Some(&token),
        &[],
        None,
    )
    .await;
    let notifs: Vec<Notification> = serde_json::from_value(vn).unwrap();
    assert_eq!(notifs.len(), 2);
    for n in notifs {
        assert_eq!(n.deliveries[0].state, DeliveryState::Expired);
    }
}

#[tokio::test]
async fn offline_backlog_for_same_item_reminds_only_once_on_boot() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    let (_, vs) =
        json_req(&env.app, Method::GET, "/api/v1/sessions", Some(&token), &[], None).await;
    let sessions: Vec<SessionInfo> = serde_json::from_value(vs).unwrap();
    let sid = sessions[0].id;

    let (sc, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "WORK-PC",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);

    let (si, vi) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "长时间忽略的待办",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T10:10:00+08:00",
                "tz": "Asia/Shanghai"
            }
        })),
    )
    .await;
    assert_eq!(si, StatusCode::CREATED);
    let item: Item = serde_json::from_value(vi).unwrap();

    // Desktop stays offline for 4 hourly reminders (10:11, 11:12, 12:13, 13:14)
    env.clock.advance_secs(11 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 1);
    for _ in 0..3 {
        env.clock.advance_secs(61 * 60);
        assert_eq!(env.state.scheduler.tick_once().await, 1);
    }

    // Older queued deliveries for the same item must be expired; only latest 1 stays queued
    let (_, vn_before) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/notifications",
        Some(&token),
        &[],
        None,
    )
    .await;
    let notifs_before: Vec<Notification> = serde_json::from_value(vn_before).unwrap();
    assert_eq!(notifs_before.len(), 4);
    assert_eq!(notifs_before[0].deliveries[0].state, DeliveryState::Queued);
    for older in &notifs_before[1..] {
        assert_eq!(older.deliveries[0].state, DeliveryState::Expired);
    }
    let latest_notif_id = notifs_before[0].id;

    // Desktop boots and reconnects -> must receive ONLY 1 notification (the latest one)
    let mut rx = env.state.hub.subscribe();
    env.state.hub.mark_connected(sid);
    env.state.reminders.on_session_connected(sid).await;
    env.state.scheduler.tick_once().await;

    let mut received = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let SseEvent::Notification { id, item_id, .. } = ev.event {
            received.push((id, item_id));
        }
    }
    assert_eq!(received, vec![(latest_notif_id, item.id)]);
}

#[tokio::test]
async fn desktop_delivery_exceeding_offline_ttl_expires_even_when_client_online() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    let (_, vs) =
        json_req(&env.app, Method::GET, "/api/v1/sessions", Some(&token), &[], None).await;
    let sessions: Vec<SessionInfo> = serde_json::from_value(vs).unwrap();
    let sid = sessions[0].id;

    let (sc, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "WORK-PC",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);

    // Event (no hourly follow-up) fires at 10:10 while desktop is offline
    let (si, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "event",
            "title": "昨天的会议",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T10:10:00+08:00",
                "tz": "Asia/Shanghai"
            },
            "reminders": [{ "trigger": { "type": "before", "minutes": 0 } }]
        })),
    )
    .await;
    assert_eq!(si, StatusCode::CREATED);

    env.clock.advance_secs(11 * 60);
    assert_eq!(env.state.scheduler.tick_once().await, 1);

    // Jump 13 hours ahead (> default 12h desktop_offline_ttl_hours) and reconnect
    env.clock.advance_secs(13 * 3600);
    let mut rx = env.state.hub.subscribe();
    env.state.hub.mark_connected(sid);
    env.state.reminders.on_session_connected(sid).await;
    env.state.scheduler.tick_once().await;

    while let Ok(ev) = rx.try_recv() {
        assert!(
            !matches!(ev.event, SseEvent::Notification { .. }),
            "expired desktop delivery past offline TTL must not be pushed"
        );
    }

    let (_, vn) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/notifications",
        Some(&token),
        &[],
        None,
    )
    .await;
    let notifs: Vec<Notification> = serde_json::from_value(vn).unwrap();
    assert_eq!(notifs.len(), 1);
    assert_eq!(notifs[0].deliveries[0].state, DeliveryState::Expired);
}

#[tokio::test]
async fn web_push_channel_lifecycle_delivery_and_410_auto_disable() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // 1. Fetch VAPID public key
    let (sk, vk) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/channels/web-push/public-key",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sk, StatusCode::OK);
    let key_resp: WebPushPublicKeyResponse = serde_json::from_value(vk).unwrap();
    assert!(!key_resp.public_key.is_empty());

    // 2. Start a mock Web Push endpoint (simulating web.push.apple.com)
    let mock_server = MockServer::start().await;
    let endpoint = format!("{}/push/sub-1", mock_server.uri());
    // Valid uncompressed P-256 public key (from RFC 8291 Appendix A) + 16-byte auth secret
    let p256dh = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    let auth = "BTBZMqHH6r4Tts7J_aSIgg";

    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "web_push",
            "name": "我的 iPhone",
            "enabled": true,
            "config": {
                "endpoint": endpoint,
                "p256dh": p256dh,
                "auth": auth
            }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);
    let ch: Channel = serde_json::from_value(vc).unwrap();
    match &ch.config {
        ChannelConfig::WebPush(wp) => {
            assert_eq!(wp.endpoint, endpoint);
            assert!(wp.p256dh.contains('…'));
            assert!(wp.auth.contains('…'));
        }
        _ => panic!("expected web_push"),
    }

    // 3. Re-submitting same endpoint updates existing channel idempotently
    let (sc2, vc2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "type": "web_push",
            "name": "iPhone 16 Pro",
            "enabled": true,
            "config": {
                "endpoint": endpoint,
                "p256dh": p256dh,
                "auth": auth
            }
        })),
    )
    .await;
    assert_eq!(sc2, StatusCode::CREATED);
    let ch2: Channel = serde_json::from_value(vc2).unwrap();
    assert_eq!(ch2.id, ch.id);
    assert_eq!(ch2.name, "iPhone 16 Pro");

    // 4. Test notification sends RFC 8291 aes128gcm + RFC 8292 vapid headers
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/push/sub-1"))
        .and(matchers::header("content-encoding", "aes128gcm"))
        .and(matchers::header_exists("ttl"))
        .and(matchers::header_exists("urgency"))
        .and(matchers::header_exists("authorization"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&mock_server)
        .await;

    let (st, vt) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/channels/{}/test", ch.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "test response: {vt}");
    assert_eq!(vt["ok"], true);

    // 5. HTTP 410 Gone auto-disables expired subscription channel
    mock_server.reset().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/push/sub-1"))
        .respond_with(ResponseTemplate::new(410))
        .expect(1)
        .mount(&mock_server)
        .await;

    let (st_gone, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/channels/{}/test", ch.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(st_gone, StatusCode::BAD_GATEWAY);

    let (sl, vl) = json_req(&env.app, Method::GET, "/api/v1/channels", Some(&token), &[], None).await;
    assert_eq!(sl, StatusCode::OK);
    let list: Vec<Channel> = serde_json::from_value(vl).unwrap();
    assert_eq!(list.len(), 1);
    assert!(!list[0].enabled, "expired 410 web_push channel must be auto-disabled");
}

#[tokio::test]
async fn legacy_channels_table_migrates_to_support_web_push_without_losing_deliveries() {
    let store = SqliteStore::connect_memory().await.unwrap();
    // Simulate a legacy v1 database whose channels table only allows bark/desktop/webhook
    sqlx::raw_sql(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY);
         CREATE TABLE channels (
           id TEXT PRIMARY KEY,
           type TEXT NOT NULL CHECK (type IN ('bark','desktop','webhook')),
           name TEXT NOT NULL,
           enabled INTEGER NOT NULL DEFAULT 1,
           config TEXT NOT NULL,
           session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL,
           created_at INTEGER NOT NULL,
           updated_at INTEGER NOT NULL
         );
         CREATE TABLE notifications (
           id TEXT PRIMARY KEY,
           item_id TEXT,
           reminder_id TEXT UNIQUE,
           title TEXT NOT NULL,
           body TEXT NOT NULL,
           level TEXT NOT NULL,
           fire_at INTEGER NOT NULL,
           created_at INTEGER NOT NULL
         );
         CREATE TABLE deliveries (
           id TEXT PRIMARY KEY,
           notification_id TEXT NOT NULL REFERENCES notifications(id) ON DELETE CASCADE,
           channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
           state TEXT NOT NULL,
           attempts INTEGER NOT NULL DEFAULT 0,
           next_attempt_at INTEGER,
           last_error TEXT,
           updated_at INTEGER NOT NULL
         );
         INSERT INTO channels VALUES ('ch-old', 'bark', 'Old iPhone', 1, '{}', NULL, 1000, 1000);
         INSERT INTO notifications VALUES ('n-1', NULL, 'r-1', 'T', 'B', 'active', 1000, 1000);
         INSERT INTO deliveries VALUES ('d-1', 'n-1', 'ch-old', 'sent', 1, NULL, NULL, 1000);",
    )
    .execute(&store.pool)
    .await
    .unwrap();

    // Run migrate() -> must upgrade channels CHECK constraint while keeping existing rows
    store.migrate().await.unwrap();

    let deliv_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM deliveries WHERE id = 'd-1'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(deliv_count, 1, "existing deliveries row must survive migration");

    // Inserting a web_push channel must now succeed
    sqlx::query(
        "INSERT INTO channels(id, type, name, enabled, config, session_id, created_at, updated_at) \
         VALUES ('ch-wp', 'web_push', 'New iPhone', 1, '{}', NULL, 2000, 2000)",
    )
    .execute(&store.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn patch_status_open_restores_future_reminders_and_completed_deleted_restore_stays_inactive() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    // Create item with a future reminder at 12:00 (clock starts at 10:00)
    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "交周报",
            "schedule": {
                "type": "datetime",
                "at": "2026-12-12T12:00:00+08:00",
                "tz": "Asia/Shanghai"
            },
            "reminders": [{ "trigger": { "type": "before", "minutes": 0 } }]
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);
    let item: Item = serde_json::from_value(vc).unwrap();
    assert_eq!(item.reminders[0].state, ReminderState::Pending);

    // Complete -> reminder becomes Cancelled
    let (sd, vd) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/complete", item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sd, StatusCode::OK);
    let done_item: Item = serde_json::from_value(vd).unwrap();
    assert_eq!(done_item.reminders[0].state, ReminderState::Cancelled);

    // Reopen via PATCH status = "open" -> future reminder must be restored to Pending
    let (sp, vp) = json_req(
        &env.app,
        Method::PATCH,
        &format!("/api/v1/items/{}", item.id),
        Some(&token),
        &[],
        Some(serde_json::json!({ "status": "open" })),
    )
    .await;
    assert_eq!(sp, StatusCode::OK);
    let patched_open: Item = serde_json::from_value(vp).unwrap();
    assert_eq!(patched_open.status, ItemStatus::Open);
    assert_eq!(
        patched_open.reminders[0].state,
        ReminderState::Pending,
        "PATCH status=open must reactivate future cancelled reminders just like /reopen"
    );

    // Complete -> soft delete -> restore: item is still Done, so reminder must stay Cancelled
    let (sd2, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/complete", item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sd2, StatusCode::OK);
    let (sdel, _) = json_req(
        &env.app,
        Method::DELETE,
        &format!("/api/v1/items/{}", item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sdel, StatusCode::NO_CONTENT);
    let (sres, vres) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/restore", item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sres, StatusCode::OK);
    let restored: Item = serde_json::from_value(vres).unwrap();
    assert_eq!(restored.status, ItemStatus::Done);
    assert_eq!(
        restored.reminders[0].state,
        ReminderState::Cancelled,
        "restoring a completed item must not reactivate its reminders"
    );
}

#[tokio::test]
async fn batch_sequential_patches_preserve_earlier_fields_and_rollback_atomically() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;

    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "原标题",
            "notes": "原备注"
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);
    let item: Item = serde_json::from_value(vc).unwrap();

    // Two sequential PATCHes on the same item + complete + rename must compose cleanly in-tx
    let (sb, vb) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items/batch",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "ops": [
                { "op": "patch", "id": item.id, "patch": { "title": "新标题" } },
                { "op": "patch", "id": item.id, "patch": { "notes": "新备注" } },
                { "op": "complete", "id": item.id },
                { "op": "patch", "id": item.id, "patch": { "title": "完成后改名" } }
            ]
        })),
    )
    .await;
    assert_eq!(sb, StatusCode::OK, "batch response: {vb}");

    let (sg, vg) = json_req(
        &env.app,
        Method::GET,
        &format!("/api/v1/items/{}", item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sg, StatusCode::OK);
    let latest: Item = serde_json::from_value(vg).unwrap();
    assert_eq!(latest.title, "完成后改名");
    assert_eq!(latest.notes, "新备注");
    assert_eq!(latest.status, ItemStatus::Done);

    // Failed second op rolls back first op atomically
    let (sfail, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items/batch",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "ops": [
                { "op": "patch", "id": item.id, "patch": { "notes": "不应落库" } },
                { "op": "patch", "id": item.id, "patch": { "title": "   " } }
            ]
        })),
    )
    .await;
    assert_eq!(sfail, StatusCode::UNPROCESSABLE_ENTITY);

    let (_, vg2) = json_req(
        &env.app,
        Method::GET,
        &format!("/api/v1/items/{}", item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    let after_fail: Item = serde_json::from_value(vg2).unwrap();
    assert_eq!(after_fail.notes, "新备注");
}

#[tokio::test]
async fn conditional_delivery_writeback_cannot_overwrite_acked_state() {
    use server::store::traits::{DeliveryTransition, NotificationRepo};

    let store = SqliteStore::connect_memory().await.unwrap();
    store.migrate().await.unwrap();

    let now: Timestamp = "2026-12-12T10:00:00+08:00".parse().unwrap();
    let ch_id = ChannelId::new();
    let notif_id = NotificationId::new();
    sqlx::query(
        "INSERT INTO channels(id, type, name, enabled, config, session_id, created_at, updated_at) \
         VALUES (?, 'desktop', 'PC', 1, '{}', NULL, ?, ?)",
    )
        .bind(ch_id.to_string())
        .bind(now.as_millisecond())
        .bind(now.as_millisecond())
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO notifications VALUES (?, NULL, 'rem-1', 'T', 'B', 'active', ?, ?)")
        .bind(notif_id.to_string())
        .bind(now.as_millisecond())
        .bind(now.as_millisecond())
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO deliveries VALUES ('deliv-1', ?, ?, 'queued', 1, ?, NULL, ?)")
        .bind(notif_id.to_string())
        .bind(ch_id.to_string())
        .bind(now.as_millisecond())
        .bind(now.as_millisecond())
        .execute(&store.pool)
        .await
        .unwrap();

    // Client ACKs the notification concurrently before a stale retry writeback runs
    store
        .ack_notification(
            notif_id,
            &AckRequest {
                channel_id: ch_id,
                action: AckAction::Shown,
            },
            now,
        )
        .await
        .unwrap();

    // Stale conditional writeback must return false and preserve `acked`
    let applied = store
        .compare_and_update_delivery(
            "deliv-1",
            1,
            &DeliveryTransition {
                state: DeliveryState::Queued,
                attempts: 2,
                next_attempt_at: Some(now),
                last_error: None,
            },
            now,
        )
        .await
        .unwrap();
    assert!(!applied, "conditional writeback must not overwrite acked delivery");

    let state: String = sqlx::query_scalar("SELECT state FROM deliveries WHERE id = 'deliv-1'")
        .fetch_one(&store.pool)
        .await
        .unwrap();
    assert_eq!(state, "acked");
}

#[tokio::test]
async fn web_push_concurrent_registration_deduplicates_and_migration_0004_backfills_keys() {
    // Part 1: Concurrent/repeated POST /api/v1/channels for the same endpoint keeps 1 channel.
    let env = setup_test_env().await;
    let token = login_token(&env).await;
    let payload = serde_json::json!({
        "type": "web_push",
        "name": "My iPhone",
        "enabled": true,
        "config": {
            "endpoint": "https://web.push.apple.com/concurrent-sub-1",
            "p256dh": "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
            "auth": "BTBZMqHH6r4Tts7J_aSIgg"
        }
    });

    let (r1, r2, r3) = tokio::join!(
        json_req(
            &env.app,
            Method::POST,
            "/api/v1/channels",
            Some(&token),
            &[],
            Some(payload.clone()),
        ),
        json_req(
            &env.app,
            Method::POST,
            "/api/v1/channels",
            Some(&token),
            &[],
            Some(payload.clone()),
        ),
        json_req(
            &env.app,
            Method::POST,
            "/api/v1/channels",
            Some(&token),
            &[],
            Some(payload),
        ),
    );
    assert_eq!(r1.0, StatusCode::CREATED);
    assert_eq!(r2.0, StatusCode::CREATED);
    assert_eq!(r3.0, StatusCode::CREATED);
    assert_eq!(r1.1["id"], r2.1["id"]);
    assert_eq!(r2.1["id"], r3.1["id"]);

    let (ls, lv) = json_req(&env.app, Method::GET, "/api/v1/channels", Some(&token), &[], None).await;
    assert_eq!(ls, StatusCode::OK);
    let list: Vec<Channel> = serde_json::from_value(lv).unwrap();
    assert_eq!(list.len(), 1, "concurrent duplicate registrations must keep a single channel");

    // Part 2: Pre-0004 DB with duplicate web_push rows + deliveries migrates cleanly without
    // losing channel IDs or breaking foreign keys.
    let store = SqliteStore::connect_memory().await.unwrap();
    sqlx::raw_sql(include_str!("../migrations/0001_init.sql"))
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0002_fts.sql"))
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channels(id, type, name, enabled, config, session_id, created_at, updated_at) VALUES \
         ('ch-old-dup', 'web_push', 'Old iPhone', 1, '{\"endpoint\":\"https://web.push.apple.com/legacy-1\",\"p256dh\":\"x\",\"auth\":\"y\"}', NULL, 1000, 1000), \
         ('ch-newest',  'web_push', 'New iPhone', 1, '{\"endpoint\":\"https://web.push.apple.com/legacy-1\",\"p256dh\":\"x\",\"auth\":\"y\"}', NULL, 1500, 2000)",
    )
    .execute(&store.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO notifications VALUES ('n-leg', NULL, 'r-leg', 'T', 'B', 'active', 1000, 1000); \
         INSERT INTO deliveries VALUES ('d-leg', 'n-leg', 'ch-old-dup', 'sent', 1, NULL, NULL, 1000);",
    )
    .execute(&store.pool)
    .await
    .unwrap();

    store.migrate().await.unwrap();

    let (newest_enabled, newest_key): (i64, Option<String>) =
        sqlx::query_as("SELECT enabled, subscription_key FROM channels WHERE id = 'ch-newest'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
    assert_eq!(newest_enabled, 1);
    assert!(newest_key.is_some());

    let (old_enabled, old_key): (i64, Option<String>) =
        sqlx::query_as("SELECT enabled, subscription_key FROM channels WHERE id = 'ch-old-dup'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
    assert_eq!(old_enabled, 0, "older duplicate must be disabled without deleting FK target");
    assert!(old_key.is_none());

    let deliv_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM deliveries WHERE id = 'd-leg'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
    assert_eq!(deliv_count, 1, "existing delivery FK row must be preserved");
}

#[tokio::test]
async fn quick_create_assigns_default_slot_and_snooze_syncs_is_snooze_and_rev() {
    let env = setup_test_env().await;
    let token = login_token(&env).await;
    let mut sse_rx = env.state.hub.subscribe();

    // Clock starts at 2026-12-12T10:00:00+08:00 -> date-only "今天" resolves to 15:00.
    let (sq, vq) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items/quick",
        Some(&token),
        &[],
        Some(serde_json::json!({ "text": "今天 交周报" })),
    )
    .await;
    assert_eq!(sq, StatusCode::CREATED);
    let quick: QuickCreateResponse = serde_json::from_value(vq).unwrap();
    assert_eq!(
        quick.item.schedule,
        Some(Schedule::Datetime {
            at: "2026-12-12T15:00:00+08:00".parse().unwrap(),
            tz: Some(TzName::new("Asia/Shanghai").unwrap()),
        })
    );
    assert_eq!(quick.item.reminders.len(), 1);
    assert!(!quick.item.reminders[0].is_snooze);
    let rev_before_snooze = quick.item.rev;

    // Drain initial Changed event.
    let _ = sse_rx.try_recv();

    // Advance to 15:00 so reminder fires and creates a notification + non-snooze 1h followup.
    env.clock
        .set("2026-12-12T15:00:00+08:00".parse().unwrap());
    let created_notifs = env.state.reminders.claim_due_reminders(60, 10).await.unwrap();
    assert_eq!(created_notifs.len(), 1);

    // Fetch item right after auto-followup: followup reminder must NOT mark is_snooze = true.
    let (sg0, vg0) = json_req(
        &env.app,
        Method::GET,
        &format!("/api/v1/items/{}", quick.item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sg0, StatusCode::OK);
    let after_fire: Item = serde_json::from_value(vg0).unwrap();
    assert!(
        !is_item_snoozed(&after_fire, "2026-12-12T15:01:00+08:00".parse().unwrap()),
        "automatic hourly follow-up must not hide item as user snooze"
    );

    // Explicit user snooze -> creates is_snooze=true reminder, bumps item rev, broadcasts Changed.
    let (sn, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/notifications/{}/snooze", created_notifs[0]),
        Some(&token),
        &[],
        Some(serde_json::json!({ "minutes": 10 })),
    )
    .await;
    assert_eq!(sn, StatusCode::NO_CONTENT);

    let (sg1, vg1) = json_req(
        &env.app,
        Method::GET,
        &format!("/api/v1/items/{}", quick.item.id),
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(sg1, StatusCode::OK);
    let snoozed: Item = serde_json::from_value(vg1).unwrap();
    assert!(snoozed.rev > rev_before_snooze);
    assert!(is_item_snoozed(
        &snoozed,
        "2026-12-12T15:05:00+08:00".parse().unwrap()
    ));
    assert!(!is_item_snoozed(
        &snoozed,
        "2026-12-12T15:10:00+08:00".parse().unwrap()
    ));
    let broadcasted = sse_rx.try_recv().expect("snooze must publish SSE Changed");
    match broadcasted.event {
        SseEvent::Changed { rev, item_ids, .. } => {
            assert_eq!(rev, snoozed.rev);
            assert_eq!(item_ids, vec![quick.item.id]);
        }
        other => panic!("expected Changed event, got {other:?}"),
    }

    // Self-anchor move is rejected cleanly with 400.
    let (sm, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/items/{}/move", quick.item.id),
        Some(&token),
        &[],
        Some(serde_json::json!({ "before_id": quick.item.id })),
    )
    .await;
    assert_eq!(sm, StatusCode::BAD_REQUEST);

    // Direct POST /api/v1/items and PATCH /api/v1/items/{id} with date-only Todo also normalize
    // to the earliest unreached default slot (clock is at 15:00 -> 20:00 for today, 09:00 for tomorrow).
    let (sc, vc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/items",
        Some(&token),
        &[],
        Some(serde_json::json!({
            "kind": "todo",
            "title": "直调接口建待办",
            "schedule": { "type": "date", "date": "2026-12-12" }
        })),
    )
    .await;
    assert_eq!(sc, StatusCode::CREATED);
    let direct_created: Item = serde_json::from_value(vc).unwrap();
    assert_eq!(
        direct_created.schedule,
        Some(Schedule::Datetime {
            at: "2026-12-12T20:00:00+08:00".parse().unwrap(),
            tz: Some(TzName::new("Asia/Shanghai").unwrap()),
        })
    );

    let (sp, vp) = json_req(
        &env.app,
        Method::PATCH,
        &format!("/api/v1/items/{}", direct_created.id),
        Some(&token),
        &[],
        Some(serde_json::json!({
            "schedule": { "type": "date", "date": "2026-12-13" }
        })),
    )
    .await;
    assert_eq!(sp, StatusCode::OK);
    let direct_patched: Item = serde_json::from_value(vp).unwrap();
    assert_eq!(
        direct_patched.schedule,
        Some(Schedule::Datetime {
            at: "2026-12-13T09:00:00+08:00".parse().unwrap(),
            tz: Some(TzName::new("Asia/Shanghai").unwrap()),
        })
    );
}

#[tokio::test]
async fn channel_dedup_covers_bark_webhook_desktop_relogin_patch_and_reconcile() {
    let env = setup_test_env().await;
    let token1 = login_token(&env).await;

    // 1. Concurrent & normalized duplicate Bark creations collapse into one channel.
    let bark_a = serde_json::json!({
        "type": "bark",
        "name": "我的 iPhone",
        "enabled": true,
        "config": {
            "server": "HTTPS://API.DAY.APP/",
            "device_key": "/BarkKeyXYZ/",
            "level": "time_sensitive"
        }
    });
    let bark_b = serde_json::json!({
        "type": "bark",
        "name": "主力 iPhone",
        "enabled": true,
        "config": {
            "server": "https://api.day.app",
            "device_key": "BarkKeyXYZ",
            "level": "active"
        }
    });
    let (r1, r2) = tokio::join!(
        json_req(
            &env.app,
            Method::POST,
            "/api/v1/channels",
            Some(&token1),
            &[],
            Some(bark_a),
        ),
        json_req(
            &env.app,
            Method::POST,
            "/api/v1/channels",
            Some(&token1),
            &[],
            Some(bark_b),
        ),
    );
    assert_eq!(r1.0, StatusCode::CREATED);
    assert_eq!(r2.0, StatusCode::CREATED);
    assert_eq!(r1.1["id"], r2.1["id"]);

    // Adding a DIFFERENT Bark key creates a second distinct channel, and patching it to collide
    // with the first Bark key returns 400 cleanly.
    let (s_other, v_other) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token1),
        &[],
        Some(serde_json::json!({
            "type": "bark",
            "name": "备用 iPad",
            "enabled": true,
            "config": {
                "server": "https://api.day.app",
                "device_key": "SecondBarkKey",
                "level": "active"
            }
        })),
    )
    .await;
    assert_eq!(s_other, StatusCode::CREATED);
    let other_id = v_other["id"].as_str().unwrap();
    assert_ne!(other_id, r1.1["id"].as_str().unwrap());

    let (s_conflict, _) = json_req(
        &env.app,
        Method::PATCH,
        &format!("/api/v1/channels/{other_id}"),
        Some(&token1),
        &[],
        Some(serde_json::json!({
            "config": {
                "server": "https://api.day.app",
                "device_key": "BarkKeyXYZ",
                "level": "active"
            }
        })),
    )
    .await;
    assert_eq!(s_conflict, StatusCode::BAD_REQUEST);

    // 2. Repeated Webhook URL collapses into one channel.
    let (sw1, vw1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token1),
        &[],
        Some(serde_json::json!({
            "type": "webhook",
            "name": "Hook 1",
            "enabled": true,
            "config": { "url": "https://Hooks.Example.org/odot/" }
        })),
    )
    .await;
    let (sw2, vw2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token1),
        &[],
        Some(serde_json::json!({
            "type": "webhook",
            "name": "Hook 2",
            "enabled": true,
            "config": { "url": "https://hooks.example.org/odot" }
        })),
    )
    .await;
    assert_eq!(sw1, StatusCode::CREATED);
    assert_eq!(sw2, StatusCode::CREATED);
    assert_eq!(vw1["id"], vw2["id"]);
    assert_eq!(vw2["name"], "Hook 2");

    // 3. Desktop logout + re-login from the same PC rebinds the existing channel (no ghost row).
    let (sd1, vd1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token1),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "OFFICE-PC",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sd1, StatusCode::CREATED);

    let (slg, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/auth/logout",
        Some(&token1),
        &[],
        None,
    )
    .await;
    assert_eq!(slg, StatusCode::NO_CONTENT);

    let token2 = login_token(&env).await;
    let (sd2, vd2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token2),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "OFFICE-PC",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sd2, StatusCode::CREATED);
    assert_eq!(vd1["id"], vd2["id"], "same desktop device re-login must rebind channel");
    assert_eq!(vd2["enabled"], true);

    // 4. Verify total channel count: 2 distinct Bark + 1 Webhook + 1 Desktop = 4.
    let (sl, vl) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/channels",
        Some(&token2),
        &[],
        None,
    )
    .await;
    assert_eq!(sl, StatusCode::OK);
    let list: Vec<Channel> = serde_json::from_value(vl).unwrap();
    assert_eq!(list.len(), 4);
}

#[tokio::test]
async fn channel_device_id_offline_test_and_expiration_detection() {
    let env = setup_test_env().await;
    let token_a = login_token(&env).await;
    let p256dh = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    let auth = "BTBZMqHH6r4Tts7J_aSIgg";

    // 1. WebPush: legacy registration without device_id -> upgraded in place -> endpoint rotates
    // under same device_id -> still 1 channel with updated endpoint.
    let (swp1, vwp1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_a),
        &[],
        Some(serde_json::json!({
            "type": "web_push",
            "name": "我的 iPhone",
            "enabled": true,
            "config": {
                "endpoint": "https://web.push.apple.com/legacy-ep-1",
                "p256dh": p256dh,
                "auth": auth
            }
        })),
    )
    .await;
    assert_eq!(swp1, StatusCode::CREATED);
    let wp_id = vwp1["id"].as_str().unwrap().to_string();

    let (swp2, vwp2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_a),
        &[],
        Some(serde_json::json!({
            "type": "web_push",
            "name": "我的 iPhone",
            "enabled": true,
            "config": {
                "endpoint": "https://web.push.apple.com/legacy-ep-1",
                "p256dh": p256dh,
                "auth": auth,
                "device_id": "pwa-iphone-001"
            }
        })),
    )
    .await;
    assert_eq!(swp2, StatusCode::CREATED);
    assert_eq!(vwp2["id"], wp_id, "adding device_id to legacy endpoint must upgrade in place");

    let (swp3, vwp3) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_a),
        &[],
        Some(serde_json::json!({
            "type": "web_push",
            "name": "我的 iPhone",
            "enabled": true,
            "config": {
                "endpoint": "https://web.push.apple.com/rotated-ep-2",
                "p256dh": p256dh,
                "auth": auth,
                "device_id": "pwa-iphone-001"
            }
        })),
    )
    .await;
    assert_eq!(swp3, StatusCode::CREATED);
    assert_eq!(vwp3["id"], wp_id, "endpoint rotation with same device_id must update in place");
    assert_eq!(vwp3["config"]["endpoint"], "https://web.push.apple.com/rotated-ep-2");

    // 2. Desktop: two PCs with the same hostname and different device_ids do NOT hijack each other;
    // logging out and back in on PC-A rebinds PC-A by device_id.
    let (sda1, vda1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_a),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "WORKSTATION",
            "enabled": true,
            "config": { "platform": "windows", "device_id": "pc-alpha" }
        })),
    )
    .await;
    assert_eq!(sda1, StatusCode::CREATED);
    let pc_a_id = vda1["id"].as_str().unwrap().to_string();

    let token_b = login_token(&env).await;
    let (sdb1, vdb1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_b),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "WORKSTATION",
            "enabled": true,
            "config": { "platform": "windows", "device_id": "pc-beta" }
        })),
    )
    .await;
    assert_eq!(sdb1, StatusCode::CREATED);
    let pc_b_id = vdb1["id"].as_str().unwrap().to_string();
    assert_ne!(pc_a_id, pc_b_id, "distinct device_id desktops must not hijack each other");

    // Two active legacy desktops without device_id and same hostname also must not hijack.
    let token_leg1 = login_token(&env).await;
    let (sl1, vl1) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_leg1),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "LEGACY-BOX",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sl1, StatusCode::CREATED);
    let token_leg2 = login_token(&env).await;
    let (sl2, vl2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_leg2),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "LEGACY-BOX",
            "enabled": true,
            "config": { "platform": "windows" }
        })),
    )
    .await;
    assert_eq!(sl2, StatusCode::CREATED);
    assert_ne!(
        vl1["id"], vl2["id"],
        "active legacy desktop must never be hijacked by another session"
    );

    // Logout PC-A -> re-login PC-A -> rebinds pc_a_id via device_id.
    let (slg, _) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/auth/logout",
        Some(&token_a),
        &[],
        None,
    )
    .await;
    assert_eq!(slg, StatusCode::NO_CONTENT);
    let token_a2 = login_token(&env).await;
    let (sda2, vda2) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_a2),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "WORKSTATION",
            "enabled": true,
            "config": { "platform": "windows", "device_id": "pc-alpha" }
        })),
    )
    .await;
    assert_eq!(sda2, StatusCode::CREATED);
    assert_eq!(vda2["id"], pc_a_id);
    assert_eq!(vda2["enabled"], true);

    // 3. Powered-off desktop (valid session, offline SSE): test returns 502 and MUST NOT disable.
    let (stest, vtest) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/channels/{pc_b_id}/test"),
        Some(&token_b),
        &[],
        None,
    )
    .await;
    assert_eq!(stest, StatusCode::BAD_GATEWAY, "offline desktop test must not fake 200 OK: {vtest}");

    let (_, vlist_before) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/channels",
        Some(&token_b),
        &[],
        None,
    )
    .await;
    let channels_before: Vec<Channel> = serde_json::from_value(vlist_before).unwrap();
    let pc_b_before = channels_before
        .iter()
        .find(|c| c.id.to_string() == pc_b_id)
        .unwrap();
    assert!(
        pc_b_before.enabled,
        "powered-off desktop with valid session must remain enabled after offline test"
    );

    // 4. Advance clock past 90-day session TTL -> expired sessions auto-disable their desktop
    // channels, while a fresh offline desktop channel stays enabled.
    env.clock.advance_secs(91 * 86_400);
    let token_c = login_token(&env).await;
    let (sdc, vdc) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_c),
        &[],
        Some(serde_json::json!({
            "type": "desktop",
            "name": "NEW-PC",
            "enabled": true,
            "config": { "platform": "windows", "device_id": "pc-gamma" }
        })),
    )
    .await;
    assert_eq!(sdc, StatusCode::CREATED);
    let pc_c_id = vdc["id"].as_str().unwrap().to_string();

    let (sl_after, vl_after) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/channels",
        Some(&token_c),
        &[],
        None,
    )
    .await;
    assert_eq!(sl_after, StatusCode::OK);
    let channels_after: Vec<Channel> = serde_json::from_value(vl_after).unwrap();
    let pc_a_after = channels_after
        .iter()
        .find(|c| c.id.to_string() == pc_a_id)
        .unwrap();
    let pc_b_after = channels_after
        .iter()
        .find(|c| c.id.to_string() == pc_b_id)
        .unwrap();
    let pc_c_after = channels_after
        .iter()
        .find(|c| c.id.to_string() == pc_c_id)
        .unwrap();
    assert!(!pc_a_after.enabled, "expired desktop session must auto-disable pc-alpha");
    assert!(!pc_b_after.enabled, "expired desktop session must auto-disable pc-beta");
    assert!(pc_c_after.enabled, "valid offline desktop session must stay enabled");

    // 5. Bark dead device key (400 failed to get device token) auto-disables channel.
    let mock_bark = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/push"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(serde_json::json!({
                    "code": 400,
                    "message": "failed to get device token: failed to get [DeadBarkKey] device token from database"
                })),
        )
        .expect(1)
        .mount(&mock_bark)
        .await;

    let (sbk, vbk) = json_req(
        &env.app,
        Method::POST,
        "/api/v1/channels",
        Some(&token_c),
        &[],
        Some(serde_json::json!({
            "type": "bark",
            "name": "旧手机 Bark",
            "enabled": true,
            "config": {
                "server": mock_bark.uri(),
                "device_key": "DeadBarkKey",
                "level": "active"
            }
        })),
    )
    .await;
    assert_eq!(sbk, StatusCode::CREATED);
    let bark_id = vbk["id"].as_str().unwrap().to_string();

    let (sbk_test, _) = json_req(
        &env.app,
        Method::POST,
        &format!("/api/v1/channels/{bark_id}/test"),
        Some(&token_c),
        &[],
        None,
    )
    .await;
    assert_eq!(sbk_test, StatusCode::BAD_GATEWAY);

    let (_, vl_bark) = json_req(
        &env.app,
        Method::GET,
        "/api/v1/channels",
        Some(&token_c),
        &[],
        None,
    )
    .await;
    let channels_bark: Vec<Channel> = serde_json::from_value(vl_bark).unwrap();
    let bark_after = channels_bark
        .iter()
        .find(|c| c.id.to_string() == bark_id)
        .unwrap();
    assert!(!bark_after.enabled, "dead Bark device key must auto-disable channel");
}
