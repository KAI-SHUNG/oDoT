/// Convert a browser `KeyboardEvent` key + modifiers into a canonical DoToDo global hotkey
/// accelerator string (e.g. `"Alt+/"`, `"Ctrl+Alt+K"`, `"Alt+Shift+Space"`).
///
/// Returns:
/// - `Ok(None)` when only modifier keys are currently pressed (waiting for main key).
/// - `Ok(Some(accel))` for a complete valid chord.
/// - `Err(msg)` when the pressed key cannot be used (e.g. missing modifier or unsupported key).
pub fn key_chord_to_accelerator(
    key: &str,
    code: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Result<Option<String>, &'static str> {
    if matches!(
        key,
        "Control" | "Alt" | "Shift" | "Meta" | "OS" | "AltGraph" | "Dead" | "Process"
    ) {
        return Ok(None);
    }

    if !ctrl && !alt && !meta {
        return Err("全局快捷键至少需要包含 Ctrl、Alt 或 Win 修饰键");
    }

    let main_key = normalize_main_key(key, code)
        .ok_or("暂不支持该按键，请尝试字母、数字、/、Space 或 F1-F12")?;

    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if meta {
        parts.push("Win");
    }
    parts.push(main_key.as_str());
    Ok(Some(parts.join("+")))
}

fn normalize_main_key(key: &str, code: &str) -> Option<String> {
    match code {
        "Slash" => return Some("/".into()),
        "Backslash" => return Some("\\".into()),
        "Period" => return Some(".".into()),
        "Comma" => return Some(",".into()),
        "Semicolon" => return Some(";".into()),
        "Quote" => return Some("'".into()),
        "BracketLeft" => return Some("[".into()),
        "BracketRight" => return Some("]".into()),
        "Minus" => return Some("-".into()),
        "Equal" => return Some("=".into()),
        "Backquote" => return Some("`".into()),
        "Space" => return Some("Space".into()),
        "Tab" => return Some("Tab".into()),
        "Enter" => return Some("Enter".into()),
        "Backspace" => return Some("Backspace".into()),
        "Delete" => return Some("Delete".into()),
        "Insert" => return Some("Insert".into()),
        "Home" => return Some("Home".into()),
        "End" => return Some("End".into()),
        "PageUp" => return Some("PageUp".into()),
        "PageDown" => return Some("PageDown".into()),
        "ArrowUp" => return Some("Up".into()),
        "ArrowDown" => return Some("Down".into()),
        "ArrowLeft" => return Some("Left".into()),
        "ArrowRight" => return Some("Right".into()),
        _ => {}
    }

    if let Some(letter) = code.strip_prefix("Key") {
        if letter.len() == 1 && letter.chars().all(|c| c.is_ascii_alphabetic()) {
            return Some(letter.to_ascii_uppercase());
        }
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) {
            return Some(digit.to_string());
        }
    }
    if let Some(fnum) = key.strip_prefix('F').or_else(|| key.strip_prefix('f')) {
        if let Ok(n) = fnum.parse::<u8>() {
            if (1..=12).contains(&n) {
                return Some(format!("F{n}"));
            }
        }
    }
    match key {
        "/" | "\\" | "." | "," | ";" | "'" | "[" | "]" | "-" | "=" | "`" => Some(key.to_string()),
        " " => Some("Space".into()),
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => {
            Some(k.to_ascii_uppercase())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_chords_and_handles_shifted_slash() {
        assert_eq!(
            key_chord_to_accelerator("Control", "ControlLeft", true, false, false, false),
            Ok(None)
        );
        assert_eq!(
            key_chord_to_accelerator("/", "Slash", false, true, false, false),
            Ok(Some("Alt+/".into()))
        );
        // Shift+/ produces "?" as `key`, `code` stays "Slash" so accelerator normalizes cleanly!
        assert_eq!(
            key_chord_to_accelerator("?", "Slash", false, true, true, false),
            Ok(Some("Alt+Shift+/".into()))
        );
        assert_eq!(
            key_chord_to_accelerator("k", "KeyK", true, true, false, false),
            Ok(Some("Ctrl+Alt+K".into()))
        );
        assert!(key_chord_to_accelerator("a", "KeyA", false, false, false, false).is_err());
    }
}
