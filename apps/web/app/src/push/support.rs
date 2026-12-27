use crate::push::browser::{get_existing_subscription, get_push_manager};
use crate::push::subscription::subscription_endpoint;
use crate::services::channels::{default_push_device_name, is_ios_user_agent};
use js_sys::Reflect;
use wasm_bindgen::JsValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushSupport {
    NotSecureContext,
    IosNeedsHomeScreen,
    Unsupported,
    Denied,
    /// Service Worker / PushManager probe failed (transient/runtime error); allow user retry
    /// rather than misreporting as unsupported or unsubscribed.
    ProbeFailed(String),
    Ready { endpoint: Option<String> },
}

fn read_user_agent_and_touch(win: &web_sys::Window) -> (String, i32) {
    let nav = win.navigator();
    let ua = nav.user_agent().unwrap_or_default();
    let touch = Reflect::get(nav.as_ref(), &JsValue::from_str("maxTouchPoints"))
        .ok()
        .and_then(|v| v.as_f64())
        .map(|n| n as i32)
        .unwrap_or(0);
    (ua, touch)
}

fn is_standalone(win: &web_sys::Window) -> bool {
    if let Ok(val) = Reflect::get(win.navigator().as_ref(), &JsValue::from_str("standalone"))
        && val.as_bool() == Some(true)
    {
        return true;
    }
    if let Ok(Some(mql)) = win.match_media("(display-mode: standalone)") {
        return mql.matches();
    }
    false
}

pub fn detect_device_name() -> String {
    let Some(win) = web_sys::window() else {
        return "本机浏览器".to_string();
    };
    let (ua, touch) = read_user_agent_and_touch(&win);
    default_push_device_name(&ua, touch).to_string()
}

pub(crate) fn notification_ctor(win: &web_sys::Window) -> Option<JsValue> {
    let ctor = Reflect::get(win.as_ref(), &JsValue::from_str("Notification")).ok()?;
    if ctor.is_undefined() || ctor.is_null() {
        None
    } else {
        Some(ctor)
    }
}

pub(crate) fn notification_permission(win: &web_sys::Window) -> Option<String> {
    let ctor = notification_ctor(win)?;
    Reflect::get(&ctor, &JsValue::from_str("permission"))
        .ok()?
        .as_string()
}

/// Inspect the current browser/PWA capability and existing PushSubscription state,
/// distinguishing probe errors from unsupported or unsubscribed states.
pub async fn inspect_push_support() -> PushSupport {
    let Some(win) = web_sys::window() else {
        return PushSupport::Unsupported;
    };

    let secure = Reflect::get(win.as_ref(), &JsValue::from_str("isSecureContext"))
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !secure {
        return PushSupport::NotSecureContext;
    }

    let (ua, touch) = read_user_agent_and_touch(&win);
    if is_ios_user_agent(&ua, touch) && !is_standalone(&win) {
        return PushSupport::IosNeedsHomeScreen;
    }

    let has_sw = Reflect::get(win.navigator().as_ref(), &JsValue::from_str("serviceWorker"))
        .map(|v| !v.is_undefined() && !v.is_null())
        .unwrap_or(false);
    let has_pm = Reflect::get(win.as_ref(), &JsValue::from_str("PushManager"))
        .map(|v| !v.is_undefined() && !v.is_null())
        .unwrap_or(false);
    let Some(perm) = notification_permission(&win) else {
        return PushSupport::Unsupported;
    };
    if !has_sw || !has_pm {
        return PushSupport::Unsupported;
    }
    if perm == "denied" {
        return PushSupport::Denied;
    }

    let pm = match get_push_manager(&win).await {
        Ok(pm) => pm,
        Err(err) => return PushSupport::ProbeFailed(err),
    };
    match get_existing_subscription(&pm).await {
        Ok(sub) => PushSupport::Ready {
            endpoint: sub.and_then(|s| subscription_endpoint(&s)),
        },
        Err(err) => PushSupport::ProbeFailed(err),
    }
}
