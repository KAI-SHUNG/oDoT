#[cfg(windows)]
use crate::island::win32;
use crate::settings::ThemePref;
use tauri::{Runtime, WebviewWindow};

/// Configure Win11 DWM attributes for the pure-transparent Dynamic Island canvas
/// (disable native rounding/border/backdrop, sync dark mode flag) without touching `GWL_STYLE`.
pub fn apply_island_surface<R: Runtime>(win: &WebviewWindow<R>, theme: ThemePref) {
    #[cfg(windows)]
    {
        if let Ok(hwnd) = win.hwnd() {
            let raw = hwnd.0 as isize;
            let dark = match theme {
                ThemePref::Dark => true,
                ThemePref::Light => false,
                ThemePref::System => win32::is_system_dark_mode(),
            };
            win32::apply_win11_transparent_surface(raw, dark);
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (win, theme);
    }
}
