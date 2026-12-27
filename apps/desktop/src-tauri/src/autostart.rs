use std::path::Path;

pub const RUN_VALUE_NAME: &str = "oDoT";

/// Build the HKCU `Run` command line launching oDoT silently to tray + Dynamic Island.
pub fn format_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\" --silent", exe_path.display())
}

/// Build an XDG Autostart `.desktop` entry for Linux desktop environments (GNOME, KDE, XFCE,
/// Cinnamon, MATE, Sway, Hyprland, etc.).
pub fn format_linux_desktop_entry(exe_path: &Path) -> String {
    let exec = format_autostart_command(exe_path);
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=oDoT\n\
         Comment=oDoT Todo & Calendar Desktop Client\n\
         Exec={exec}\n\
         Icon=odot-desktop\n\
         Terminal=false\n\
         Categories=Office;Utility;\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// Synchronize Windows per-user Run registry key (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
/// Never touches HKLM so no UAC elevation is ever required.
#[cfg(windows)]
pub fn sync_autostart(enabled: bool) -> Result<(), String> {
    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegDeleteValueW, RegSetValueExW,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = format!("{RUN_VALUE_NAME}\0").encode_utf16().collect();
    let mut hkey: HKEY = std::ptr::null_mut();

    // SAFETY: standard HKCU Run registry key open/create.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if status != 0 || hkey.is_null() {
        return Err(format!("RegCreateKeyExW failed with code {status}"));
    }

    let result = if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
        let cmd = format_autostart_command(&exe);
        let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: writing null-terminated UTF-16 REG_SZ value to open HKCU handle.
        let rc = unsafe {
            RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                wide.as_ptr().cast(),
                (wide.len() * std::mem::size_of::<u16>()) as u32,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("RegSetValueExW failed with code {rc}"))
        }
    } else {
        // SAFETY: deleting named value from open HKCU handle.
        let rc = unsafe { RegDeleteValueW(hkey, val_name.as_ptr()) };
        if rc == 0 || rc == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("RegDeleteValueW failed with code {rc}"))
        }
    };

    // SAFETY: closing open registry key handle.
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    result
}

/// Synchronize XDG Autostart entry at `$XDG_CONFIG_HOME/autostart/odot.desktop`
/// (or `~/.config/autostart/odot.desktop`) on Linux.
#[cfg(target_os = "linux")]
pub fn sync_autostart(enabled: bool) -> Result<(), String> {
    use std::path::PathBuf;

    let autostart_dir = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .ok_or_else(|| "unable to resolve XDG config directory".to_string())?
        .join("autostart");

    let entry_path = autostart_dir.join("odot.desktop");
    if enabled {
        std::fs::create_dir_all(&autostart_dir)
            .map_err(|e| format!("create autostart dir failed: {e}"))?;
        let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
        let body = format_linux_desktop_entry(&exe);
        std::fs::write(&entry_path, body)
            .map_err(|e| format!("write odot.desktop failed: {e}"))?;
        Ok(())
    } else {
        match std::fs::remove_file(&entry_path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("remove odot.desktop failed: {e}")),
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn sync_autostart(_enabled: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn formats_quoted_silent_autostart_command() {
        let p = PathBuf::from(r"C:\Program Files\oDoT\odot-desktop.exe");
        assert_eq!(
            format_autostart_command(&p),
            r#""C:\Program Files\oDoT\odot-desktop.exe" --silent"#
        );
    }

    #[test]
    fn formats_xdg_desktop_entry_for_linux_autostart() {
        let p = PathBuf::from("/usr/bin/odot-desktop");
        let entry = format_linux_desktop_entry(&p);
        assert!(entry.contains("[Desktop Entry]"));
        assert!(entry.contains("Exec=\"/usr/bin/odot-desktop\" --silent"));
        assert!(entry.contains("X-GNOME-Autostart-enabled=true"));
    }
}
