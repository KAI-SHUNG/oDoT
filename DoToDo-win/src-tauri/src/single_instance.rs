/// Process-wide single-instance guard backed by a Win32 named mutex (`Local\DoToDo.Win.SingleInstance`).
/// If another instance is already running, wakes its hidden/minimized Main window and returns `None`.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: isize,
}

impl SingleInstanceGuard {
    #[cfg(windows)]
    pub fn acquire() -> Option<Self> {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
        };

        let mutex_name: Vec<u16> = "Local\\DoToDo.Win.SingleInstance\0".encode_utf16().collect();
        // SAFETY: creating/opening a named per-session Win32 mutex.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
        if handle.is_null() {
            // If mutex creation unexpectedly fails, allow startup rather than locking the user out.
            return Some(Self { handle: 0 });
        }

        // SAFETY: checking immediately after CreateMutexW whether the named mutex already existed.
        let already = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
        if already {
            let title: Vec<u16> = "DoToDo\0".encode_utf16().collect();
            // SAFETY: waking the existing DoToDo Main window (unique title "DoToDo").
            unsafe {
                let existing = FindWindowW(std::ptr::null(), title.as_ptr());
                if !existing.is_null() {
                    let _ = ShowWindow(existing, SW_SHOW);
                    let _ = ShowWindow(existing, SW_RESTORE);
                    let _ = SetForegroundWindow(existing);
                }
                let _ = CloseHandle(handle as HANDLE);
            }
            return None;
        }

        Some(Self {
            handle: handle as isize,
        })
    }

    #[cfg(not(windows))]
    pub fn acquire() -> Option<Self> {
        Some(Self {})
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if self.handle != 0 {
            use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
            // SAFETY: releasing the mutex handle owned by this process.
            unsafe {
                let _ = CloseHandle(self.handle as HANDLE);
            }
        }
    }
}
