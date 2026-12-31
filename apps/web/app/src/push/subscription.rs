use crate::push::browser::{
    get_existing_subscription, get_push_manager, js_err_msg, subscribe_with_key,
    unsubscribe_js_sub,
};
use crate::push::support::{notification_ctor, notification_permission};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use js_sys::{ArrayBuffer, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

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

pub(crate) fn subscription_endpoint(sub: &JsValue) -> Option<String> {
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

/// Read an already-active browser subscription if its `applicationServerKey` matches
/// `vapid_public_key`, allowing retry-registration without re-subscribing.
pub async fn current_browser_subscription(
    vapid_public_key: &str,
) -> Result<Option<BrowserPushSubscription>, String> {
    let Some(win) = web_sys::window() else {
        return Ok(None);
    };
    let key_bytes = decode_vapid_public_key(vapid_public_key)?;
    let pm = get_push_manager(&win).await?;
    let Some(existing) = get_existing_subscription(&pm).await? else {
        return Ok(None);
    };
    if subscription_app_server_key_matches(&existing, &key_bytes) {
        return extract_subscription(&existing).map(Some);
    }
    Ok(None)
}

/// Request Notification permission FIRST (preserving iOS Safari user-gesture activation),
/// then reuse or create a Web Push subscription using the pre-fetched VAPID public key.
/// When `force_resubscribe` is true (e.g. server reported HTTP 410 Gone), unsubscribes the
/// stale browser subscription before requesting a fresh endpoint.
pub async fn request_permission_and_subscribe(
    vapid_public_key: &str,
    force_resubscribe: bool,
) -> Result<BrowserPushSubscription, String> {
    let win = web_sys::window().ok_or_else(|| "浏览器环境不可用".to_string())?;
    let notif_ctor = notification_ctor(&win)
        .ok_or_else(|| "当前浏览器不支持系统通知，请从主屏幕 PWA 打开".to_string())?;

    // Trigger permission prompt synchronously inside the user click gesture (required on iOS).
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
        if !force_resubscribe
            && subscription_app_server_key_matches(&existing, &key_bytes)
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
                subscribe_with_key(&pm, &key_bytes)
                    .await
                    .map_err(|_| first_err)?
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
