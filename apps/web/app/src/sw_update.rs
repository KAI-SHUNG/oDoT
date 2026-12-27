//! Service Worker update lifecycle watcher for Web / iOS PWA.
//!
//! Detects when a newly deployed `/sw.js` finishes installing while an older version is still
//! controlling the page, surfaces a non-intrusive refresh prompt, and reloads only after the
//! user explicitly clicks to apply the update.

use js_sys::{Function, Object, Promise, Reflect};
use leptos::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

static RELOAD_ON_CONTROLLER_CHANGE: AtomicBool = AtomicBool::new(false);

fn get_sw_container(win: &web_sys::Window) -> Option<JsValue> {
    let nav = win.navigator();
    let sw = Reflect::get(nav.as_ref(), &JsValue::from_str("serviceWorker")).ok()?;
    (!sw.is_undefined() && !sw.is_null()).then_some(sw)
}

fn has_controller(sw: &JsValue) -> bool {
    Reflect::get(sw, &JsValue::from_str("controller"))
        .ok()
        .is_some_and(|v| !v.is_undefined() && !v.is_null())
}

fn add_js_listener(target: &JsValue, event_name: &str, cb: Closure<dyn FnMut(JsValue)>) {
    if let Ok(add_val) = Reflect::get(target, &JsValue::from_str("addEventListener"))
        && let Ok(add_fn) = add_val.dyn_into::<Function>()
    {
        let _ = add_fn.call2(
            target,
            &JsValue::from_str(event_name),
            cb.as_ref().unchecked_ref(),
        );
        cb.forget();
    }
}

async fn get_registration(sw: &JsValue) -> Option<JsValue> {
    let get_fn = Reflect::get(sw, &JsValue::from_str("getRegistration"))
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
    let promise: Promise = get_fn
        .call1(sw, &JsValue::from_str("/"))
        .ok()?
        .dyn_into()
        .ok()?;
    let reg = JsFuture::from(promise).await.ok()?;
    (!reg.is_undefined() && !reg.is_null()).then_some(reg)
}

/// Watch the active `/sw.js` registration for a waiting update and invoke `on_update_ready`.
pub fn watch_sw_update(on_update_ready: Callback<()>) {
    spawn_local(async move {
        let Some(win) = web_sys::window() else { return };
        let Some(sw) = get_sw_container(&win) else { return };

        let win_reload = win.clone();
        let on_ctrl_change = Closure::<dyn FnMut(JsValue)>::new(move |_| {
            if RELOAD_ON_CONTROLLER_CHANGE.swap(false, Ordering::SeqCst) {
                let _ = win_reload.location().reload();
            }
        });
        add_js_listener(&sw, "controllerchange", on_ctrl_change);

        let Some(reg) = get_registration(&sw).await else {
            return;
        };

        if let Ok(waiting) = Reflect::get(&reg, &JsValue::from_str("waiting"))
            && !waiting.is_undefined()
            && !waiting.is_null()
            && has_controller(&sw)
        {
            on_update_ready.run(());
            return;
        }

        let reg_for_cb = reg.clone();
        let sw_for_cb = sw.clone();
        let on_update_found = Closure::<dyn FnMut(JsValue)>::new(move |_| {
            let Ok(installing) = Reflect::get(&reg_for_cb, &JsValue::from_str("installing")) else {
                return;
            };
            if installing.is_undefined() || installing.is_null() {
                return;
            }
            let worker = installing.clone();
            let sw_inner = sw_for_cb.clone();
            let on_state_change = Closure::<dyn FnMut(JsValue)>::new(move |_| {
                let state = Reflect::get(&worker, &JsValue::from_str("state"))
                    .ok()
                    .and_then(|v| v.as_string());
                if state.as_deref() == Some("installed") && has_controller(&sw_inner) {
                    on_update_ready.run(());
                }
            });
            add_js_listener(&installing, "statechange", on_state_change);
        });
        add_js_listener(&reg, "updatefound", on_update_found);
    });
}

/// Activate the waiting Service Worker (`SKIP_WAITING`) and reload cleanly once it takes control.
pub fn apply_sw_update() {
    spawn_local(async move {
        let Some(win) = web_sys::window() else { return };
        let Some(sw) = get_sw_container(&win) else {
            let _ = win.location().reload();
            return;
        };
        if let Some(reg) = get_registration(&sw).await
            && let Ok(waiting) = Reflect::get(&reg, &JsValue::from_str("waiting"))
            && !waiting.is_undefined()
            && !waiting.is_null()
            && let Ok(post_val) = Reflect::get(&waiting, &JsValue::from_str("postMessage"))
            && let Ok(post_fn) = post_val.dyn_into::<Function>()
        {
            RELOAD_ON_CONTROLLER_CHANGE.store(true, Ordering::SeqCst);
            let msg = Object::new();
            let _ = Reflect::set(
                &msg,
                &JsValue::from_str("type"),
                &JsValue::from_str("SKIP_WAITING"),
            );
            if post_fn.call1(&waiting, msg.as_ref()).is_ok() {
                return;
            }
        }
        let _ = win.location().reload();
    });
}
