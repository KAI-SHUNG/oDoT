use crate::settings::{BackdropKind, ThemePref};
use tauri::{Runtime, WebviewWindow};

/// Apply Windows native live frosted blur to the Dynamic Island window.
///
/// Important Win11 detail: `apply_acrylic` uses Win10 `ACCENT_ENABLE_ACRYLICBLURBEHIND` which
/// falls back to a solid opaque grey slab whenever the window is unfocused. `apply_blur`
/// (`ACCENT_ENABLE_BLURBEHIND`) stays genuinely blurred and translucent 24/7 even when unfocused,
/// and pairs cleanly with `SetWindowRgn(CreateRoundRectRgn)` for crisp pill/rounded corners.
pub fn apply_island_backdrop<R: Runtime>(
    win: &WebviewWindow<R>,
    backdrop: BackdropKind,
    theme: ThemePref,
) {
    #[cfg(windows)]
    {
        let _ = window_vibrancy::clear_acrylic(win);
        let _ = window_vibrancy::clear_mica(win);
        let _ = window_vibrancy::clear_blur(win);

        if let Ok(hwnd) = win.hwnd() {
            crate::island::win32::disable_dwm_border(hwnd.0 as isize);
        }

        match backdrop {
            BackdropKind::Acrylic => {
                // Live always-on blur without opaque grey unfocused fallback; CSS supplies the
                // translucent tint gradient and white veil on top.
                if let Err(err) = window_vibrancy::apply_blur(win, None) {
                    tracing::debug!("apply_blur unavailable: {err}");
                }
            }
            BackdropKind::Mica => {
                let dark = match theme {
                    ThemePref::Dark => Some(true),
                    ThemePref::Light => Some(false),
                    ThemePref::System => None,
                };
                if let Err(err) = window_vibrancy::apply_mica(win, dark) {
                    tracing::debug!("apply_mica unavailable, falling back to blur: {err}");
                    let _ = window_vibrancy::apply_blur(win, None);
                }
            }
            BackdropKind::None => {}
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (win, backdrop, theme);
    }
}
