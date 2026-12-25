//! Isolated Win32 helpers for native Windows 11 DWM rounded Transient Acrylic backdrop,
//! foreground focus capture/restore, cursor lookup, `WS_EX_NOACTIVATE`, and fullscreen detection.
//!
//! IMPORTANT: Never mutate `GWL_STYLE`, call `SetWindowRgn`, call `SWP_FRAMECHANGED`, or call
//! `DwmExtendFrameIntoClientArea(-1)` on a Tauri/tao `.decorations(false)` window — doing so
//! breaks `tao`'s borderless frame and makes Windows paint a legacy titlebar with 3 caption buttons.

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_BORDER_COLOR,
        DWMWA_COLOR_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState, ShellExecuteW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
        GetWindowRect, IsWindow, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
        SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
    };

    pub fn capture_foreground_window(exclude_hwnd: Option<isize>) -> Option<isize> {
        // SAFETY: read-only Win32 query.
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return None;
        }
        let raw = hwnd as isize;
        if exclude_hwnd == Some(raw) {
            return None;
        }
        Some(raw)
    }

    pub fn restore_foreground_window(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let ptr = hwnd as HWND;
        // SAFETY: verify handle is still valid before restoring foreground focus.
        unsafe {
            if IsWindow(ptr) != 0 {
                let _ = SetForegroundWindow(ptr);
            }
        }
    }

    pub fn cursor_pos() -> Option<(i32, i32)> {
        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: `pt` is a valid mutable stack struct.
        let ok = unsafe { GetCursorPos(&mut pt) };
        if ok != 0 {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }

    /// Read current physical window rectangle (`x, y, width, height`) for smooth mid-flight animation.
    pub fn get_window_rect(hwnd: isize) -> Option<(i32, i32, u32, u32)> {
        if hwnd == 0 {
            return None;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: valid stack `RECT` pointer for window owned by this process.
        let ok = unsafe { GetWindowRect(hwnd as HWND, &mut rect) };
        if ok != 0 && rect.right > rect.left && rect.bottom > rect.top {
            Some((
                rect.left,
                rect.top,
                (rect.right - rect.left) as u32,
                (rect.bottom - rect.top) as u32,
            ))
        } else {
            None
        }
    }

    /// Move and resize a window atomically in a single DWM frame without `SWP_FRAMECHANGED`,
    /// preventing horizontal jitter during symmetrical Dynamic Island morph animations.
    pub fn set_window_rect_atomic(hwnd: isize, x: i32, y: i32, width: u32, height: u32) {
        if hwnd == 0 || width == 0 || height == 0 {
            return;
        }
        // SAFETY: atomic move+size on window owned by this process without mutating frame styles.
        unsafe {
            let _ = SetWindowPos(
                hwnd as HWND,
                std::ptr::null_mut(),
                x,
                y,
                width as i32,
                height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }

    /// Toggle `WS_EX_NOACTIVATE` without `SWP_FRAMECHANGED` so `tao`'s borderless frame stays intact.
    pub fn set_window_no_activate(hwnd: isize, no_activate: bool) {
        if hwnd == 0 {
            return;
        }
        let ptr = hwnd as HWND;
        // SAFETY: updating extended style on a window owned by this process.
        unsafe {
            let ex = GetWindowLongPtrW(ptr, GWL_EXSTYLE);
            let next = if no_activate {
                ex | (WS_EX_NOACTIVATE as isize)
            } else {
                ex & !(WS_EX_NOACTIVATE as isize)
            };
            if next != ex {
                let _ = SetWindowLongPtrW(ptr, GWL_EXSTYLE, next);
            }
        }
    }

    /// Toggle click-through (`WS_EX_TRANSPARENT | WS_EX_LAYERED`) without `SWP_FRAMECHANGED` so
    /// transparent side strips around the collapsed pill pass mouse events straight through.
    pub fn set_window_click_through(hwnd: isize, click_through: bool) {
        if hwnd == 0 {
            return;
        }
        let ptr = hwnd as HWND;
        let mask = (WS_EX_TRANSPARENT | WS_EX_LAYERED) as isize;
        // SAFETY: updating extended style on a window owned by this process.
        unsafe {
            let ex = GetWindowLongPtrW(ptr, GWL_EXSTYLE);
            let next = if click_through { ex | mask } else { ex & !mask };
            if next != ex {
                let _ = SetWindowLongPtrW(ptr, GWL_EXSTYLE, next);
            }
        }
    }

    /// Apply uniform subtle window opacity (`0.2..=1.0`) via native `WS_EX_LAYERED` + `LWA_ALPHA`
    /// on decorated desktop windows without breaking native Win11 frame, shadow, or titlebar.
    pub fn set_window_opacity(hwnd: isize, opacity: f64) {
        if hwnd == 0 {
            return;
        }
        let ptr = hwnd as HWND;
        let alpha = (opacity.clamp(0.2, 1.0) * 255.0).round() as u8;
        // SAFETY: setting layered alpha attribute on a window owned by this process.
        unsafe {
            let ex = GetWindowLongPtrW(ptr, GWL_EXSTYLE);
            let layered = WS_EX_LAYERED as isize;
            if (ex & layered) == 0 {
                let _ = SetWindowLongPtrW(ptr, GWL_EXSTYLE, ex | layered);
            }
            let _ = SetLayeredWindowAttributes(ptr, 0, alpha, LWA_ALPHA);
        }
    }

    /// Read Windows 10/11 AppsUseLightTheme registry flag (`0` = Dark, `1` = Light).
    pub fn is_system_dark_mode() -> bool {
        let subkey: Vec<u16> =
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
                .encode_utf16()
                .collect();
        let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
        let mut data: u32 = 1;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        // SAFETY: read-only registry query with valid stack buffer.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        status == 0 && data == 0
    }

    /// Apply Win11 DWM attributes (`DWMWCP_ROUND`, `DWMWA_BORDER_COLOR = NONE`,
    /// `DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMSBT_TRANSIENTWINDOW`) without mutating `GWL_STYLE`
    /// or extending the non-client frame, preserving Tauri's pure borderless window cleanly.
    pub fn apply_win11_backdrop(hwnd: isize, kind: crate::settings::BackdropKind, dark_mode: bool) {
        if hwnd == 0 {
            return;
        }
        let ptr = hwnd as HWND;
        let dark_val: i32 = if dark_mode { 1 } else { 0 };
        let corner_pref: i32 = match kind {
            crate::settings::BackdropKind::None => DWMWCP_DONOTROUND,
            crate::settings::BackdropKind::Acrylic | crate::settings::BackdropKind::Mica => {
                DWMWCP_ROUND
            }
        };
        let border_color: u32 = DWMWA_COLOR_NONE;
        let backdrop_val: i32 = match kind {
            crate::settings::BackdropKind::Acrylic => DWMSBT_TRANSIENTWINDOW,
            crate::settings::BackdropKind::Mica => DWMSBT_MAINWINDOW,
            crate::settings::BackdropKind::None => DWMSBT_NONE,
        };

        // SAFETY: standard Win11 DWM attribute calls on a window owned by this process.
        unsafe {
            let _ = DwmSetWindowAttribute(
                ptr,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&dark_val as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                ptr,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corner_pref as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                ptr,
                DWMWA_BORDER_COLOR as u32,
                (&border_color as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                ptr,
                DWMWA_SYSTEMBACKDROP_TYPE as u32,
                (&backdrop_val as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }

    /// Open an HTTP(S) URL in the user's default Windows browser cleanly via `ShellExecuteW`.
    pub fn open_external_url(url: &str) {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: null-terminated UTF-16 verb and HTTP(S) URL passed to ShellExecuteW.
        unsafe {
            let _ = ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            );
        }
    }

    pub fn foreground_is_fullscreen(exclude_hwnd: Option<isize>) -> bool {
        let mut state: i32 = 0;
        // SAFETY: `state` is a valid out-pointer.
        let hr = unsafe { SHQueryUserNotificationState(&mut state) };
        if hr == 0
            && (state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE)
        {
            return true;
        }

        // SAFETY: Win32 read-only window & monitor queries.
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() || exclude_hwnd == Some(fg as isize) {
                return false;
            }
            if is_desktop_shell_window(fg) {
                return false;
            }
            let mut win_rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(fg, &mut win_rect) == 0 {
                return false;
            }
            let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
            if mon.is_null() {
                return false;
            }
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                rcWork: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                dwFlags: 0,
            };
            if GetMonitorInfoW(mon, &mut info) == 0 {
                return false;
            }
            let m = info.rcMonitor;
            win_rect.left <= m.left
                && win_rect.top <= m.top
                && win_rect.right >= m.right
                && win_rect.bottom >= m.bottom
        }
    }

    unsafe fn is_desktop_shell_window(hwnd: HWND) -> bool {
        let mut buf = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len <= 0 {
            return false;
        }
        let class = String::from_utf16_lossy(&buf[..len as usize]);
        matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn capture_foreground_window(_exclude_hwnd: Option<isize>) -> Option<isize> {
        None
    }
    pub fn restore_foreground_window(_hwnd: isize) {}
    pub fn cursor_pos() -> Option<(i32, i32)> {
        None
    }
    pub fn get_window_rect(_hwnd: isize) -> Option<(i32, i32, u32, u32)> {
        None
    }
    pub fn set_window_rect_atomic(_hwnd: isize, _x: i32, _y: i32, _width: u32, _height: u32) {}
    pub fn set_window_no_activate(_hwnd: isize, _no_activate: bool) {}
    pub fn set_window_click_through(_hwnd: isize, _click_through: bool) {}
    pub fn set_window_opacity(_hwnd: isize, _opacity: f64) {}
    pub fn open_external_url(_url: &str) {}
    pub fn is_system_dark_mode() -> bool {
        false
    }
    pub fn apply_win11_backdrop(_hwnd: isize, _kind: crate::settings::BackdropKind, _dark: bool) {}
    pub fn foreground_is_fullscreen(_exclude_hwnd: Option<isize>) -> bool {
        false
    }
}

pub use imp::{
    apply_win11_backdrop, capture_foreground_window, cursor_pos, foreground_is_fullscreen,
    get_window_rect, is_system_dark_mode, open_external_url, restore_foreground_window,
    set_window_click_through, set_window_no_activate, set_window_opacity, set_window_rect_atomic,
};
