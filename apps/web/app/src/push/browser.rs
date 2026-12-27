use js_sys::{Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

pub(crate) fn js_err_msg(err: JsValue) -> String {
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

/// Reuse an existing `/sw.js` registration if already registered at startup (`index.html`),
/// otherwise register `/sw.js` and propagate any registration error instead of hanging forever
/// on `serviceWorker.ready`.
pub(crate) async fn ensure_sw_registration(win: &web_sys::Window) -> Result<JsValue, String> {
    let nav = win.navigator();
    let sw = Reflect::get(nav.as_ref(), &JsValue::from_str("serviceWorker"))
        .map_err(|e| format!("无法访问 Service Worker：{}", js_err_msg(e)))?;
    if sw.is_undefined() || sw.is_null() {
        return Err("当前浏览器不支持 Service Worker".to_string());
    }

    let mut existing_reg: Option<JsValue> = None;
    if let Ok(get_reg_val) = Reflect::get(&sw, &JsValue::from_str("getRegistration"))
        && let Ok(get_reg_fn) = get_reg_val.dyn_into::<Function>()
        && let Ok(promise_val) = get_reg_fn.call1(&sw, &JsValue::from_str("/"))
        && let Ok(promise) = promise_val.dyn_into::<Promise>()
        && let Ok(reg) = JsFuture::from(promise).await
        && !reg.is_null()
        && !reg.is_undefined()
    {
        existing_reg = Some(reg);
    }

    if existing_reg.is_none() {
        let reg_fn = Reflect::get(&sw, &JsValue::from_str("register"))
            .map_err(|e| format!("无法访问 serviceWorker.register：{}", js_err_msg(e)))?
            .dyn_into::<Function>()
            .map_err(|_| "serviceWorker.register 不可用".to_string())?;
        let promise: Promise = reg_fn
            .call1(&sw, &JsValue::from_str("/sw.js"))
            .map_err(|e| format!("Service Worker 注册调用失败：{}", js_err_msg(e)))?
            .dyn_into()
            .map_err(|_| "serviceWorker.register 未返回 Promise".to_string())?;
        JsFuture::from(promise)
            .await
            .map_err(|e| format!("Service Worker 注册失败：{}", js_err_msg(e)))?;
    }

    let ready_val = Reflect::get(&sw, &JsValue::from_str("ready"))
        .map_err(|e| format!("等待 Service Worker 就绪失败：{}", js_err_msg(e)))?;
    let ready_promise = ready_val
        .dyn_into::<Promise>()
        .map_err(|_| "Service Worker ready 状态异常".to_string())?;
    JsFuture::from(ready_promise)
        .await
        .map_err(|e| format!("Service Worker 就绪失败：{}", js_err_msg(e)))
}

pub(crate) async fn get_push_manager(win: &web_sys::Window) -> Result<JsValue, String> {
    let reg = ensure_sw_registration(win).await?;
    let pm = Reflect::get(&reg, &JsValue::from_str("pushManager"))
        .map_err(|e| format!("无法访问 PushManager：{}", js_err_msg(e)))?;
    if pm.is_undefined() || pm.is_null() {
        return Err("当前环境不支持 Web Push（PushManager 不可用）".to_string());
    }
    Ok(pm)
}

pub(crate) async fn get_existing_subscription(pm: &JsValue) -> Result<Option<JsValue>, String> {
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

pub(crate) async fn unsubscribe_js_sub(sub: &JsValue) -> Result<bool, String> {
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

pub(crate) async fn subscribe_with_key(pm: &JsValue, key_bytes: &[u8]) -> Result<JsValue, String> {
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
