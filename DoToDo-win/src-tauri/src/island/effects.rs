use crate::settings::{BackdropKind, ThemePref};
use tauri::{Runtime, WebviewWindow};

/// Apply Windows native Acrylic / Mica backdrop to the Dynamic Island window.
/// CSS paints the translucent gradient + white隔色蒙版 on top, so native acrylic uses a very
/// subtle tint to keep the frosted blur silky and translucent.
pub fn apply_island_backdrop<R: Runtime>(
    win: &WebviewWindow<R>,
    backdrop: BackdropKind,
    theme: ThemePref,
) {
    #[cfg(windows)]
    {
        let _ = window_vibrancy::clear_acrylic(win);
        let _ = window_vibrancy::clear_mica(win);

        match backdrop {
            BackdropKind::Acrylic => {
                // Keep native acrylic tint ultra-light so CSS `--glass-alpha` & `--glass-veil`
                // control the final silky frosted look cleanly across light/dark modes.
                let tint = match theme {
                    ThemePref::Light => Some((255, 255, 255, 16)),
                    ThemePref::Dark => Some((20, 24, 32, 24)),
                    ThemePref::System => Some((28, 32, 40, 18)),
                };
                if let Err(err) = window_vibrancy::apply_acrylic(win, tint) {
                    tracing::debug!("apply_acrylic unavailable on this Windows build: {err}");
                }
            }
            BackdropKind::Mica => {
                let dark = match theme {
                    ThemePref::Dark => Some(true),
                    ThemePref::Light => Some(false),
                    ThemePref::System => None,
                };
                if let Err(err) = window_vibrancy::apply_mica(win, dark) {
                    tracing::debug!("apply_mica unavailable on this Windows build: {err}");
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
