use std::path::Path;

pub const RUN_VALUE_NAME: &str = "DoToDo";

/// Build the HKCU `Run` command line launching DoToDo silently to tray + Dynamic Island.
pub fn format_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\" --silent", exe_path.display())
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

#[cfg(not(windows))]
pub fn sync_autostart(_enabled: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn formats_quoted_silent_autostart_command() {
        let p = PathBuf::from(r"C:\Program Files\DoToDo\dotodo-win.exe");
        assert_eq!(
            format_autostart_command(&p),
            r#""C:\Program Files\DoToDo\dotodo-win.exe" --silent"#
        );
    }
}
