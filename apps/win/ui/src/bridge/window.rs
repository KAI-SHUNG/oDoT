use crate::bridge::invoke::get_prop;
use wasm_bindgen::JsCast;

/// Read current Tauri WebviewWindow label (`island` or `main`).
pub fn current_window_label() -> String {
    if let Some(win) = web_sys::window() {
        if let Ok(tauri) = get_prop(&win, "__TAURI__")
            && let Ok(ww) = get_prop(&tauri, "webviewWindow")
            && let Ok(getter) = get_prop(&ww, "getCurrentWebviewWindow")
            && let Ok(func) = getter.dyn_into::<js_sys::Function>()
            && let Ok(cur) = func.call0(&ww)
            && let Ok(label) = get_prop(&cur, "label")
            && let Some(s) = label.as_string()
        {
            return s;
        }
        if let Ok(search) = win.location().search()
            && search.contains("window=main")
        {
            return "main".into();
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
