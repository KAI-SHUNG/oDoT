//! Isolated Win32 helpers for foreground focus capture/restore, cursor lookup,
//! `WS_EX_NOACTIVATE`, and fullscreen detection. Pure logic remains in `state_machine.rs`
//! and `geometry.rs`; non-Windows targets fall back to safe no-ops.

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
        GetWindowRect, IsWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE,
    };

    pub fn capture_foreground_window(exclude_hwnd: Option<isize>) -> Option<isize> {
        // SAFETY: `GetForegroundWindow` is a read-only Win32 query returning an opaque HWND.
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

    pub fn foreground_is_fullscreen(exclude_hwnd: Option<isize>) -> bool {
        // 1. Shell notification state detects D3D exclusive fullscreen & presentation mode.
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

        // 2. Borderless fullscreen check: foreground window covers entire monitor rect.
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

    pub fn set_window_no_activate(_hwnd: isize, _no_activate: bool) {}

    pub fn foreground_is_fullscreen(_exclude_hwnd: Option<isize>) -> bool {
        false
    }
}

pub use imp::{
    capture_foreground_window, cursor_pos, foreground_is_fullscreen, restore_foreground_window,
    set_window_no_activate,
};
