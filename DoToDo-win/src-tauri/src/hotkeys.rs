use crate::core::error::CoreError;
use crate::settings::HotkeySettings;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::{AppHandle, Runtime};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    IslandToggle,
    MainToggle,
}

impl HotkeyAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::IslandToggle => "灵动岛展开/收起",
            Self::MainToggle => "显示/隐藏主体窗口",
        }
    }
}

/// Parse user-facing accelerator text (`Win+/`, `Win+Shift+/`, `Ctrl+Alt+Space`, etc.)
/// into a canonical `(Shortcut, normalized_display)` pair.
pub fn parse_accelerator(raw: &str) -> Result<(Shortcut, String), CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Validation("快捷键为空".into()));
    }

    let mut modifiers = Modifiers::empty();
    let mut key_code: Option<(Code, &'static str)> = None;

    for token in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "alt" | "option" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            "win" | "super" | "meta" | "cmd" | "command" => modifiers |= Modifiers::SUPER,
            other => {
                if key_code.is_some() {
                    return Err(CoreError::Validation(format!(
                        "快捷键「{trimmed}」包含多个主键"
                    )));
                }
                let parsed = parse_key_code(other).ok_or_else(|| {
                    CoreError::Validation(format!("不支持的按键「{token}」"))
                })?;
                key_code = Some(parsed);
            }
        }
    }

    let (code, canonical_key) = key_code
        .ok_or_else(|| CoreError::Validation(format!("快捷键「{trimmed}」缺少主键")))?;
    if modifiers.is_empty() {
        return Err(CoreError::Validation(format!(
            "全局快捷键「{trimmed}」必须包含至少一个修饰键（Win / Ctrl / Alt / Shift）"
        )));
    }

    let mut parts: Vec<&str> = Vec::new();
    if modifiers.contains(Modifiers::SUPER) {
        parts.push("Win");
    }
    if modifiers.contains(Modifiers::CONTROL) {
        parts.push("Ctrl");
    }
    if modifiers.contains(Modifiers::ALT) {
        parts.push("Alt");
    }
    if modifiers.contains(Modifiers::SHIFT) {
        parts.push("Shift");
    }
    parts.push(canonical_key);

    Ok((Shortcut::new(Some(modifiers), code), parts.join("+")))
}

fn parse_key_code(token: &str) -> Option<(Code, &'static str)> {
    Some(match token {
        "/" | "slash" => (Code::Slash, "/"),
        "\\" | "backslash" => (Code::Backslash, "\\"),
        "space" | " " => (Code::Space, "Space"),
        "`" | "backquote" => (Code::Backquote, "`"),
        "-" | "minus" => (Code::Minus, "-"),
        "=" | "equal" => (Code::Equal, "="),
        "[" | "bracketleft" => (Code::BracketLeft, "["),
        "]" | "bracketright" => (Code::BracketRight, "]"),
        ";" | "semicolon" => (Code::Semicolon, ";"),
        "'" | "quote" => (Code::Quote, "'"),
        "," | "comma" => (Code::Comma, ","),
        "." | "period" => (Code::Period, "."),
        "tab" => (Code::Tab, "Tab"),
        "enter" | "return" => (Code::Enter, "Enter"),
        "a" => (Code::KeyA, "A"),
        "b" => (Code::KeyB, "B"),
        "c" => (Code::KeyC, "C"),
        "d" => (Code::KeyD, "D"),
        "e" => (Code::KeyE, "E"),
        "f" => (Code::KeyF, "F"),
        "g" => (Code::KeyG, "G"),
        "h" => (Code::KeyH, "H"),
        "i" => (Code::KeyI, "I"),
        "j" => (Code::KeyJ, "J"),
        "k" => (Code::KeyK, "K"),
        "l" => (Code::KeyL, "L"),
        "m" => (Code::KeyM, "M"),
        "n" => (Code::KeyN, "N"),
        "o" => (Code::KeyO, "O"),
        "p" => (Code::KeyP, "P"),
        "q" => (Code::KeyQ, "Q"),
        "r" => (Code::KeyR, "R"),
        "s" => (Code::KeyS, "S"),
        "t" => (Code::KeyT, "T"),
        "u" => (Code::KeyU, "U"),
        "v" => (Code::KeyV, "V"),
        "w" => (Code::KeyW, "W"),
        "x" => (Code::KeyX, "X"),
        "y" => (Code::KeyY, "Y"),
        "z" => (Code::KeyZ, "Z"),
        "0" => (Code::Digit0, "0"),
        "1" => (Code::Digit1, "1"),
        "2" => (Code::Digit2, "2"),
        "3" => (Code::Digit3, "3"),
        "4" => (Code::Digit4, "4"),
        "5" => (Code::Digit5, "5"),
        "6" => (Code::Digit6, "6"),
        "7" => (Code::Digit7, "7"),
        "8" => (Code::Digit8, "8"),
        "9" => (Code::Digit9, "9"),
        "f1" => (Code::F1, "F1"),
        "f2" => (Code::F2, "F2"),
        "f3" => (Code::F3, "F3"),
        "f4" => (Code::F4, "F4"),
        "f5" => (Code::F5, "F5"),
        "f6" => (Code::F6, "F6"),
        "f7" => (Code::F7, "F7"),
        "f8" => (Code::F8, "F8"),
        "f9" => (Code::F9, "F9"),
        "f10" => (Code::F10, "F10"),
        "f11" => (Code::F11, "F11"),
        "f12" => (Code::F12, "F12"),
        _ => return None,
    })
}

