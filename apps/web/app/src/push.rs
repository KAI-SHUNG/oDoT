use crate::services::channels::{default_push_device_name, is_ios_user_agent};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use js_sys::{ArrayBuffer, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushSupport {
    NotSecureContext,
    IosNeedsHomeScreen,
    Unsupported,
    Denied,
    Ready { endpoint: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserPushSubscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

/// Decode a base64url-encoded 65-byte uncompressed P-256 VAPID public key.
pub fn decode_vapid_public_key(b64url: &str) -> Result<Vec<u8>, String> {
    let trimmed = b64url.trim().trim_end_matches('=');
    let normalized = trimmed.replace('+', "-").replace('/', "_");
    let bytes = URL_SAFE_NO_PAD
        .decode(normalized)
        .map_err(|e| format!("无效的 VAPID 公钥：{e}"))?;
    if bytes.len() != 65 || bytes[0] != 0x04 {
        return Err(format!("VAPID 公钥长度异常（{} 字节）", bytes.len()));
    }
    Ok(bytes)
}

fn js_err_msg(err: JsValue) -> String {
    if let Some(s) = err.as_string() {
        return s;
    }
    if let Ok(msg) = Reflect::get(&err, &JsValue::from_str("message"))
        && let Some(s) = msg.as_string()
    {
        return s;
    }
    format!("{err:?}")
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

fn notification_ctor(win: &web_sys::Window) -> Option<JsValue> {
    let ctor = Reflect::get(win.as_ref(), &JsValue::from_str("Notification")).ok()?;
    if ctor.is_undefined() || ctor.is_null() {
        None
    } else {
        Some(ctor)
    }
}

fn notification_permission(win: &web_sys::Window) -> Option<String> {
    let ctor = notification_ctor(win)?;
    Reflect::get(&ctor, &JsValue::from_str("permission"))
        .ok()?
        .as_string()
}

async fn ensure_sw_registration(win: &web_sys::Window) -> Result<JsValue, String> {
    let nav = win.navigator();
    let sw = Reflect::get(nav.as_ref(), &JsValue::from_str("serviceWorker"))
        .map_err(|e| format!("无法访问 Service Worker：{}", js_err_msg(e)))?;
    if sw.is_undefined() || sw.is_null() {
        return Err("当前浏览器不支持 Service Worker".to_string());
    }

    if let Ok(reg_fn) = Reflect::get(&sw, &JsValue::from_str("register"))
        && let Ok(func) = reg_fn.dyn_into::<Function>()
        && let Ok(promise_val) = func.call1(&sw, &JsValue::from_str("/sw.js"))
        && let Ok(promise) = promise_val.dyn_into::<Promise>()
    {
        let _ = JsFuture::from(promise).await;
    }

    let ready_val = Reflect::get(&sw, &JsValue::from_str("ready"))
        .map_err(|e| format!("等待 Service Worker 就绪失败：{}", js_err_msg(e)))?;
    let ready_promise = ready_val
        .dyn_into::<Promise>()
        .map_err(|_| "Service Worker ready 状态异常".to_string())?;
    JsFuture::from(ready_promise)
        .await
        .map_err(|e| format!("Service Worker 注册失败：{}", js_err_msg(e)))
}

async fn get_push_manager(win: &web_sys::Window) -> Result<JsValue, String> {
    let reg = ensure_sw_registration(win).await?;
    let pm = Reflect::get(&reg, &JsValue::from_str("pushManager"))
        .map_err(|e| format!("无法访问 PushManager：{}", js_err_msg(e)))?;
    if pm.is_undefined() || pm.is_null() {
        return Err("当前环境不支持 Web Push（PushManager 不可用）".to_string());
    }
    Ok(pm)
}

async fn get_existing_subscription(pm: &JsValue) -> Result<Option<JsValue>, String> {
    let get_fn = Reflect::get(pm, &JsValue::from_str("getSubscription"))
        .map_err(|e| format!("getSubscription 不可用：{}", js_err_msg(e)))?
        .dyn_into::<Function>()
        .map_err(|_| "getSubscription 不是函数".to_string())?;
    let promise: Promise = get_fn
        .call0(pm)
        .map_err(js_err_msg)?
        .dyn_into()
        .map_err(|_| "getSubscription 未返回 Promise".to_string())?;
    let sub = JsFuture::from(promise).await.map_err(js_err_msg)?;
    if sub.is_null() || sub.is_undefined() {
        Ok(None)
    } else {
        Ok(Some(sub))
    }
}

fn subscription_endpoint(sub: &JsValue) -> Option<String> {
    Reflect::get(sub, &JsValue::from_str("endpoint"))
        .ok()?
        .as_string()
        .filter(|s| !s.is_empty())
}

fn subscription_app_server_key_matches(sub: &JsValue, expected_key: &[u8]) -> bool {
    let Ok(opts) = Reflect::get(sub, &JsValue::from_str("options")) else {
        return false;
    };
    let Ok(key_val) = Reflect::get(&opts, &JsValue::from_str("applicationServerKey")) else {
        return false;
    };
    if let Ok(buf) = key_val.dyn_into::<ArrayBuffer>() {
        let arr = Uint8Array::new(&buf);
        let mut bytes = vec![0u8; arr.length() as usize];
        arr.copy_to(&mut bytes);
        return bytes == expected_key;
    }
    false
}

fn read_key_from_get_key(sub: &JsValue, key_name: &str) -> Option<String> {
    let get_key_fn = Reflect::get(sub, &JsValue::from_str("getKey"))
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
    let val = get_key_fn.call1(sub, &JsValue::from_str(key_name)).ok()?;
    let buf = val.dyn_into::<ArrayBuffer>().ok()?;
    let arr = Uint8Array::new(&buf);
    let mut bytes = vec![0u8; arr.length() as usize];
    arr.copy_to(&mut bytes);
    if bytes.is_empty() {
        None
    } else {
        Some(URL_SAFE_NO_PAD.encode(bytes))
    }
}

fn extract_subscription(sub: &JsValue) -> Result<BrowserPushSubscription, String> {
    let endpoint = subscription_endpoint(sub)
        .ok_or_else(|| "浏览器推送订阅缺少 endpoint".to_string())?;

    let (mut p256dh, mut auth) = (None, None);
    if let Ok(to_json_fn) = Reflect::get(sub, &JsValue::from_str("toJSON"))
        && let Ok(func) = to_json_fn.dyn_into::<Function>()
        && let Ok(json_val) = func.call0(sub)
        && let Ok(keys) = Reflect::get(&json_val, &JsValue::from_str("keys"))
        && !keys.is_null()
        && !keys.is_undefined()
    {
        p256dh = Reflect::get(&keys, &JsValue::from_str("p256dh"))
            .ok()
            .and_then(|v| v.as_string())
            .filter(|s| !s.is_empty());
        auth = Reflect::get(&keys, &JsValue::from_str("auth"))
            .ok()
            .and_then(|v| v.as_string())
            .filter(|s| !s.is_empty());
    }

    let p256dh = p256dh
        .or_else(|| read_key_from_get_key(sub, "p256dh"))
        .ok_or_else(|| "浏览器推送订阅缺少 p256dh 密钥".to_string())?;
    let auth = auth
        .or_else(|| read_key_from_get_key(sub, "auth"))
        .ok_or_else(|| "浏览器推送订阅缺少 auth 密钥".to_string())?;

    Ok(BrowserPushSubscription {
        endpoint,
        p256dh,
        auth,
    })
}

async fn unsubscribe_js_sub(sub: &JsValue) -> Result<bool, String> {
    let unsub_fn = Reflect::get(sub, &JsValue::from_str("unsubscribe"))
        .map_err(|e| format!("unsubscribe 不可用：{}", js_err_msg(e)))?
        .dyn_into::<Function>()
        .map_err(|_| "unsubscribe 不是函数".to_string())?;
    let promise: Promise = unsub_fn
        .call0(sub)
        .map_err(js_err_msg)?
        .dyn_into()
        .map_err(|_| "unsubscribe 未返回 Promise".to_string())?;
    let val = JsFuture::from(promise)
        .await
        .map_err(|e| format!("浏览器退订失败：{}", js_err_msg(e)))?;
    Ok(val.as_bool().unwrap_or(false))
}

async fn subscribe_with_key(pm: &JsValue, key_bytes: &[u8]) -> Result<JsValue, String> {
    let options = Object::new();
    Reflect::set(
        &options,
        &JsValue::from_str("userVisibleOnly"),
        &JsValue::from_bool(true),
    )
    .map_err(js_err_msg)?;
    let key_arr = Uint8Array::from(key_bytes);
    Reflect::set(
        &options,
        &JsValue::from_str("applicationServerKey"),
        key_arr.as_ref(),
    )
    .map_err(js_err_msg)?;

    let sub_fn = Reflect::get(pm, &JsValue::from_str("subscribe"))
        .map_err(js_err_msg)?
        .dyn_into::<Function>()
        .map_err(|_| "pushManager.subscribe 不可用".to_string())?;
    let promise: Promise = sub_fn
        .call1(pm, options.as_ref())
        .map_err(js_err_msg)?
        .dyn_into()
        .map_err(|_| "pushManager.subscribe 未返回 Promise".to_string())?;
    JsFuture::from(promise)
        .await
        .map_err(|e| format!("订阅浏览器推送失败：{}", js_err_msg(e)))
}

/// Inspect the current browser/PWA capability and existing PushSubscription state.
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

    let endpoint = match get_push_manager(&win).await {
        Ok(pm) => get_existing_subscription(&pm)
            .await
            .ok()
            .flatten()
            .and_then(|sub| subscription_endpoint(&sub)),
        Err(_) => None,
    };

    PushSupport::Ready { endpoint }
}

/// Request Notification permission FIRST (preserving iOS Safari user-gesture activation),
/// then subscribe to Web Push using the server's VAPID public key.
pub async fn request_permission_and_subscribe(
    vapid_public_key: &str,
) -> Result<BrowserPushSubscription, String> {
    let win = web_sys::window().ok_or_else(|| "浏览器环境不可用".to_string())?;
    let notif_ctor = notification_ctor(&win)
        .ok_or_else(|| "当前浏览器不支持系统通知，请从主屏幕 PWA 打开".to_string())?;

    // Trigger permission prompt immediately inside click gesture (required on iOS Safari).
    let current_perm = notification_permission(&win).unwrap_or_default();
    if current_perm != "granted" {
        let req_fn = Reflect::get(&notif_ctor, &JsValue::from_str("requestPermission"))
            .map_err(js_err_msg)?
            .dyn_into::<Function>()
            .map_err(|_| "Notification.requestPermission 不可用".to_string())?;
        let promise_val = req_fn.call0(&notif_ctor).map_err(js_err_msg)?;
        let granted = if let Ok(promise) = promise_val.clone().dyn_into::<Promise>() {
            JsFuture::from(promise)
                .await
                .map_err(js_err_msg)?
                .as_string()
                .unwrap_or_default()
        } else {
            promise_val.as_string().unwrap_or_default()
        };
        if granted == "denied" {
            return Err("通知权限已被拒绝，请在系统「设置 → 通知 → oDoT」中允许通知".to_string());
        }
        if granted != "granted" {
            return Err("未授予通知权限，已取消开启".to_string());
        }
    }

    let key_bytes = decode_vapid_public_key(vapid_public_key)?;
    let pm = get_push_manager(&win).await?;

    if let Some(existing) = get_existing_subscription(&pm).await? {
        if subscription_app_server_key_matches(&existing, &key_bytes)
            && let Ok(parsed) = extract_subscription(&existing)
        {
            return Ok(parsed);
        }
        let _ = unsubscribe_js_sub(&existing).await;
    }

    let sub = match subscribe_with_key(&pm, &key_bytes).await {
        Ok(s) => s,
        Err(first_err) => {
            if let Some(stale) = get_existing_subscription(&pm).await.ok().flatten() {
                let _ = unsubscribe_js_sub(&stale).await;
                subscribe_with_key(&pm, &key_bytes).await.map_err(|_| first_err)?
            } else {
                return Err(first_err);
            }
        }
    };

    extract_subscription(&sub)
}

/// Unsubscribe the current browser's PushSubscription if present, propagating errors and `false` results.
pub async fn unsubscribe_browser_push() -> Result<Option<String>, String> {
    let Some(win) = web_sys::window() else {
        return Ok(None);
    };
    let pm = get_push_manager(&win).await?;
    let Some(existing) = get_existing_subscription(&pm).await? else {
        return Ok(None);
    };
    let endpoint = subscription_endpoint(&existing);
    let ok = unsubscribe_js_sub(&existing).await?;
    if !ok {
        return Err("浏览器拒绝取消当前推送订阅".to_string());
    }
    Ok(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_valid_vapid_public_key_and_rejects_bad_length() {
        let valid = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
        let bytes = decode_vapid_public_key(valid).unwrap();
        assert_eq!(bytes.len(), 65);
        assert_eq!(bytes[0], 0x04);

        assert!(decode_vapid_public_key("too-short").is_err());
    }
}
