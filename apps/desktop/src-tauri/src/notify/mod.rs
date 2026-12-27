pub mod toast;

use client_core::NotificationInteraction;
use protocol::{ItemId, NotificationId, NotificationPayload, NotificationTarget};

pub const APP_USER_MODEL_ID: &str = "com.odot.desktop";

/// Parsed user interaction returned when a Windows Toast banner or action button is clicked.
pub type ToastAction = NotificationInteraction;

/// Platform abstraction for desktop toast notifications (unit-testable without WinRT).
pub trait Notifier: Send + Sync {
    fn show(&self, payload: &NotificationPayload, sound: bool) -> Result<(), String>;
}

/// Escape text safely for Windows Toast XML elements and attributes.
pub fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Build standard Windows Toast XML with optional "完成" & "N 分钟后" interactive action buttons.
///
/// Test notifications (targeting `Home`) never emit Complete/Snooze buttons and launch directly
/// to Home with `test=1` so clicks never send bogus delivery ACKs.
pub fn build_toast_xml(payload: &NotificationPayload, sound: bool) -> String {
    let test_flag = if payload.is_test { "&test=1" } else { "" };
    let launch_args = match payload.target {
        NotificationTarget::Item { item_id } => format!(
            "action=open&item_id={item_id}&nid={}{test_flag}",
            payload.notification_id
        ),
        NotificationTarget::Home => format!(
            "action=open&target=home&nid={}{test_flag}",
            payload.notification_id
        ),
    };
    let title = escape_xml(&payload.title);
    let body = escape_xml(&payload.body);

    let mut actions_xml = String::new();
    if let NotificationTarget::Item { item_id } = payload.target {
        let has_complete = payload.has_complete_action();
        let snooze_mins = payload.snooze_action_minutes();
        if has_complete || snooze_mins.is_some() {
            actions_xml.push_str("<actions>");
            if has_complete {
                let args = escape_xml(&format!(
                    "action=complete&item_id={item_id}&nid={}{test_flag}",
                    payload.notification_id
                ));
                actions_xml.push_str(&format!(
                    r#"<action content="完成" arguments="{args}" activationType="foreground"/>"#
                ));
            }
            if let Some(minutes) = snooze_mins {
                let args = escape_xml(&format!(
                    "action=snooze&item_id={item_id}&nid={}&minutes={minutes}{test_flag}",
                    payload.notification_id
                ));
                actions_xml.push_str(&format!(
                    r#"<action content="{minutes} 分钟后" arguments="{args}" activationType="foreground"/>"#
                ));
            }
            actions_xml.push_str("</actions>");
        }
    }

    let audio_xml = if sound {
        r#"<audio src="ms-winsoundevent:Notification.Reminder"/>"#
    } else {
        r#"<audio silent="true"/>"#
    };

    format!(
        r#"<toast launch="{}"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{}{}</toast>"#,
        escape_xml(&launch_args),
        title,
        body,
        actions_xml,
        audio_xml
    )
}

/// Parse Windows Toast activation arguments back into a typed `ToastAction`.
pub fn parse_toast_activation_args(raw: &str) -> Option<ToastAction> {
    let mut action = None;
    let mut target_kind = None;
    let mut item_id = None;
    let mut nid = None;
    let mut minutes = protocol::DEFAULT_SNOOZE_MINUTES;
    let mut is_test = false;

    for pair in raw.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "action" => action = Some(v),
            "target" => target_kind = Some(v),
            "item_id" => item_id = v.parse::<ItemId>().ok(),
            "nid" => nid = v.parse::<NotificationId>().ok(),
            "minutes" => {
                if let Ok(m) = v.parse::<u32>() {
                    minutes = m.clamp(1, 1440);
                }
            }
            "test" => is_test = v == "1" || v.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    let requires_ack = !is_test;
    match action.unwrap_or("open") {
        "complete" => {
            let item_id = item_id?;
            Some(ToastAction::Complete {
                item_id,
                notification_id: nid,
                requires_ack,
            })
        }
        "snooze" => {
            let item_id = item_id?;
            Some(ToastAction::Snooze {
                item_id,
                notification_id: nid,
                minutes,
                requires_ack,
            })
        }
        _ => {
            let target = if let Some(item_id) = item_id {
                NotificationTarget::Item { item_id }
            } else if target_kind == Some("home") {
                NotificationTarget::Home
            } else {
                return None;
            };
            Some(ToastAction::Open {
                target,
                notification_id: nid,
                requires_ack,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{NotificationLevel, Timestamp};

    #[test]
    fn builds_escaped_toast_xml_with_actions_and_silent_mode() {
        let item_id = ItemId::new();
        let nid = NotificationId::new();
        let payload = NotificationPayload::for_item(
            nid,
            item_id,
            "评审 <Q4> & 预算".into(),
            "14:00 \"会议室\"".into(),
            NotificationLevel::TimeSensitive,
            Timestamp::now(),
        );

        let xml_sound = build_toast_xml(&payload, true);
        assert!(xml_sound.contains("评审 &lt;Q4&gt; &amp; 预算"));
        assert!(xml_sound.contains("14:00 &quot;会议室&quot;"));
        assert!(xml_sound.contains(r#"content="完成""#));
        assert!(xml_sound.contains(r#"content="10 分钟后""#));
        assert!(xml_sound.contains("Notification.Reminder"));

        let xml_silent = build_toast_xml(&payload, false);
        assert!(xml_silent.contains(r#"<audio silent="true"/>"#));
    }

    #[test]
    fn test_notification_hides_item_actions_and_targets_home() {
        let nid = NotificationId::new();
        let payload = NotificationPayload::for_test(
            nid,
            "oDoT 测试通知".into(),
            "连接正常".into(),
            NotificationLevel::Active,
            Timestamp::now(),
        );
        let xml = build_toast_xml(&payload, true);
        assert!(xml.contains("target=home"));
        assert!(xml.contains("test=1"));
        assert!(!xml.contains("<actions>"));
        assert!(!xml.contains("完成"));
        assert!(!xml.contains("分钟后"));

        let parsed = parse_toast_activation_args(&format!("action=open&target=home&nid={nid}&test=1"));
        assert_eq!(
            parsed,
            Some(ToastAction::Open {
                target: NotificationTarget::Home,
                notification_id: Some(nid),
                requires_ack: false,
            })
        );
    }

    #[test]
    fn parses_toast_activation_args_for_complete_snooze_and_open() {
        let item_id = ItemId::new();
        let nid = NotificationId::new();

        assert_eq!(
            parse_toast_activation_args(&format!("action=complete&item_id={item_id}&nid={nid}")),
            Some(ToastAction::Complete {
                item_id,
                notification_id: Some(nid),
                requires_ack: true,
            })
        );
        assert_eq!(
            parse_toast_activation_args(&format!(
                "action=snooze&item_id={item_id}&nid={nid}&minutes=15"
            )),
            Some(ToastAction::Snooze {
                item_id,
                notification_id: Some(nid),
                minutes: 15,
                requires_ack: true,
            })
        );
        assert_eq!(
            parse_toast_activation_args(&format!("action=open&item_id={item_id}&nid={nid}")),
            Some(ToastAction::Open {
                target: NotificationTarget::Item { item_id },
                notification_id: Some(nid),
                requires_ack: true,
            })
        );
        assert_eq!(parse_toast_activation_args("action=complete&item_id=bad"), None);
    }
}