/// Narrow registrar abstraction enabling pure unit tests for conflict detection and rollback.
pub trait HotkeyRegistrar: Send + Sync {
    fn register(&self, shortcut: Shortcut, action: HotkeyAction) -> Result<(), String>;
    fn unregister(&self, shortcut: Shortcut) -> Result<(), String>;
    /// Probe whether the OS allows registering `shortcut` (registers briefly then unregisters).
    fn probe(&self, shortcut: Shortcut) -> Result<(), String>;
}

/// Manages active global shortcut bindings, validates self-conflicts, probes OS conflicts,
/// and atomically rolls back to the previous working set if rebinding fails.
pub struct HotkeyManager {
    registrar: Arc<dyn HotkeyRegistrar>,
    active: HashMap<HotkeyAction, (Shortcut, String)>,
}

impl HotkeyManager {
    pub fn new(registrar: Arc<dyn HotkeyRegistrar>) -> Self {
        Self {
            registrar,
            active: HashMap::new(),
        }
    }

    /// Test a candidate accelerator string before saving (used by `hotkey_record_test` IPC).
    /// Empty string is valid (disables the hotkey).
    pub fn test_accelerator(
        &self,
        raw: &str,
        for_action: Option<HotkeyAction>,
    ) -> Result<String, CoreError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(String::new());
        }
        let (shortcut, normalized) = parse_accelerator(trimmed)?;

        // Check self-conflict against any other active action in DoToDo.
        for (&action, (existing_sc, _)) in &self.active {
            if Some(action) != for_action && *existing_sc == shortcut {
                return Err(CoreError::HotkeyConflict(format!(
                    "「{normalized}」已被本应用「{}」占用",
                    action.label()
                )));
            }
        }

        // If this exact action already holds the shortcut, it's already ours -> valid.
        if let Some(target) = for_action {
            if self.active.get(&target).is_some_and(|(sc, _)| *sc == shortcut) {
                return Ok(normalized);
            }
        }

        // Probe OS-level conflict (another application or Windows shell reserved it).
        self.registrar.probe(shortcut).map_err(|reason| {
            CoreError::HotkeyConflict(format!(
                "「{normalized}」已被其他程序或系统占用（{reason}）"
            ))
        })?;
        Ok(normalized)
    }

    /// Atomically apply a new `HotkeySettings` pair; on any conflict, restores previous bindings.
    pub fn apply(&mut self, settings: &HotkeySettings) -> Result<HotkeySettings, CoreError> {
        let desired = parse_desired_pair(settings)?;
        let previous = self.active.clone();

        // Unregister all previous bindings first so swapping keys between actions works cleanly.
        for (sc, _) in previous.values() {
            let _ = self.registrar.unregister(*sc);
        }

        let mut newly_registered: HashMap<HotkeyAction, (Shortcut, String)> = HashMap::new();
        for (action, (sc, normalized)) in desired {
            match self.registrar.register(sc, action) {
                Ok(()) => {
                    newly_registered.insert(action, (sc, normalized));
                }
                Err(reason) => {
                    // Roll back partially registered new bindings.
                    for (new_sc, _) in newly_registered.values() {
                        let _ = self.registrar.unregister(*new_sc);
                    }
                    // Restore previous working bindings.
                    let mut restored = HashMap::new();
                    for (prev_action, (prev_sc, prev_norm)) in previous {
                        if self.registrar.register(prev_sc, prev_action).is_ok() {
                            restored.insert(prev_action, (prev_sc, prev_norm));
                        }
                    }
                    self.active = restored;
                    return Err(CoreError::HotkeyConflict(format!(
                        "无法注册「{normalized}」（{}）：已被其他程序或系统占用（{reason}），已保留旧快捷键",
                        action.label()
                    )));
                }
            }
        }

        self.active = newly_registered;
        Ok(HotkeySettings {
            island_toggle: self
                .active
                .get(&HotkeyAction::IslandToggle)
                .map(|(_, s)| s.clone())
                .unwrap_or_default(),
            main_toggle: self
                .active
                .get(&HotkeyAction::MainToggle)
                .map(|(_, s)| s.clone())
                .unwrap_or_default(),
        })
    }

    /// Startup best-effort registration: registers each configured action independently so a
    /// conflict on one shortcut never disables the other shortcut on app launch.
    pub fn apply_startup(&mut self, settings: &HotkeySettings) -> Vec<CoreError> {
        let mut errors = Vec::new();
        for (action, raw) in [
            (HotkeyAction::IslandToggle, settings.island_toggle.as_str()),
            (HotkeyAction::MainToggle, settings.main_toggle.as_str()),
        ] {
            if raw.trim().is_empty() {
                continue;
            }
            match parse_accelerator(raw) {
                Ok((sc, normalized)) => {
                    if self.active.values().any(|(existing, _)| *existing == sc) {
                        errors.push(CoreError::HotkeyConflict(format!(
                            "启动跳过「{normalized}」：与另一项重复"
                        )));
                        continue;
                    }
                    match self.registrar.register(sc, action) {
                        Ok(()) => {
                            self.active.insert(action, (sc, normalized));
                        }
                        Err(reason) => errors.push(CoreError::HotkeyConflict(format!(
                            "启动注册「{normalized}」（{}）失败：{reason}",
                            action.label()
                        ))),
                    }
                }
                Err(err) => errors.push(err),
            }
        }
        errors
    }

    pub fn current_bindings(&self) -> HashMap<HotkeyAction, String> {
        self.active
            .iter()
            .map(|(&a, (_, name))| (a, name.clone()))
            .collect()
    }
}

