use crate::bridge::invoke::get_prop;
use client_core::CalendarSnapshot;
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, Timestamp, TzName};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use desktop_ipc_types::{
    ConnStatus, EVENT_CALENDAR_TICK, EVENT_CONN_STATUS, EVENT_STORE_DELTA, EVENT_STORE_SNAPSHOT,
    StoreDelta, StoreSnapshot,
};

/// Listen to a Tauri event (`window.__TAURI__.event.listen`), awaiting listener registration
/// so callers can safely fetch the initial snapshot right after without missing an event.
pub async fn listen_event_ready<T: DeserializeOwned + 'static>(
    event_name: &'static str,
    handler: impl Fn(T) + 'static,
) {
    let Some(win) = web_sys::window() else { return };
    let Ok(tauri) = get_prop(&win, "__TAURI__") else { return };
    let Ok(event_ns) = get_prop(&tauri, "event") else { return };
    let Ok(listen_val) = get_prop(&event_ns, "listen") else { return };
    let Ok(listen_fn) = listen_val.dyn_into::<js_sys::Function>() else { return };

    let cb = Closure::<dyn Fn(JsValue)>::new(move |ev: JsValue| {
        let Ok(payload) = get_prop(&ev, "payload") else { return };
        let text = if payload.is_undefined() || payload.is_null() {
            "null".to_string()
        } else {
            js_sys::JSON::stringify(&payload)
                .ok()
                .and_then(|s| s.as_string())
                .unwrap_or_else(|| "null".into())
        };
        if let Ok(parsed) = serde_json::from_str::<T>(&text) {
            handler(parsed);
        }
    });

    if let Ok(ret) = listen_fn.call2(
        &event_ns,
        &JsValue::from_str(event_name),
        cb.as_ref().unchecked_ref(),
    ) && let Ok(promise) = ret.dyn_into::<js_sys::Promise>()
    {
        let _ = JsFuture::from(promise).await;
    }
    cb.forget();
}

/// Listen to a Tauri event (`window.__TAURI__.event.listen`). The closure is kept alive for
/// the lifetime of the WebView window (both `island` and `main` live for the full app session).
pub fn listen_event<T: DeserializeOwned + 'static>(
    event_name: &'static str,
    handler: impl Fn(T) + 'static,
) {
    wasm_bindgen_futures::spawn_local(listen_event_ready(event_name, handler));
}

/// Reactive store state shared by both Windows WebView windows (`main` and `island`).
#[derive(Clone, Copy)]
pub struct WindowStoreSignals {
    pub items_map: ReadSignal<BTreeMap<ItemId, Item>>,
    pub set_items_map: WriteSignal<BTreeMap<ItemId, Item>>,
    pub today: ReadSignal<CivilDate>,
    pub set_today: WriteSignal<CivilDate>,
    pub tz: ReadSignal<TzName>,
    pub set_tz: WriteSignal<TzName>,
    pub week_start: ReadSignal<u8>,
    pub set_week_start: WriteSignal<u8>,
    pub conn: ReadSignal<ConnStatus>,
    pub set_conn: WriteSignal<ConnStatus>,
    pub can_undo: ReadSignal<bool>,
    pub set_can_undo: WriteSignal<bool>,
    pub can_redo: ReadSignal<bool>,
    pub set_can_redo: WriteSignal<bool>,
    pub now_tick: ReadSignal<u64>,
    pub set_now_tick: WriteSignal<u64>,
    pub clock_offset_ms: ReadSignal<i64>,
    pub set_clock_offset_ms: WriteSignal<i64>,
    pub bootstrapped: ReadSignal<bool>,
    pub set_bootstrapped: WriteSignal<bool>,
}

impl WindowStoreSignals {
    pub fn new() -> Self {
        let (items_map, set_items_map) = signal(BTreeMap::<ItemId, Item>::new());
        let (today, set_today) = signal(Timestamp::now().to_civil_date(&TzName::default()));
        let (tz, set_tz) = signal(TzName::default());
        let (week_start, set_week_start) = signal(1u8);
        let (conn, set_conn) = signal(ConnStatus::LoggedOut);
        let (can_undo, set_can_undo) = signal(false);
        let (can_redo, set_can_redo) = signal(false);
        let (now_tick, set_now_tick) = signal(0u64);
        let (clock_offset_ms, set_clock_offset_ms) = signal(0i64);
        let (bootstrapped, set_bootstrapped) = signal(false);
        Self {
            items_map,
            set_items_map,
            today,
            set_today,
            tz,
            set_tz,
            week_start,
            set_week_start,
            conn,
            set_conn,
            can_undo,
            set_can_undo,
            can_redo,
            set_can_redo,
            now_tick,
            set_now_tick,
            clock_offset_ms,
            set_clock_offset_ms,
            bootstrapped,
            set_bootstrapped,
        }
    }

    pub fn apply_snapshot(&self, snap: StoreSnapshot) {
        self.set_items_map
            .set(snap.items.into_iter().map(|i| (i.id, i)).collect());
        self.set_today.set(snap.today);
        self.set_tz.set(snap.tz);
        self.set_week_start.set(snap.week_start);
        self.set_conn.set(snap.conn);
        self.set_can_undo.set(snap.can_undo);
        self.set_can_redo.set(snap.can_redo);
        self.set_bootstrapped.set(true);
    }

    /// Apply an incremental delta directly — updates `items_map` and history flags (`can_undo` /
    /// `can_redo`) in place without triggering a redundant full `store_snapshot` fetch.
    pub fn apply_delta(&self, delta: StoreDelta) {
        self.set_items_map.update(|map| {
            for item in delta.upserted {
                map.insert(item.id, item);
            }
        });
        self.set_can_undo.set(delta.can_undo);
        self.set_can_redo.set(delta.can_redo);
    }

    pub fn apply_calendar(&self, cal: CalendarSnapshot) {
        let offset = cal
            .now
            .as_millisecond()
            .saturating_sub(Timestamp::now().as_millisecond());
        self.set_clock_offset_ms.set(offset);
        self.set_today.set(cal.today);
        self.set_tz.set(cal.tz);
        self.set_week_start.set(cal.week_start);
        self.set_now_tick.update(|n| *n = n.wrapping_add(1));
    }

    /// Current wall-clock timestamp adjusted by the latest calibrated server clock offset.
    pub fn calibrated_now(&self) -> Timestamp {
        let offset = self.clock_offset_ms.get_untracked();
        Timestamp::from_millisecond(Timestamp::now().as_millisecond().saturating_add(offset))
            .unwrap_or_else(|_| Timestamp::now())
    }
}

/// Register the shared store/connection/calendar Tauri event listeners for a window before
/// fetching its initial snapshot so no startup delta or empty-session snapshot is missed.
pub async fn subscribe_store_events(
    store: WindowStoreSignals,
    on_snapshot: impl Fn(StoreSnapshot) + 'static,
) {
    listen_event_ready::<StoreSnapshot>(EVENT_STORE_SNAPSHOT, move |snap| {
        on_snapshot(snap);
    })
    .await;
    listen_event_ready::<StoreDelta>(EVENT_STORE_DELTA, move |delta| {
        store.apply_delta(delta);
    })
    .await;
    listen_event_ready::<ConnStatus>(EVENT_CONN_STATUS, move |st| {
        store.set_conn.set(st);
    })
    .await;
    listen_event_ready::<CalendarSnapshot>(EVENT_CALENDAR_TICK, move |cal| {
        store.apply_calendar(cal);
    })
    .await;
}
