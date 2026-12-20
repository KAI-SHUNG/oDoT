//! Isolated Win32 helpers for borderless popup styling, native Windows 11 DWM rounded
//! Transient Acrylic backdrop, foreground focus capture/restore, cursor lookup,
//! `WS_EX_NOACTIVATE`, and fullscreen detection.

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_BORDER_COLOR,
        DWMWA_COLOR_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
        DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::Controls::MARGINS;
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetCursorPos, GetForegroundWindow,
        GetWindowLongPtrW, GetWindowRect, IsWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
        WS_CAPTION, WS_EX_NOACTIVATE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
        WS_THICKFRAME,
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

    /// Strip caption/thickframe/system-menu styles so Windows can never paint a classic
    /// titlebar or minimize/maximize/close buttons on the borderless Dynamic Island window.
    pub fn make_borderless_popup(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let ptr = hwnd as HWND;
        // SAFETY: updating style on a window owned by this process.
        unsafe {
            let style = GetWindowLongPtrW(ptr, GWL_STYLE);
            let forbidden =
                (WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU)
                    as isize;
            let next = (style & !forbidden) | (WS_POPUP as isize);
            if next != style {
                let _ = SetWindowLongPtrW(ptr, GWL_STYLE, next);
                let _ = SetWindowPos(
                    ptr,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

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
                let _ = SetWindowPos(
                    ptr,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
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

    /// Apply native Windows 11 DWM rounded corners + System Backdrop (`DWMSBT_TRANSIENTWINDOW`
    /// for always-translucent Acrylic that never turns solid grey when unfocused, or Mica/None).
    /// Does NOT call `SetWindowRgn`, preserving full DWM DirectComposition transparency and
    /// anti-aliased rounded corners with zero black triangles and zero legacy titlebar.
    pub fn apply_win11_backdrop(hwnd: isize, kind: crate::settings::BackdropKind, dark_mode: bool) {
        if hwnd == 0 {
            return;
        }
        let ptr = hwnd as HWND;
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let dark_val: i32 = if dark_mode { 1 } else { 0 };
        let corner_pref: i32 = DWMWCP_ROUND;
        let border_color: u32 = DWMWA_COLOR_NONE;
        let backdrop_val: i32 = match kind {
            crate::settings::BackdropKind::Acrylic => DWMSBT_TRANSIENTWINDOW,
            crate::settings::BackdropKind::Mica => DWMSBT_MAINWINDOW,
            crate::settings::BackdropKind::None => DWMSBT_NONE,
        };
        let _ = DWMSBT_AUTO;

        // SAFETY: standard Win11 DWM attribute calls on a window owned by this process.
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(ptr, &margins);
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
    pub fn make_borderless_popup(_hwnd: isize) {}
    pub fn set_window_no_activate(_hwnd: isize, _no_activate: bool) {}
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
    is_system_dark_mode, make_borderless_popup, restore_foreground_window, set_window_no_activate,
};