fn parse_desired_pair(
    settings: &HotkeySettings,
) -> Result<Vec<(HotkeyAction, (Shortcut, String))>, CoreError> {
    let mut entries = Vec::new();
    if !settings.island_toggle.trim().is_empty() {
        entries.push((
            HotkeyAction::IslandToggle,
            parse_accelerator(&settings.island_toggle)?,
        ));
    }
    if !settings.main_toggle.trim().is_empty() {
        entries.push((
            HotkeyAction::MainToggle,
            parse_accelerator(&settings.main_toggle)?,
        ));
    }
    if entries.len() == 2 && entries[0].1.0 == entries[1].1.0 {
        return Err(CoreError::HotkeyConflict(format!(
            "灵动岛与主体窗口不能使用相同的快捷键「{}」",
            entries[0].1.1
        )));
    }
    Ok(entries)
}

/// Production registrar backed by `tauri-plugin-global-shortcut`.
pub struct TauriHotkeyRegistrar<R: Runtime> {
    app: AppHandle<R>,
    on_trigger: Arc<dyn Fn(HotkeyAction) + Send + Sync>,
}

impl<R: Runtime> TauriHotkeyRegistrar<R> {
    pub fn new(
        app: AppHandle<R>,
        on_trigger: Arc<dyn Fn(HotkeyAction) + Send + Sync>,
    ) -> Self {
        Self { app, on_trigger }
    }
}

impl<R: Runtime> HotkeyRegistrar for TauriHotkeyRegistrar<R> {
    fn register(&self, shortcut: Shortcut, action: HotkeyAction) -> Result<(), String> {
        let cb = self.on_trigger.clone();
        match self
            .app
            .global_shortcut()
            .on_shortcut(shortcut, move |_app, _sc, event| {
                if event.state == ShortcutState::Pressed {
                    cb(action);
                }
            }) {
            Ok(()) => Ok(()),
            Err(err) if crate::win_hotkey_hook::can_handle(shortcut) => {
                // Windows IME reserves `Win+/` in `RegisterHotKey`; fall back to WH_KEYBOARD_LL.
                crate::win_hotkey_hook::register(shortcut, action, self.on_trigger.clone())
                    .map_err(|hook_err| format!("{err}; fallback: {hook_err}"))
            }
            Err(err) => Err(err.to_string()),
        }
    }

    fn unregister(&self, shortcut: Shortcut) -> Result<(), String> {
        crate::win_hotkey_hook::unregister(shortcut);
        self.app
            .global_shortcut()
            .unregister(shortcut)
            .map_err(|e| e.to_string())
    }

