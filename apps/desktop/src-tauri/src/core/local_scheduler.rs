use crate::core::local_store::LocalStore;
use crate::core::session::UiEventSink;
use client_core::AppMode;
use protocol::Timestamp;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, watch};

const MAX_SLEEP: Duration = Duration::from_secs(30);
const MIN_SLEEP: Duration = Duration::from_millis(200);

/// Standalone background reminder scheduler active ONLY when `mode_fn() == AppMode::Local`.
/// Automatically pauses when switched to `Remote` or `Unconfigured` so a single library
/// never has two concurrent scheduling owners.
pub async fn run_local_scheduler<F>(
    local_store: Arc<dyn LocalStore>,
    mode_fn: F,
    events: Arc<dyn UiEventSink>,
    wake: Arc<Notify>,
    mut shutdown: watch::Receiver<bool>,
) where
    F: Fn() -> AppMode + Send + Sync + 'static,
{
    loop {
        if *shutdown.borrow() {
            break;
        }

        if mode_fn() != AppMode::Local {
            tokio::select! {
                _ = wake.notified() => continue,
                _ = shutdown.changed() => break,
            }
        }

        let now = Timestamp::now();
        match local_store.claim_due_reminders(now) {
            Ok(payloads) => {
                for payload in payloads {
                    events.emit_notification(&payload);
                }
            }
            Err(err) => {
                tracing::warn!("local reminder scheduler claim failed: {err}");
            }
        }

        let sleep_dur = match local_store.next_pending_fire_at() {
            Ok(Some(next_fire)) => {
                let delta_ms = next_fire.as_millisecond() - Timestamp::now().as_millisecond();
                if delta_ms <= 0 {
                    MIN_SLEEP
                } else {
                    Duration::from_millis(delta_ms as u64).min(MAX_SLEEP)
                }
            }
            Ok(None) | Err(_) => MAX_SLEEP,
        };

        tokio::select! {
            _ = tokio::time::sleep(sleep_dur) => {}
            _ = wake.notified() => {}
            _ = shutdown.changed() => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::local_store::SqliteLocalStore;
    use crate::core::store::{ConnStatus, StoreDelta, StoreSnapshot};
    use protocol::{ItemKind, NewItem, NewReminder, NotificationId, NotificationPayload, Schedule, Trigger};
    use std::sync::Mutex;

    #[derive(Default)]
    struct NotifRecorder {
        received: Mutex<Vec<NotificationPayload>>,
    }

    impl UiEventSink for NotifRecorder {
        fn emit_snapshot(&self, _: &StoreSnapshot) {}
        fn emit_delta(&self, _: &StoreDelta) {}
        fn emit_conn_status(&self, _: ConnStatus) {}
        fn emit_auth_expired(&self) {}
        fn emit_notification(&self, payload: &NotificationPayload) {
            self.received.lock().unwrap().push(payload.clone());
        }
        fn dismiss_notification(&self, _: NotificationId) {}
    }

    #[tokio::test]
    async fn local_scheduler_fires_only_in_local_mode_and_stays_silent_in_remote_mode() {
        let store = Arc::new(SqliteLocalStore::open_in_memory().unwrap());
        let past_due = Timestamp::from_millisecond(Timestamp::now().as_millisecond() - 1000).unwrap();
        store
            .create_item(&NewItem {
                kind: ItemKind::Todo,
                title: "到点本地提醒".into(),
                schedule: Some(Schedule::Datetime {
                    at: past_due,
                    tz: None,
                }),
                reminders: Some(vec![NewReminder {
                    id: None,
                    trigger: Trigger::Before { minutes: 0 },
                }]),
                ..Default::default()
            })
            .unwrap();

        let mode = Arc::new(Mutex::new(AppMode::Remote));
        let sink = Arc::new(NotifRecorder::default());
        let wake = Arc::new(Notify::new());
        let (tx, rx) = watch::channel(false);

        let mode_clone = mode.clone();
        let handle = tokio::spawn(run_local_scheduler(
            store.clone(),
            move || *mode_clone.lock().unwrap(),
            sink.clone(),
            wake.clone(),
            rx,
        ));

        // In Remote mode: must NOT fire local reminders.
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(sink.received.lock().unwrap().is_empty());

        // Switch to Local mode and wake scheduler -> fires immediately!
        *mode.lock().unwrap() = AppMode::Local;
        wake.notify_one();
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(sink.received.lock().unwrap().len(), 1);
        assert_eq!(sink.received.lock().unwrap()[0].title, "到点本地提醒");

        let _ = tx.send(true);
        let _ = handle.await;
    }
}
