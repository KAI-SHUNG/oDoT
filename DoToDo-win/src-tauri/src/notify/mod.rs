pub mod toast;

use crate::core::sync::DesktopNotificationPayload;
use dotodo_protocol::{ItemId, NotificationId};

pub const APP_USER_MODEL_ID: &str = "com.dotodo.win";

/// Parsed user interaction returned when a Windows Toast banner or action button is clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastAction {
    Open {
        item_id: ItemId,
        notification_id: Option<NotificationId>,
    },
    Complete {
        item_id: ItemId,
        notification_id: Option<NotificationId>,
    },
    Snooze {
        item_id: ItemId,
        notification_id: Option<NotificationId>,
        minutes: u32,
    },
}

/// Platform abstraction for desktop toast notifications (unit-testable without WinRT).
pub trait Notifier: Send + Sync {
    fn show(&self, payload: &DesktopNotificationPayload, sound: bool) -> Result<(), String>;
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

/// Build standard Windows Toast XML with optional "完成" & "10 分钟后" interactive action buttons.
pub fn build_toast_xml(payload: &DesktopNotificationPayload, sound: bool) -> String {
    let launch_args = format!("action=open&item_id={}&nid={}", payload.item_id, payload.id);
    let title = escape_xml(&payload.title);
    let body = escape_xml(&payload.body);

    let mut actions_xml = String::new();
    let has_complete = payload.actions.iter().any(|a| a == "complete");
    let has_snooze = payload.actions.iter().any(|a| a == "snooze");
    if has_complete || has_snooze {
        actions_xml.push_str("<actions>");
        if has_complete {
            let args = escape_xml(&format!(
                "action=complete&item_id={}&nid={}",
                payload.item_id, payload.id
            ));
            actions_xml.push_str(&format!(
                r#"<action content="完成" arguments="{args}" activationType="foreground"/>"#
            ));
        }
        if has_snooze {
            let args = escape_xml(&format!(
                "action=snooze&item_id={}&nid={}&minutes=10",
                payload.item_id, payload.id
            ));
            actions_xml.push_str(&format!(
                r#"<action content="10 分钟后" arguments="{args}" activationType="foreground"/>"#
            ));
        }
        actions_xml.push_str("</actions>");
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
    let mut item_id = None;
    let mut nid = None;
    let mut minutes = 10u32;

    for pair in raw.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "action" => action = Some(v),
            "item_id" => item_id = v.parse::<ItemId>().ok(),
            "nid" => nid = v.parse::<NotificationId>().ok(),
            "minutes" => {
                if let Ok(m) = v.parse::<u32>() {
                    minutes = m.clamp(1, 1440);
                }
            }
            _ => {}
        }
    }

    let item_id = item_id?;
    match action.unwrap_or("open") {
        "complete" => Some(ToastAction::Complete {
            item_id,
            notification_id: nid,
        }),
        "snooze" => Some(ToastAction::Snooze {
            item_id,
            notification_id: nid,
            minutes,
        }),
        _ => Some(ToastAction::Open {
            item_id,
            notification_id: nid,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotodo_protocol::{NotificationLevel, Timestamp};

    #[test]
    fn builds_escaped_toast_xml_with_actions_and_silent_mode() {
        let item_id = ItemId::new();
        let nid = NotificationId::new();
        let payload = DesktopNotificationPayload {
            id: nid,
            item_id,
            title: "评审 <Q4> & 预算".into(),
            body: "14:00 \"会议室\"".into(),
            fire_at: Timestamp::now(),
            level: NotificationLevel::TimeSensitive,
            actions: vec!["complete".into(), "snooze".into()],
        };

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
    fn parses_toast_activation_args_for_complete_snooze_and_open() {
        let item_id = ItemId::new();
        let nid = NotificationId::new();

        assert_eq!(
            parse_toast_activation_args(&format!("action=complete&item_id={item_id}&nid={nid}")),
            Some(ToastAction::Complete {
                item_id,
                notification_id: Some(nid),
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
            })
        );
        assert_eq!(
            parse_toast_activation_args(&format!("action=open&item_id={item_id}&nid={nid}")),
            Some(ToastAction::Open {
                item_id,
                notification_id: Some(nid),
            })
        );
        assert_eq!(parse_toast_activation_args("action=complete&item_id=bad"), None);
    }
}
