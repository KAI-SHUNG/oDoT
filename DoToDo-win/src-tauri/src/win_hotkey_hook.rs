//! Lightweight Win32 `WH_KEYBOARD_LL` fallback used ONLY for `Win+...` shortcuts that Windows
//! reserves via `RegisterHotKey` (for example `Win+/` on Chinese Windows IME).
//! Non-`Win` shortcuts always use native `RegisterHotKey` via `tauri-plugin-global-shortcut`.

use crate::hotkeys::HotkeyAction;
use std::sync::Arc;
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

const MOD_WIN: u8 = 1 << 0;
const MOD_CTRL: u8 = 1 << 1;
const MOD_ALT: u8 = 1 << 2;
const MOD_SHIFT: u8 = 1 << 3;

pub fn shortcut_to_vk_and_mods(shortcut: Shortcut) -> Option<(u32, u8)> {
    let vk = code_to_vk(shortcut.key)?;
    let mut mask = 0u8;
    if shortcut.mods.contains(Modifiers::SUPER) {
        mask |= MOD_WIN;
    }
    if shortcut.mods.contains(Modifiers::CONTROL) {
        mask |= MOD_CTRL;
    }
    if shortcut.mods.contains(Modifiers::ALT) {
        mask |= MOD_ALT;
    }
    if shortcut.mods.contains(Modifiers::SHIFT) {
        mask |= MOD_SHIFT;
    }
    Some((vk, mask))
}

fn code_to_vk(code: Code) -> Option<u32> {
    Some(match code {
        Code::Slash => 0xBF,        // VK_OEM_2 ('/')
        Code::Backslash => 0xDC,    // VK_OEM_5
        Code::Space => 0x20,        // VK_SPACE
        Code::Backquote => 0xC0,    // VK_OEM_3
        Code::Minus => 0xBD,        // VK_OEM_MINUS
        Code::Equal => 0xBB,        // VK_OEM_PLUS
        Code::BracketLeft => 0xDB,  // VK_OEM_4
        Code::BracketRight => 0xDD, // VK_OEM_6
        Code::Semicolon => 0xBA,    // VK_OEM_1
        Code::Quote => 0xDE,        // VK_OEM_7
        Code::Comma => 0xBC,        // VK_OEM_COMMA
        Code::Period => 0xBE,       // VK_OEM_PERIOD
        Code::Tab => 0x09,
        Code::Enter => 0x0D,
        Code::KeyA => 0x41,
        Code::KeyB => 0x42,
        Code::KeyC => 0x43,
        Code::KeyD => 0x44,
        Code::KeyE => 0x45,
        Code::KeyF => 0x46,
        Code::KeyG => 0x47,
        Code::KeyH => 0x48,
        Code::KeyI => 0x49,
        Code::KeyJ => 0x4A,
        Code::KeyK => 0x4B,
        Code::KeyL => 0x4C,
        Code::KeyM => 0x4D,
        Code::KeyN => 0x4E,
        Code::KeyO => 0x4F,
        Code::KeyP => 0x50,
        Code::KeyQ => 0x51,
        Code::KeyR => 0x52,
        Code::KeyS => 0x53,
        Code::KeyT => 0x54,
        Code::KeyU => 0x55,
        Code::KeyV => 0x56,
        Code::KeyW => 0x57,
        Code::KeyX => 0x58,
        Code::KeyY => 0x59,
        Code::KeyZ => 0x5A,
        Code::Digit0 => 0x30,
        Code::Digit1 => 0x31,
        Code::Digit2 => 0x32,
        Code::Digit3 => 0x33,
        Code::Digit4 => 0x34,
        Code::Digit5 => 0x35,
        Code::Digit6 => 0x36,
        Code::Digit7 => 0x37,
        Code::Digit8 => 0x38,
        Code::Digit9 => 0x39,
        Code::F1 => 0x70,
        Code::F2 => 0x71,
        Code::F3 => 0x72,
        Code::F4 => 0x73,
        Code::F5 => 0x74,
        Code::F6 => 0x75,
        Code::F7 => 0x76,
        Code::F8 => 0x77,
        Code::F9 => 0x78,
        Code::F10 => 0x79,
        Code::F11 => 0x7A,
        Code::F12 => 0x7B,
        _ => return None,
    })
}

