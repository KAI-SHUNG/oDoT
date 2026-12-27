/// Action forwarded from a secondary CLI invocation to the already-running primary instance
/// (e.g. `odot-desktop --toggle` bound to a Linux GNOME/KDE/Hyprland keyboard shortcut).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeCommand {
    ShowMain,
    ToggleMain,
    ToggleIsland,
}

impl WakeCommand {
    pub fn from_cli_args<I: IntoIterator<Item = String>>(args: I) -> Self {
        for arg in args {
            match arg.as_str() {
                "--toggle" | "--toggle-main" => return Self::ToggleMain,
                "--toggle-island" | "--quick-add" => return Self::ToggleIsland,
                _ => {}
            }
        }
        Self::ShowMain
    }

    #[cfg(target_os = "linux")]
    fn as_wire(self) -> &'static str {
        match self {
            Self::ShowMain => "show-main\n",
            Self::ToggleMain => "toggle-main\n",
            Self::ToggleIsland => "toggle-island\n",
        }
    }

    #[cfg(target_os = "linux")]
    fn from_wire(raw: &str) -> Self {
        match raw.trim() {
            "toggle-main" => Self::ToggleMain,
            "toggle-island" => Self::ToggleIsland,
            _ => Self::ShowMain,
        }
    }
}

/// Process-wide single-instance guard:
/// - Windows: Win32 named mutex (`Local\oDoT.Desktop.SingleInstance`) + `FindWindowW` wake.
/// - Linux: Unix domain socket in `$XDG_RUNTIME_DIR/odot-desktop.sock` forwarding CLI wake
///   commands (`--toggle`, `--toggle-island`, default show main) to the primary instance.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: isize,
    #[cfg(target_os = "linux")]
    socket_path: std::path::PathBuf,
    #[cfg(target_os = "linux")]
    listener: Option<std::os::unix::net::UnixListener>,
}

impl SingleInstanceGuard {
    #[cfg(windows)]
    pub fn acquire() -> Option<Self> {
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE,
        };
        use windows_sys::Win32::System::Threading::CreateMutexW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
        };

        let mutex_name: Vec<u16> = "Local\\oDoT.Desktop.SingleInstance\0"
            .encode_utf16()
            .collect();
        // SAFETY: creating/opening a named per-session Win32 mutex.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
        if handle.is_null() {
            return Some(Self { handle: 0 });
        }

        // SAFETY: checking immediately after CreateMutexW whether the named mutex already existed.
        let already = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
        if already {
            let title: Vec<u16> = "oDoT\0".encode_utf16().collect();
            // SAFETY: waking the existing oDoT Main window (unique title "oDoT").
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

    #[cfg(target_os = "linux")]
    pub fn acquire() -> Option<Self> {
        use std::io::Write;
        use std::os::unix::net::{UnixListener, UnixStream};
        use std::path::PathBuf;

        let socket_path = std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("odot-desktop.sock");

        let cmd = WakeCommand::from_cli_args(std::env::args().skip(1));
        if let Ok(mut stream) = UnixStream::connect(&socket_path) {
            let _ = stream.write_all(cmd.as_wire().as_bytes());
            return None;
        }

        // Clean up any stale socket left by an ungraceful previous termination.
        let _ = std::fs::remove_file(&socket_path);
        match UnixListener::bind(&socket_path) {
            Ok(listener) => Some(Self {
                socket_path,
                listener: Some(listener),
            }),
            Err(_) => Some(Self {
                socket_path,
                listener: None,
            }),
        }
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn acquire() -> Option<Self> {
        Some(Self {})
    }

    /// Spawn background listener for secondary-instance wake commands (Linux Unix socket).
    pub fn spawn_wake_listener<F>(&mut self, on_wake: F)
    where
        F: Fn(WakeCommand) + Send + Sync + 'static,
    {
        #[cfg(target_os = "linux")]
        {
            use std::io::Read;
            let Some(listener) = self.listener.take() else {
                return;
            };
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut buf = String::new();
                    let mut reader = stream;
                    let _ = reader.read_to_string(&mut buf);
                    on_wake(WakeCommand::from_wire(&buf));
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = on_wake;
        }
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

#[cfg(target_os = "linux")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_wake_commands() {
        assert_eq!(WakeCommand::from_cli_args(Vec::<String>::new()), WakeCommand::ShowMain);
        assert_eq!(
            WakeCommand::from_cli_args(vec!["--toggle".into()]),
            WakeCommand::ToggleMain
        );
        assert_eq!(
            WakeCommand::from_cli_args(vec!["--toggle-island".into()]),
            WakeCommand::ToggleIsland
        );
    }
}
