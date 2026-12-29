use protocol::{Item, ItemId, MoveTarget, NewItem, PatchItem, SessionInfo};
use serde::{Serialize, de::DeserializeOwned};
use ui::UiError;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use desktop_ipc_types::{
    AuthStatus, ComposingArgs, ConnectServerArgs, ConnectServerResult, DragOffsetPayload,
    ExpandedHeightArgs, HistoryActionResult, HotkeyAction, HotkeyTestArgs, HotkeyTestResult,
    IdArgs, IgnoreUpdateArgs, ImportBackupArgs, ImportBackupResult, IpcError, LocalMigrationMode,
    LocalSettings, LoginArgs, MoveArgs, OpenUrlArgs, PillWidthArgs, PlatformCapabilities,
    QuickArgs, StoreSnapshot, UpdateArgs, UpdateCheckResult,
};

pub(crate) fn get_prop(obj: &JsValue, key: &str) -> Result<JsValue, UiError> {
    js_sys::Reflect::get(obj, &JsValue::from_str(key))
        .map_err(|_| UiError::Message(format!("缺少属性 {key}")))
}

/// Pure JSON-to-`UiError` mapper shared by `invoke` and unit tests.
pub fn parse_ipc_error_json(raw: &str) -> UiError {
    if let Ok(parsed) = serde_json::from_str::<IpcError>(raw) {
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
    UiError::Message(raw.trim_matches('"').to_string())
}

fn map_js_err(val: JsValue) -> UiError {
    if let Ok(json_str) = js_sys::JSON::stringify(&val) {
        let s = json_str.as_string().unwrap_or_default();
        return parse_ipc_error_json(&s);
    }
    UiError::Message("IPC 调用失败".into())
}

/// Call a Tauri 2 IPC command via `window.__TAURI__.core.invoke`.
pub async fn invoke<A: Serialize, R: DeserializeOwned>(cmd: &str, args: &A) -> Result<R, UiError> {
    let win = web_sys::window().ok_or_else(|| UiError::Message("no window".into()))?;
    let tauri = get_prop(&win, "__TAURI__")?;
    let core = get_prop(&tauri, "core")?;
    let invoke_fn = get_prop(&core, "invoke")?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| UiError::Message("Tauri invoke 不可用".into()))?;

    let args_json = serde_json::to_string(args).map_err(|e| UiError::Message(e.to_string()))?;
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

/// Call a Tauri 2 IPC command returning `()` and propagate any IPC error cleanly.
pub async fn invoke_unit<A: Serialize>(cmd: &str, args: &A) -> Result<(), UiError> {
    let _: serde_json::Value = invoke(cmd, args).await?;
    Ok(())
}

// ---- Typed IPC convenience wrappers ----

#[derive(Serialize)]
struct Empty {}

#[derive(Serialize)]
struct ArgsWrap<T: Serialize> {
    args: T,
}

pub async fn fetch_snapshot() -> Result<StoreSnapshot, UiError> {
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
pub async fn fetch_snapshot_with_retry() -> Result<StoreSnapshot, UiError> {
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

pub async fn fetch_platform_capabilities() -> Result<PlatformCapabilities, UiError> {
    invoke("platform_capabilities", &Empty {}).await
}

pub async fn app_check_update() -> Result<UpdateCheckResult, UiError> {
    invoke("app_check_update", &Empty {}).await
}

pub async fn app_cached_update() -> Result<Option<UpdateCheckResult>, UiError> {
    invoke("app_cached_update", &Empty {}).await
}

pub async fn app_ignore_update(version: String) -> Result<LocalSettings, UiError> {
    invoke(
        "app_ignore_update",
        &ArgsWrap {
            args: IgnoreUpdateArgs { version },
        },
    )
    .await
}

pub async fn app_open_external_url(url: String) -> Result<(), UiError> {
    invoke_unit("app_open_external_url", &ArgsWrap { args: OpenUrlArgs { url } }).await
}

pub async fn fetch_settings() -> Result<LocalSettings, UiError> {
    invoke("local_settings_get", &Empty {}).await
}

pub async fn save_settings(settings: LocalSettings) -> Result<LocalSettings, UiError> {
    #[derive(Serialize)]
    struct P {
        settings: LocalSettings,
    }
    invoke("local_settings_set", &P { settings }).await
}

pub async fn hotkey_record_test(
    accelerator: String,
    for_action: Option<HotkeyAction>,
) -> Result<HotkeyTestResult, UiError> {
    invoke(
        "hotkey_record_test",
        &ArgsWrap {
            args: HotkeyTestArgs {
                accelerator,
                for_action,
            },
        },
    )
    .await
}

pub async fn fetch_auth_status() -> Result<AuthStatus, UiError> {
    invoke("auth_status", &Empty {}).await
}

pub async fn enter_local_mode() -> Result<StoreSnapshot, UiError> {
    invoke("auth_enter_local", &Empty {}).await
}

pub async fn connect_server(
    server_url: String,
    password: String,
    device_name: String,
    migration: LocalMigrationMode,
) -> Result<ConnectServerResult, UiError> {
    invoke(
        "auth_connect_server",
        &ArgsWrap {
            args: ConnectServerArgs {
                server_url,
                password,
                device_name,
                migration,
            },
        },
    )
    .await
}

pub async fn export_local_backup() -> Result<String, UiError> {
    invoke("local_backup_export", &Empty {}).await
}

pub async fn import_local_backup(json: String) -> Result<ImportBackupResult, UiError> {
    invoke(
        "local_backup_import",
        &ArgsWrap {
            args: ImportBackupArgs { json },
        },
    )
    .await
}

pub async fn login(
    server_url: String,
    password: String,
    device_name: String,
) -> Result<SessionInfo, UiError> {
    invoke(
        "auth_login",
        &ArgsWrap {
            args: LoginArgs {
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
    invoke("item_get", &ArgsWrap { args: IdArgs { id } }).await
}

pub async fn item_create(input: NewItem) -> Result<Item, UiError> {
    #[derive(Serialize)]
    struct P {
        input: NewItem,
    }
    invoke("item_create", &P { input }).await
}

pub async fn item_quick(text: String, default_today: bool) -> Result<Item, UiError> {
    invoke(
        "item_quick",
        &ArgsWrap {
            args: QuickArgs {
                text,
                default_today,
            },
        },
    )
    .await
}

pub async fn item_update(id: ItemId, patch: PatchItem, version: Option<u32>) -> Result<Item, UiError> {
    invoke(
        "item_update",
        &ArgsWrap {
            args: UpdateArgs { id, patch, version },
        },
    )
    .await
}

pub async fn item_complete(id: ItemId) -> Result<Item, UiError> {
    invoke("item_complete", &ArgsWrap { args: IdArgs { id } }).await
}

pub async fn item_reopen(id: ItemId) -> Result<Item, UiError> {
    invoke("item_reopen", &ArgsWrap { args: IdArgs { id } }).await
}

pub async fn item_delete(id: ItemId) -> Result<Item, UiError> {
    invoke("item_delete", &ArgsWrap { args: IdArgs { id } }).await
}

pub async fn item_restore(id: ItemId) -> Result<Item, UiError> {
    invoke("item_restore", &ArgsWrap { args: IdArgs { id } }).await
}

pub async fn item_move(id: ItemId, target: MoveTarget) -> Result<Item, UiError> {
    let (after_id, before_id) = match target {
        MoveTarget::AfterId(a) => (Some(a), None),
        MoveTarget::BeforeId(b) => (None, Some(b)),
    };
    invoke(
        "item_move",
        &ArgsWrap {
            args: MoveArgs {
                id,
                after_id,
                before_id,
            },
        },
    )
    .await
}

pub async fn history_undo() -> Result<HistoryActionResult, UiError> {
    invoke("history_undo", &Empty {}).await
}

pub async fn history_redo() -> Result<HistoryActionResult, UiError> {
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
    let _ = invoke_unit(
        "island_set_expanded_height",
        &ArgsWrap {
            args: ExpandedHeightArgs { height },
        },
    )
    .await;
}

pub async fn island_set_pill_width(width: Option<u32>) {
    let _ = invoke_unit(
        "island_set_pill_width",
        &ArgsWrap {
            args: PillWidthArgs { width },
        },
    )
    .await;
}

pub async fn island_set_composing(composing: bool) {
    let _ = invoke_unit(
        "island_set_composing",
        &ArgsWrap {
            args: ComposingArgs { composing },
        },
    )
    .await;
}

pub async fn island_drag_move(offset_x: i32) -> Option<i32> {
    invoke::<_, DragOffsetPayload>(
        "island_drag_move",
        &ArgsWrap {
            args: DragOffsetPayload { offset_x },
        },
    )
    .await
    .ok()
    .map(|r| r.offset_x)
}

pub async fn island_drag_end(offset_x: i32) -> Option<i32> {
    invoke::<_, DragOffsetPayload>(
        "island_drag_end",
        &ArgsWrap {
            args: DragOffsetPayload { offset_x },
        },
    )
    .await
    .ok()
    .map(|r| r.offset_x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_structured_ipc_errors_preserving_rate_limit_and_codes() {
        let rate_err = parse_ipc_error_json(
            r#"{"code":"rate_limited","message":"too fast","retry_after_secs":45}"#,
        );
        assert!(matches!(rate_err, UiError::RateLimited(45)));

        let unauth = parse_ipc_error_json(r#"{"code":"unauthorized","message":"expired"}"#);
        assert!(matches!(unauth, UiError::Unauthorized));

        let storage = parse_ipc_error_json(r#"{"code":"storage_error","message":"disk full"}"#);
        assert_eq!(storage.to_string(), "disk full");
    }
}
