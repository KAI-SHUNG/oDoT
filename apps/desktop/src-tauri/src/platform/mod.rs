#[cfg(target_os = "linux")]
pub mod linux_layer_shell;

pub use desktop_ipc_types::PlatformCapabilities;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayBackend {
    Win32,
    LinuxX11,
    LinuxWaylandLayerShell,
    LinuxWaylandGeneric,
    Other,
}

/// Detect the active desktop display server and whether top-overlay Dynamic Island is supported.
pub fn detect_display_backend() -> DisplayBackend {
    #[cfg(windows)]
    {
        DisplayBackend::Win32
    }
    #[cfg(target_os = "linux")]
    {
        let is_wayland = std::env::var("WAYLAND_DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
            || std::env::var("XDG_SESSION_TYPE")
                .map(|v| v.eq_ignore_ascii_case("wayland"))
                .unwrap_or(false);
        if is_wayland {
            if linux_layer_shell::is_supported() {
                DisplayBackend::LinuxWaylandLayerShell
            } else {
                DisplayBackend::LinuxWaylandGeneric
            }
        } else {
            DisplayBackend::LinuxX11
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        DisplayBackend::Other
    }
}

pub fn platform_capabilities() -> PlatformCapabilities {
    match detect_display_backend() {
        DisplayBackend::Win32 => PlatformCapabilities {
            os: "windows".into(),
            display_server: "win32".into(),
            island_supported: true,
            global_hotkeys_supported: true,
            island_reason: None,
        },
        DisplayBackend::LinuxX11 => PlatformCapabilities {
            os: "linux".into(),
            display_server: "x11".into(),
            island_supported: true,
            global_hotkeys_supported: true,
            island_reason: None,
        },
        DisplayBackend::LinuxWaylandLayerShell => PlatformCapabilities {
            os: "linux".into(),
            display_server: "wayland-layer-shell".into(),
            island_supported: true,
            global_hotkeys_supported: false,
            island_reason: Some(
                "Wayland (wlr-layer-shell) 已启用灵动岛；可在桌面快捷键中绑定 odot-desktop --toggle-island 或 --toggle"
                    .into(),
            ),
        },
        DisplayBackend::LinuxWaylandGeneric => PlatformCapabilities {
            os: "linux".into(),
            display_server: "wayland-generic".into(),
            island_supported: false,
            global_hotkeys_supported: false,
            island_reason: Some(
                "当前 Wayland 桌面环境（如 GNOME）不支持顶部悬浮层协议，已自动使用托盘主窗模式；可在系统快捷键中绑定 odot-desktop --toggle"
                    .into(),
            ),
        },
        DisplayBackend::Other => PlatformCapabilities {
            os: std::env::consts::OS.into(),
            display_server: "native".into(),
            island_supported: false,
            global_hotkeys_supported: true,
            island_reason: None,
        },
    }
}

/// Open an HTTP(S) URL in the user's default system browser cleanly across Windows and Linux.
pub fn open_external_url(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    #[cfg(windows)]
    {
        crate::island::win32::open_external_url(url);
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}