pub fn can_handle(shortcut: Shortcut) -> bool {
    shortcut.mods.contains(Modifiers::SUPER) && shortcut_to_vk_and_mods(shortcut).is_some()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, Once, OnceLock};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, MSG, SetWindowsHookExW,
        TranslateMessage, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    type TriggerCb = Arc<dyn Fn(HotkeyAction) + Send + Sync>;

    #[derive(Default)]
    struct HookRegistry {
        bindings: HashMap<(u32, u8), (HotkeyAction, TriggerCb)>,
        /// Tracks keys currently held down so holding `Win+/` fires only once per press.
        pressed_vks: HashSet<u32>,
    }

    static REGISTRY: OnceLock<Mutex<HookRegistry>> = OnceLock::new();
    static HOOK_THREAD: Once = Once::new();

    fn registry() -> &'static Mutex<HookRegistry> {
        REGISTRY.get_or_init(|| Mutex::new(HookRegistry::default()))
    }

    fn ensure_hook_thread() {
        HOOK_THREAD.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("dotodo-win-hotkey-hook".into())
                .spawn(|| unsafe {
                    let hook = SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(ll_keyboard_proc),
                        std::ptr::null_mut(),
                        0,
                    );
                    if hook.is_null() {
                        tracing::warn!("failed to install WH_KEYBOARD_LL fallback hook");
                        return;
                    }
                    let mut msg: MSG = std::mem::zeroed();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                });
        });
    }

    fn key_down(vk: u16) -> bool {
        // SAFETY: read-only keyboard state query.
        unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
    }

    fn current_mod_mask() -> u8 {
        let mut mask = 0u8;
        if key_down(VK_LWIN) || key_down(VK_RWIN) {
            mask |= MOD_WIN;
        }
        if key_down(VK_CONTROL) {
            mask |= MOD_CTRL;
        }
        if key_down(VK_MENU) {
            mask |= MOD_ALT;
        }
        if key_down(VK_SHIFT) {
            mask |= MOD_SHIFT;
        }
        mask
    }

    unsafe extern "system" fn ll_keyboard_proc(
        n_code: i32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        if n_code >= 0 && l_param != 0 {
            let kb = unsafe { &*(l_param as *const KBDLLHOOKSTRUCT) };
            let vk = kb.vkCode;
            let msg = w_param as u32;

            if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                if let Ok(mut reg) = registry().lock() {
                    reg.pressed_vks.remove(&vk);
                }
            } else if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                let mods = current_mod_mask();
                let matched = if let Ok(mut reg) = registry().lock() {
                    if let Some((action, cb)) = reg.bindings.get(&(vk, mods)).cloned() {
                        let first_press = reg.pressed_vks.insert(vk);
                        Some((first_press, action, cb))
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some((first_press, action, cb)) = matched {
                    if first_press {
                        // Dispatch off the low-level hook thread to avoid Windows hook timeout.
                        std::thread::spawn(move || cb(action));
                    }
                    return 1; // Swallow so Windows IME / Shell does not also handle Win+/.
                }
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param) }
    }

    pub fn register(
        shortcut: Shortcut,
        action: HotkeyAction,
        cb: TriggerCb,
    ) -> Result<(), String> {
        let (vk, mods) = shortcut_to_vk_and_mods(shortcut)
            .ok_or_else(|| "unsupported key for Win hook".to_string())?;
        ensure_hook_thread();
        let mut reg = registry().lock().unwrap();
        if reg.bindings.contains_key(&(vk, mods)) {
            return Err("already registered in Win hook".into());
        }
        reg.bindings.insert((vk, mods), (action, cb));
        Ok(())
    }

    pub fn unregister(shortcut: Shortcut) {
        if let Some((vk, mods)) = shortcut_to_vk_and_mods(shortcut) {
            if let Ok(mut reg) = registry().lock() {
                reg.bindings.remove(&(vk, mods));
                reg.pressed_vks.remove(&vk);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn register(
        _shortcut: Shortcut,
        _action: HotkeyAction,
        _cb: Arc<dyn Fn(HotkeyAction) + Send + Sync>,
    ) -> Result<(), String> {
        Err("Win hook unsupported on this OS".into())
    }
    pub fn unregister(_shortcut: Shortcut) {}
}

pub use imp::{register, unregister};