    fn probe(&self, shortcut: Shortcut) -> Result<(), String> {
        let gs = self.app.global_shortcut();
        match gs.register(shortcut) {
            Ok(()) => {
                let _ = gs.unregister(shortcut);
                Ok(())
            }
            Err(_) if crate::win_hotkey_hook::can_handle(shortcut) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MockRegistrar {
        os_occupied: Mutex<HashSet<Shortcut>>,
        registered: Mutex<HashMap<Shortcut, HotkeyAction>>,
    }

    impl MockRegistrar {
        fn occupy(&self, accel: &str) {
            let (sc, _) = parse_accelerator(accel).unwrap();
            self.os_occupied.lock().unwrap().insert(sc);
        }
    }

    impl HotkeyRegistrar for MockRegistrar {
        fn register(&self, shortcut: Shortcut, action: HotkeyAction) -> Result<(), String> {
            if self.os_occupied.lock().unwrap().contains(&shortcut) {
                return Err("OS hotkey already registered".into());
            }
            let mut reg = self.registered.lock().unwrap();
            if reg.contains_key(&shortcut) {
                return Err("already registered".into());
            }
            reg.insert(shortcut, action);
            Ok(())
        }

        fn unregister(&self, shortcut: Shortcut) -> Result<(), String> {
            self.registered.lock().unwrap().remove(&shortcut);
            Ok(())
        }

        fn probe(&self, shortcut: Shortcut) -> Result<(), String> {
            if self.os_occupied.lock().unwrap().contains(&shortcut)
                || self.registered.lock().unwrap().contains_key(&shortcut)
            {
                return Err("occupied".into());
            }
            Ok(())
        }
    }

    #[test]
    fn normalizes_win_slash_and_rejects_modifierless_keys() {
        let (_, norm1) = parse_accelerator("super + /").unwrap();
        assert_eq!(norm1, "Win+/");
        let (_, norm2) = parse_accelerator("shift+win+slash").unwrap();
        assert_eq!(norm2, "Win+Shift+/");
        assert!(parse_accelerator("/").is_err());
        assert!(parse_accelerator("Ctrl+A+B").is_err());
    }

    #[test]
    fn detects_self_conflict_os_conflict_and_rolls_back_atomically() {
        let reg = Arc::new(MockRegistrar::default());
        reg.occupy("Ctrl+Alt+X");

        let mut mgr = HotkeyManager::new(reg.clone());
        let initial = HotkeySettings {
            island_toggle: "Win+/".into(),
            main_toggle: "Win+Shift+/".into(),
        };
        let applied = mgr.apply(&initial).unwrap();
        assert_eq!(applied.island_toggle, "Win+/");
        assert_eq!(applied.main_toggle, "Win+Shift+/");

        // Self-conflict probe between actions.
        assert!(matches!(
            mgr.test_accelerator("win+/", Some(HotkeyAction::MainToggle)),
            Err(CoreError::HotkeyConflict(_))
        ));
        // Same action re-testing its own current binding is allowed.
        assert_eq!(
            mgr.test_accelerator("win+/", Some(HotkeyAction::IslandToggle)).unwrap(),
            "Win+/"
        );
        // OS-occupied shortcut probe fails.
        assert!(matches!(
            mgr.test_accelerator("Ctrl+Alt+X", Some(HotkeyAction::MainToggle)),
            Err(CoreError::HotkeyConflict(_))
        ));
        // Duplicate pair rejected before touching active bindings.
        assert!(matches!(
            mgr.apply(&HotkeySettings {
                island_toggle: "Ctrl+Alt+K".into(),
                main_toggle: "ctrl+alt+k".into(),
            }),
            Err(CoreError::HotkeyConflict(_))
        ));

        // Partial OS conflict on second binding rolls back cleanly to previous working bindings.
        let err = mgr
            .apply(&HotkeySettings {
                island_toggle: "Ctrl+Alt+Space".into(),
                main_toggle: "Ctrl+Alt+X".into(),
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::HotkeyConflict(_)));
        let bindings = mgr.current_bindings();
        assert_eq!(bindings.get(&HotkeyAction::IslandToggle).map(String::as_str), Some("Win+/"));
        assert_eq!(bindings.get(&HotkeyAction::MainToggle).map(String::as_str), Some("Win+Shift+/"));
        assert_eq!(reg.registered.lock().unwrap().len(), 2);
    }

    #[test]
    fn allows_swapping_and_disabling_hotkeys() {
        let reg = Arc::new(MockRegistrar::default());
        let mut mgr = HotkeyManager::new(reg.clone());
        mgr.apply(&HotkeySettings::default()).unwrap();

        // Swap island and main hotkeys cleanly.
        let swapped = mgr
            .apply(&HotkeySettings {
                island_toggle: "Win+Shift+/".into(),
                main_toggle: "Win+/".into(),
            })
            .unwrap();
        assert_eq!(swapped.island_toggle, "Win+Shift+/");
        assert_eq!(swapped.main_toggle, "Win+/");

        // Disable main_toggle with empty string.
        let partial = mgr
            .apply(&HotkeySettings {
                island_toggle: "Win+/".into(),
                main_toggle: String::new(),
            })
            .unwrap();
        assert_eq!(partial.main_toggle, "");
        assert_eq!(reg.registered.lock().unwrap().len(), 1);
    }
}
