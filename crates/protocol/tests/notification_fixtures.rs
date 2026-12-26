use protocol::{
    NotificationAction, NotificationId, NotificationLevel, NotificationPayload, NotificationTarget,
    SseEvent, WebPushNotificationWire,
};

#[test]
fn fixtures_roundtrip_and_preserve_contract() {
    let item_json = include_str!("fixtures/notification_item_web_push.json");
    let item_wire: WebPushNotificationWire = serde_json::from_str(item_json).unwrap();
    let item_payload = NotificationPayload::from_wire_json(item_json).unwrap();
    assert_eq!(item_payload.to_web_push_wire(), item_wire);
    assert_eq!(
        item_payload.url(),
        "/item/01940000-0000-7000-8000-000000000101"
    );
    assert!(!item_payload.is_test);
    assert!(item_payload.requires_ack());

    let test_json = include_str!("fixtures/notification_test_web_push.json");
    let test_wire: WebPushNotificationWire = serde_json::from_str(test_json).unwrap();
    let test_payload = NotificationPayload::from_wire_json(test_json).unwrap();
    assert_eq!(test_payload.to_web_push_wire(), test_wire);
    assert_eq!(test_payload.target, NotificationTarget::Home);
    assert_eq!(test_payload.item_id, None);
    assert_eq!(test_payload.url(), "/");
    assert!(test_payload.is_test);
    assert!(!test_payload.requires_ack());
    assert!(!test_payload.has_complete_action());

    let legacy_json = include_str!("fixtures/notification_legacy_web_push.json");
    let legacy = NotificationPayload::from_wire_json(legacy_json).unwrap();
    assert_eq!(
        legacy.notification_id,
        "01940000-0000-7000-8000-000000000003"
            .parse::<NotificationId>()
            .unwrap()
    );
    assert_eq!(
        legacy.url(),
        "/item/01940000-0000-7000-8000-000000000101"
    );
    assert_eq!(legacy.level, NotificationLevel::TimeSensitive);

    let sse_json = include_str!("fixtures/notification_unknown_actions_sse.json");
    let sse_event = SseEvent::from_event_and_data("notification", sse_json).unwrap();
    let from_sse = sse_event.to_notification_payload().unwrap();
    let from_wire = NotificationPayload::from_wire_json(sse_json).unwrap();
    assert_eq!(from_sse, from_wire);
    assert!(from_sse.has_complete_action());
    assert_eq!(from_sse.snooze_action_minutes(), Some(15));
    assert!(
        from_sse
            .actions
            .contains(&NotificationAction::Unknown("archive_v2".into()))
    );
}
