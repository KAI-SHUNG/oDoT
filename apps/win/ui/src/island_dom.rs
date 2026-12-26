use crate::keymap::{Key, KeyChord};
use wasm_bindgen::JsCast;

/// Convert a browser `KeyboardEvent` into a pure `KeyChord` for `keymap::resolve_island_key`.
pub fn keyboard_event_to_chord(ev: &web_sys::KeyboardEvent) -> Option<KeyChord> {
    let key = match ev.key().as_str() {
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        " " | "Spacebar" => Key::Space,
        "Tab" => Key::Tab,
        "Delete" => Key::Delete,
        "ArrowUp" => Key::ArrowUp,
        "ArrowDown" => Key::ArrowDown,
        "Home" => Key::Home,
        "End" => Key::End,
        s => {
            let mut chars = s.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Char(ch)
        }
    };
    Some(KeyChord {
        key,
        ctrl: ev.ctrl_key(),
        shift: ev.shift_key(),
        alt: ev.alt_key(),
        meta: ev.meta_key(),
        repeat: ev.repeat(),
    })
}

/// True when the event target is a text editing element (`INPUT`, `TEXTAREA`, `SELECT`, or
/// `contenteditable`) so global shortcuts do not hijack native Ctrl+Z / arrow keys.
pub fn is_text_input_target(ev: &web_sys::KeyboardEvent) -> bool {
    let Some(target) = ev.target() else {
        return false;
    };
    let Ok(el) = target.dyn_into::<web_sys::Element>() else {
        return false;
    };
    let tag = el.tag_name();
    if tag.eq_ignore_ascii_case("INPUT")
        || tag.eq_ignore_ascii_case("TEXTAREA")
        || tag.eq_ignore_ascii_case("SELECT")
    {
        return true;
    }
    el.get_attribute("contenteditable")
        .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"))
}

/// Format current local wall-clock `HH:MM` via JS `Date` (works cleanly inside WebView2).
pub fn current_local_hm() -> String {
    let now = js_sys::Date::new_0();
    format!("{:02}:{:02}", now.get_hours(), now.get_minutes())
}

/// Focus an `<input>` by DOM id and move the caret to the end.
pub fn focus_input_by_id(id: &str, select_all: bool) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Some(el) = doc.get_element_by_id(id) else {
        return;
    };
    if let Ok(input) = el.dyn_into::<web_sys::HtmlInputElement>() {
        let _ = input.focus();
        if select_all {
            input.select();
        } else {
            let len = input.value().encode_utf16().count() as u32;
            let _ = input.set_selection_range(len, len);
        }
    }
}

/// Focus a focusable container (used when moving keyboard focus from input to list).
pub fn focus_element_by_id(id: &str) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Some(el) = doc.get_element_by_id(id) else {
        return;
    };
    if let Ok(html) = el.dyn_into::<web_sys::HtmlElement>() {
        let _ = html.focus();
    }
}

/// Measure expanded island content height, update CSS `--island-exp-h`, and notify Rust core
/// so the native Win32 rounded clip region hugs the exact card height.
pub fn sync_island_expanded_height() {
    if let Some(h) = sync_expanded_height("island-exp-inner", "island-surface") {
        wasm_bindgen_futures::spawn_local(crate::bridge::island_set_expanded_height(h));
    }
}
pub fn sync_expanded_height(content_id: &str, surface_id: &str) -> Option<u32> {
    let doc = web_sys::window().and_then(|w| w.document())?;
    let content = doc.get_element_by_id(content_id)?;
    let surface = doc.get_element_by_id(surface_id)?;
    let h = content.scroll_height().clamp(112, 540) as u32;
    if let Ok(html) = surface.dyn_into::<web_sys::HtmlElement>() {
        let _ = html
            .style()
            .set_property("--island-exp-h", &format!("{h}px"));
    }
    Some(h)
}

/// Schedule a one-shot timer in milliseconds (used for collapse fallback & toast dismissal).
pub fn set_timeout_ms(ms: i32, f: impl FnOnce() + 'static) {
    let Some(win) = web_sys::window() else { return };
    let cb = wasm_bindgen::closure::Closure::once(f);
    let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(
        cb.as_ref().unchecked_ref(),
        ms,
    );
    cb.forget();
}

/// Register a `window.addEventListener("blur", ...)` listener as a reliable backup
/// for click-outside collapse inside WebView2.
pub fn listen_window_blur(f: impl Fn() + 'static) {
    let Some(win) = web_sys::window() else { return };
    let cb = wasm_bindgen::closure::Closure::<dyn Fn()>::new(f);
    let _ = win.add_event_listener_with_callback("blur", cb.as_ref().unchecked_ref());
    cb.forget();
}

/// Capture / release pointer events on `#island-surface` for smooth horizontal dragging.
pub fn set_surface_pointer_capture(pointer_id: i32, capture: bool) {
    let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("island-surface"))
    else {
        return;
    };
    if capture {
        let _ = el.set_pointer_capture(pointer_id);
    } else {
        let _ = el.release_pointer_capture(pointer_id);
    }
}

/// Schedule a repeating interval in milliseconds (used to refresh the pill clock).
pub fn set_interval_ms(ms: i32, f: impl Fn() + 'static) {
    let Some(win) = web_sys::window() else { return };
    let cb = wasm_bindgen::closure::Closure::<dyn Fn()>::new(f);
    let _ = win.set_interval_with_callback_and_timeout_and_arguments_0(
        cb.as_ref().unchecked_ref(),
        ms,
    );
    cb.forget();
}
