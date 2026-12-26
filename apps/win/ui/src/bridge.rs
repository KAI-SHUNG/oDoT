use protocol::{CivilDate, Item, ItemId, MoveTarget, NewItem, PatchItem, SessionInfo, TzName};
use ui::UiError;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnStatus {
    Online,
    Syncing,
    Offline,
    LoggedOut,
}

fn default_week_start() -> u8 {
    1
}

#[derive(Debug, Clone, Deserialize)]
pub struct StoreSnapshotDto {
    pub items: Vec<Item>,
    pub rev: u64,
    pub today: CivilDate,
    pub tz: TzName,
    #[serde(default = "default_week_start")]
    pub week_start: u8,
    pub conn: ConnStatus,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StoreDeltaDto {
    pub upserted: Vec<Item>,
    pub rev: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthStatusDto {
    pub logged_in: bool,
    pub server_url: String,
    pub web_base_url: Option<String>,
    pub device_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HistoryActionResultDto {
    pub applied: bool,
    pub summary: Option<String>,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IslandSettingsDto {
    #[serde(default = "default_monitor")]
    pub monitor: serde_json::Value,
    #[serde(default = "default_top_margin")]
    pub top_margin: i32,
    pub offset_x: i32,
    pub position_locked: bool,
    pub collapsed_width: u32,
    pub collapsed_height: u32,
    pub expanded_width: u32,
    #[serde(default = "default_max_ratio")]
    pub expanded_max_height_ratio: f64,
    pub glass_alpha: f64,
    pub glass_veil_alpha: f64,
    #[serde(default = "default_backdrop")]
    pub backdrop: String,
    #[serde(default = "default_true")]
    pub hide_on_fullscreen: bool,
}

fn default_monitor() -> serde_json::Value {
    serde_json::Value::String("primary".into())
}
fn default_top_margin() -> i32 {
    4
}
fn default_max_ratio() -> f64 {
    0.65
}
fn default_backdrop() -> String {
    "none".into()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MainWindowSettingsDto {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySettingsDto {
    pub island_toggle: String,
    pub main_toggle: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifySettingsDto {
    pub toast: bool,
    pub sound: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupSettingsDto {
    pub autostart: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalSettingsDto {
    pub server_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_base_url: Option<String>,
    pub device_name: String,
    pub theme: String,
    pub island: IslandSettingsDto,
    pub main_window: MainWindowSettingsDto,
    pub hotkeys: HotkeySettingsDto,
    pub notify: NotifySettingsDto,
    pub startup: StartupSettingsDto,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HotkeyTestResultDto {
    pub normalized: String,
}

#[derive(Debug, Deserialize)]
struct IpcErrorPayload {
    code: String,
    message: String,
    #[serde(default)]
    current_item: Option<Box<Item>>,
    #[serde(default)]
    retry_after_secs: Option<u64>,
}

fn map_js_err(val: JsValue) -> UiError {
    if let Ok(json_str) = js_sys::JSON::stringify(&val) {
        let s = json_str.as_string().unwrap_or_default();
        if let Ok(parsed) = serde_json::from_str::<IpcErrorPayload>(&s) {
            return match parsed.code.as_str() {
                "unauthorized" => UiError::Unauthorized,
                "not_found" => UiError::NotFound,
                "version_mismatch" => match parsed.current_item {
                    Some(item) => UiError::VersionMismatch(item),
                    None => UiError::Message(parsed.message),
                },
                "rate_limited" => UiError::RateLimited(parsed.retry_after_secs.unwrap_or(60)),
                "network_error" => UiError::Network(parsed.message),
                _ => UiError::Message(parsed.message),
            };
        }
        return UiError::Message(s.trim_matches('"').to_string());
    }
    UiError::Message("IPC 调用失败".into())
}

fn get_prop(obj: &JsValue, key: &str) -> Result<JsValue, UiError> {
    js_sys::Reflect::get(obj, &JsValue::from_str(key))
        .map_err(|_| UiError::Message(format!("缺少属性 {key}")))
}

/// Call a Tauri 2 IPC command via `window.__TAURI__.core.invoke`.
pub async fn invoke<A: Serialize, R: DeserializeOwned>(cmd: &str, args: &A) -> Result<R, UiError> {
    let win = web_sys::window().ok_or_else(|| UiError::Message("no window".into()))?;
    let tauri = get_prop(&win, "__TAURI__")?;
    let core = get_prop(&tauri, "core")?;
    let invoke_fn = get_prop(&core, "invoke")?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| UiError::Message("Tauri invoke 不可用".into()))?;

    let args_json =
        serde_json::to_string(args).map_err(|e| UiError::Message(e.to_string()))?;
    let js_args = js_sys::JSON::parse(&args_json).map_err(map_js_err)?;

    let promise = invoke_fn
        .call2(&core, &JsValue::from_str(cmd), &js_args)
        .map_err(map_js_err)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| UiError::Message("invoke 未返回 Promise".into()))?;

    let res = JsFuture::from(promise).await.map_err(map_js_err)?;
    if res.is_undefined() || res.is_null() {
        return serde_json::from_str("null").map_err(|e| UiError::Message(e.to_string()));
    }
    let out_json = js_sys::JSON::stringify(&res)
        .map_err(map_js_err)?
        .as_string()
        .unwrap_or_else(|| "null".into());
    serde_json::from_str(&out_json).map_err(|e| UiError::Message(e.to_string()))
}

pub async fn invoke_unit<A: Serialize>(cmd: &str, args: &A) -> Result<(), UiError> {
    let _: serde_json::Value = invoke(cmd, args).await.unwrap_or(serde_json::Value::Null);
    Ok(())
}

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

/// Read current Tauri WebviewWindow label (`island` or `main`).
pub fn current_window_label() -> String {
    if let Some(win) = web_sys::window() {
        if let Ok(tauri) = get_prop(&win, "__TAURI__") {
            if let Ok(ww) = get_prop(&tauri, "webviewWindow") {
                if let Ok(getter) = get_prop(&ww, "getCurrentWebviewWindow") {
                    if let Ok(func) = getter.dyn_into::<js_sys::Function>() {
                        if let Ok(cur) = func.call0(&ww) {
                            if let Ok(label) = get_prop(&cur, "label") {
                                if let Some(s) = label.as_string() {
                                    return s;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Ok(search) = win.location().search() {
            if search.contains("window=main") {
                return "main".into();
            }
        }
    }
    "island".into()
}

/// Toggle `.density-compact` on `<html>` (enabled only for `island`, removed for `main`
/// so the desktop main window renders solid desktop cards from `tokens.css`).
pub fn set_document_compact(compact: bool) {
    let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    else {
        return;
    };
    let list = root.class_list();
    if compact {
        let _ = list.add_1("density-compact");
    } else {
        let _ = list.remove_1("density-compact");
    }
}

/// Set or clear `data-surface` on `<html>` (e.g., `"plain"` for Done / All / Trash flat views).
pub fn set_page_surface(surface: Option<&str>) {
    let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    else {
        return;
    };
    match surface {
        Some(value) => {
            let _ = root.set_attribute("data-surface", value);
        }
        None => {
            let _ = root.remove_attribute("data-surface");
        }
    }
}

pub fn apply_theme_and_glass(settings: &LocalSettingsDto) {
    let Some(win) = web_sys::window() else { return };
    let Some(doc) = win.document() else { return };
    let Some(root) = doc.document_element() else { return };

    match settings.theme.as_str() {
        "light" | "dark" => {
            let _ = root.set_attribute("data-theme", &settings.theme);
        }
        _ => {
            let _ = root.remove_attribute("data-theme");
        }
    }

    if let Ok(el) = root.dyn_into::<web_sys::HtmlElement>() {
        let style = el.style();
        let a = settings.island.glass_alpha.clamp(0.32, 0.76);
        let dark = settings.theme == "dark"
            || (settings.theme == "system" && prefers_dark(&win));
        // Collapsed pill stays ultra-translucent (~35-42%) to avoid blocking content;
        // expanded island smoothly lifts opacity (~80-82%) for effortless reading over busy screens.
        let (pill_a, exp_a, veil_pill, veil_exp) = if dark {
            (
                (a * 0.65).clamp(0.20, 0.50),
                (a + 0.32).clamp(0.68, 0.90),
                (settings.island.glass_veil_alpha * 0.50).clamp(0.04, 0.14),
                (settings.island.glass_veil_alpha * 0.65).clamp(0.06, 0.18),
            )
        } else {
            (
                (a * 0.52).clamp(0.16, 0.44),
                (a + 0.28).clamp(0.64, 0.88),
                settings.island.glass_veil_alpha.clamp(0.06, 0.28),
                (settings.island.glass_veil_alpha + 0.08).clamp(0.14, 0.34),
            )
        };
        let _ = style.set_property("--island-pill-a", &format!("{pill_a:.3}"));
        let _ = style.set_property("--island-exp-a", &format!("{exp_a:.3}"));
        let _ = style.set_property("--glass-veil-a", &format!("{veil_pill:.3}"));
        let _ = style.set_property("--glass-veil-exp-a", &format!("{veil_exp:.3}"));
        let _ = style.set_property(
            "--glass-veil",
            &format!("rgba(255, 255, 255, {veil_pill:.3})"),
        );
        let _ = style.set_property(
            "--island-pill-w",
            &format!("{}px", settings.island.collapsed_width),
        );
        let _ = style.set_property(
            "--island-pill-h",
            &format!("{}px", settings.island.collapsed_height),
        );
        let _ = style.set_property(
            "--island-exp-w",
            &format!("{}px", settings.island.expanded_width),
        );
    }
}

fn prefers_dark(win: &web_sys::Window) -> bool {
    win.match_media("(prefers-color-scheme: dark)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}

// ---- Typed IPC convenience wrappers ----

#[derive(Serialize)]
struct Empty {}

#[derive(Serialize)]
struct ArgsWrap<T: Serialize> {
    args: T,
}

#[derive(Serialize)]
struct IdPayload {
    id: ItemId,
}

pub async fn fetch_snapshot() -> Result<StoreSnapshotDto, UiError> {
    invoke("store_snapshot", &Empty {}).await
}

async fn sleep_ms(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(win) = web_sys::window() {
            let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        } else {
            let _ = resolve.call0(&JsValue::NULL);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// Fetch initial store snapshot with bounded retries so transient WebView2 bridge startup
/// timing never leaves the Island or Main window stuck empty.
pub async fn fetch_snapshot_with_retry() -> Result<StoreSnapshotDto, UiError> {
    let mut last_err = UiError::Message("snapshot unavailable".into());
    for delay in [0, 120, 350] {
        if delay > 0 {
            sleep_ms(delay).await;
        }
        match fetch_snapshot().await {
            Ok(snap) => return Ok(snap),
            Err(err) => last_err = err,
        }
    }
    Err(last_err)
}

pub async fn fetch_settings() -> Result<LocalSettingsDto, UiError> {
    invoke("local_settings_get", &Empty {}).await
}

pub async fn save_settings(settings: LocalSettingsDto) -> Result<LocalSettingsDto, UiError> {
    #[derive(Serialize)]
    struct P {
        settings: LocalSettingsDto,
    }
    invoke("local_settings_set", &P { settings }).await
}

pub async fn hotkey_record_test(
    accelerator: String,
    for_action: Option<&'static str>,
) -> Result<HotkeyTestResultDto, UiError> {
    #[derive(Serialize)]
    struct P {
        accelerator: String,
        for_action: Option<&'static str>,
    }
    invoke(
        "hotkey_record_test",
        &ArgsWrap {
            args: P {
                accelerator,
                for_action,
            },
        },
    )
    .await
}

pub async fn fetch_auth_status() -> Result<AuthStatusDto, UiError> {
    invoke("auth_status", &Empty {}).await
}

pub async fn login(
    server_url: String,
    password: String,
    device_name: String,
) -> Result<SessionInfo, UiError> {
    #[derive(Serialize)]
    struct P {
        server_url: String,
        password: String,
        device_name: String,
    }
    invoke(
        "auth_login",
        &ArgsWrap {
            args: P {
                server_url,
                password,
                device_name,
            },
        },
    )
    .await
}

pub async fn logout() -> Result<(), UiError> {
    invoke_unit("auth_logout", &Empty {}).await
}

pub async fn item_get(id: ItemId) -> Result<Item, UiError> {
    invoke("item_get", &ArgsWrap { args: IdPayload { id } }).await
}

pub async fn item_create(input: NewItem) -> Result<Item, UiError> {
    #[derive(Serialize)]
    struct P {
        input: NewItem,
    }
    invoke("item_create", &P { input }).await
}

pub async fn item_quick(text: String, default_today: bool) -> Result<Item, UiError> {
    #[derive(Serialize)]
    struct P {
        text: String,
        default_today: bool,
    }
    invoke(
        "item_quick",
        &ArgsWrap {
            args: P {
                text,
                default_today,
            },
        },
    )
    .await
}

pub async fn item_update(id: ItemId, patch: PatchItem, version: Option<u32>) -> Result<Item, UiError> {
    #[derive(Serialize)]
    struct P {
        id: ItemId,
        patch: PatchItem,
        version: Option<u32>,
    }
    invoke(
        "item_update",
        &ArgsWrap {
            args: P { id, patch, version },
        },
    )
    .await
}

pub async fn item_complete(id: ItemId) -> Result<Item, UiError> {
    invoke("item_complete", &ArgsWrap { args: IdPayload { id } }).await
}

pub async fn item_reopen(id: ItemId) -> Result<Item, UiError> {
    invoke("item_reopen", &ArgsWrap { args: IdPayload { id } }).await
}

pub async fn item_delete(id: ItemId) -> Result<Item, UiError> {
    invoke("item_delete", &ArgsWrap { args: IdPayload { id } }).await
}

pub async fn item_restore(id: ItemId) -> Result<Item, UiError> {
    invoke("item_restore", &ArgsWrap { args: IdPayload { id } }).await
}

pub async fn item_move(id: ItemId, target: MoveTarget) -> Result<Item, UiError> {
    #[derive(Serialize)]
    struct P {
        id: ItemId,
        after_id: Option<ItemId>,
        before_id: Option<ItemId>,
    }
    let (after_id, before_id) = match target {
        MoveTarget::AfterId(a) => (Some(a), None),
        MoveTarget::BeforeId(b) => (None, Some(b)),
    };
    invoke(
        "item_move",
        &ArgsWrap {
            args: P {
                id,
                after_id,
                before_id,
            },
        },
    )
    .await
}

pub async fn history_undo() -> Result<HistoryActionResultDto, UiError> {
    invoke("history_undo", &Empty {}).await
}

pub async fn history_redo() -> Result<HistoryActionResultDto, UiError> {
    invoke("history_redo", &Empty {}).await
}

pub async fn island_expand() {
    let _ = invoke_unit("island_expand", &Empty {}).await;
}

pub async fn island_collapse() {
    let _ = invoke_unit("island_collapse", &Empty {}).await;
}

pub async fn island_blur() {
    let _ = invoke_unit("island_blur", &Empty {}).await;
}

pub async fn island_collapsed() {
    let _ = invoke_unit("island_collapsed", &Empty {}).await;
}

pub async fn island_set_expanded_height(height: u32) {
    #[derive(Serialize)]
    struct P {
        height: u32,
    }
    let _ = invoke_unit(
        "island_set_expanded_height",
        &ArgsWrap {
            args: P { height },
        },
    )
    .await;
}

pub async fn island_set_composing(composing: bool) {
    #[derive(Serialize)]
    struct P {
        composing: bool,
    }
    let _ = invoke_unit("island_set_composing", &ArgsWrap { args: P { composing } }).await;
}

#[derive(Deserialize)]
struct DragOffsetDto {
    offset_x: i32,
}

pub async fn island_drag_move(offset_x: i32) -> Option<i32> {
    #[derive(Serialize)]
    struct P {
        offset_x: i32,
    }
    invoke::<_, DragOffsetDto>("island_drag_move", &ArgsWrap { args: P { offset_x } })
        .await
        .ok()
        .map(|r| r.offset_x)
}

pub async fn island_drag_end(offset_x: i32) -> Option<i32> {
    #[derive(Serialize)]
    struct P {
        offset_x: i32,
    }
    invoke::<_, DragOffsetDto>("island_drag_end", &ArgsWrap { args: P { offset_x } })
        .await
        .ok()
        .map(|r| r.offset_x)
}
