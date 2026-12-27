//! Dynamic runtime loader for `libgtk-layer-shell.so.0` on Linux Wayland compositors
//! supporting `zwlr_layer_shell_v1` (KDE Plasma 6 / KWin, Hyprland, Sway, River, Niri, COSMIC).
//!
//! Loading via `libc::dlopen` avoids a hard dynamic-link dependency on `libgtk-layer-shell` so
//! binaries & AppImages launch cleanly on every Linux distribution, while automatically enabling
//! native top-center Overlay anchoring when the compositor and library are available.

use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::Cast;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::OnceLock;
use tauri::{Runtime, WebviewWindow};

const GTK_LAYER_SHELL_LAYER_OVERLAY: c_int = 3;
const GTK_LAYER_SHELL_EDGE_TOP: c_int = 2;
const GTK_LAYER_SHELL_KEYBOARD_MODE_NONE: c_int = 0;
const GTK_LAYER_SHELL_KEYBOARD_MODE_ON_DEMAND: c_int = 2;

struct LayerShellApi {
    is_supported: unsafe extern "C" fn() -> c_int,
    init_for_window: unsafe extern "C" fn(*mut c_void),
    set_layer: unsafe extern "C" fn(*mut c_void, c_int),
    set_anchor: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    set_margin: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    set_keyboard_mode: unsafe extern "C" fn(*mut c_void, c_int),
    set_namespace: unsafe extern "C" fn(*mut c_void, *const c_char),
}

// SAFETY: C function pointers loaded from a process-lifetime shared library handle are Send + Sync.
unsafe impl Send for LayerShellApi {}
unsafe impl Sync for LayerShellApi {}

static API: OnceLock<Option<LayerShellApi>> = OnceLock::new();

fn load_api() -> Option<&'static LayerShellApi> {
    API.get_or_init(|| {
        const CANDIDATES: &[&[u8]] = &[b"libgtk-layer-shell.so.0\0", b"libgtk-layer-shell.so\0"];
        let mut handle: *mut c_void = std::ptr::null_mut();
        for name in CANDIDATES {
            let cname = CStr::from_bytes_with_nul(name).ok()?;
            // SAFETY: dlopen with RTLD_NOW | RTLD_LOCAL; handle kept open for process lifetime.
            let h = unsafe { libc::dlopen(cname.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if !h.is_null() {
                handle = h;
                break;
            }
        }
        if handle.is_null() {
            return None;
        }

        unsafe fn sym<T>(handle: *mut c_void, name: &[u8]) -> Option<T> {
            let cname = CStr::from_bytes_with_nul(name).ok()?;
            let ptr = unsafe { libc::dlsym(handle, cname.as_ptr()) };
            if ptr.is_null() {
                None
            } else {
                Some(unsafe { std::mem::transmute_copy(&ptr) })
            }
        }

        // SAFETY: resolving documented `gtk-layer-shell` C ABI symbols from loaded shared object.
        unsafe {
            Some(LayerShellApi {
                is_supported: sym(handle, b"gtk_layer_is_supported\0")?,
                init_for_window: sym(handle, b"gtk_layer_init_for_window\0")?,
                set_layer: sym(handle, b"gtk_layer_set_layer\0")?,
                set_anchor: sym(handle, b"gtk_layer_set_anchor\0")?,
                set_margin: sym(handle, b"gtk_layer_set_margin\0")?,
                set_keyboard_mode: sym(handle, b"gtk_layer_set_keyboard_mode\0")?,
                set_namespace: sym(handle, b"gtk_layer_set_namespace\0")?,
            })
        }
    })
    .as_ref()
}

/// Returns `true` if `libgtk-layer-shell` is present AND the active Wayland compositor supports
/// `zwlr_layer_shell_v1`. Returns `false` on GNOME Mutter and on distros without the library.
pub fn is_supported() -> bool {
    let Some(api) = load_api() else {
        return false;
    };
    // SAFETY: zero-argument read-only compositor capability query.
    unsafe { (api.is_supported)() != 0 }
}

/// Anchor a Tauri GTK `WebviewWindow` to the top-center Overlay layer via `gtk-layer-shell`.
pub fn init_island_layer_window<R: Runtime>(win: &WebviewWindow<R>, top_margin: i32) -> bool {
    let Some(api) = load_api() else {
        return false;
    };
    let Ok(gtk_win) = win.gtk_window() else {
        return false;
    };
    let base: gtk::Window = gtk_win.upcast();
    let ptr = base.to_glib_none().0 as *mut c_void;
    let ns = CString::new("odot-island").expect("valid cstr");

    // SAFETY: `ptr` is a valid GTK3 `GtkWindow*` owned by Tauri on the main GTK thread.
    unsafe {
        (api.init_for_window)(ptr);
        (api.set_namespace)(ptr, ns.as_ptr());
        (api.set_layer)(ptr, GTK_LAYER_SHELL_LAYER_OVERLAY);
        (api.set_anchor)(ptr, GTK_LAYER_SHELL_EDGE_TOP, 1);
        (api.set_margin)(ptr, GTK_LAYER_SHELL_EDGE_TOP, top_margin.max(0));
        (api.set_keyboard_mode)(ptr, GTK_LAYER_SHELL_KEYBOARD_MODE_NONE);
    }
    true
}

/// Toggle layer-shell keyboard interactivity (`ON_DEMAND` when expanded, `NONE` when collapsed
/// so the Wayland compositor automatically returns focus to the previous app).
pub fn set_island_keyboard_interactive<R: Runtime>(win: &WebviewWindow<R>, interactive: bool) {
    let Some(api) = load_api() else {
        return;
    };
    let Ok(gtk_win) = win.gtk_window() else {
        return;
    };
    let base: gtk::Window = gtk_win.upcast();
    let ptr = base.to_glib_none().0 as *mut c_void;
    let mode = if interactive {
        GTK_LAYER_SHELL_KEYBOARD_MODE_ON_DEMAND
    } else {
        GTK_LAYER_SHELL_KEYBOARD_MODE_NONE
    };
    // SAFETY: valid `GtkWindow*` on the main GTK thread.
    unsafe {
        (api.set_keyboard_mode)(ptr, mode);
    }
}
