use crate::island::win32;
use crate::settings::{BackdropKind, ThemePref};
use tauri::{Runtime, WebviewWindow};

/// Apply borderless popup style + native Windows 11 DWM rounded Transient Acrylic backdrop
/// synced to the resolved Light/Dark theme.
pub fn apply_island_backdrop<R: Runtime>(
    win: &WebviewWindow<R>,
    backdrop: BackdropKind,
    theme: ThemePref,
) {
    #[cfg(windows)]
    {
        if let Ok(hwnd) = win.hwnd() {
            let raw = hwnd.0 as isize;
            let dark = match theme {
                ThemePref::Dark => true,
                ThemePref::Light => false,
                ThemePref::System => win32::is_system_dark_mode(),
            };
            win32::make_borderless_popup(raw);
            win32::apply_win11_backdrop(raw, backdrop, dark);
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (win, backdrop, theme);
    }
}
