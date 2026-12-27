use crate::notify::{
    APP_USER_MODEL_ID, Notifier, ToastAction, build_toast_xml, parse_toast_activation_args,
};
use protocol::NotificationPayload;
use tokio::sync::mpsc;

/// Windows WinRT interactive Toast notifier (`ToastNotificationManager::CreateToastNotifierWithId`).
/// Non-Windows builds compile cleanly as a harmless no-op so cross-platform unit tests work.
pub struct WinToastNotifier {
    action_tx: mpsc::UnboundedSender<ToastAction>,
}

impl WinToastNotifier {
    pub fn new(action_tx: mpsc::UnboundedSender<ToastAction>) -> Self {
        register_app_user_model_id();
        Self { action_tx }
    }
}

#[cfg(windows)]
fn register_app_user_model_id() {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let aumid_w: Vec<u16> = APP_USER_MODEL_ID
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: null-terminated UTF-16 AUMID string passed to Win32 Shell API.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(aumid_w.as_ptr());
    }

    // Ensure HKCU AppUserModelId DisplayName exists so unpacked/dev runs also display "oDoT"
    // cleanly in Windows Action Center without requiring MSIX packaging.
    let key_path: Vec<u16> = format!("Software\\Classes\\AppUserModelId\\{APP_USER_MODEL_ID}\0")
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = "DisplayName\0".encode_utf16().collect();
    let display_name: Vec<u16> = "oDoT\0".encode_utf16().collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: standard HKCU registry create/set under current user hive.
    unsafe {
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key_path.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        );
        if status == 0 && !hkey.is_null() {
            let _ = RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                display_name.as_ptr().cast(),
                (display_name.len() * std::mem::size_of::<u16>()) as u32,
            );
            let _ = RegCloseKey(hkey);
        }
    }
}

#[cfg(not(windows))]
fn register_app_user_model_id() {}

#[cfg(windows)]
impl Notifier for WinToastNotifier {
    fn show(&self, payload: &NotificationPayload, sound: bool) -> Result<(), String> {
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::Foundation::TypedEventHandler;
        use windows::UI::Notifications::{
            ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
        };
        use windows::core::{HSTRING, Interface};

        let xml_str = build_toast_xml(payload, sound);
        let doc = XmlDocument::new().map_err(|e| format!("XmlDocument::new failed: {e}"))?;
        doc.LoadXml(&HSTRING::from(xml_str))
            .map_err(|e| format!("XmlDocument::LoadXml failed: {e}"))?;

        let toast = ToastNotification::CreateToastNotification(&doc)
            .map_err(|e| format!("CreateToastNotification failed: {e}"))?;

        let tx = self.action_tx.clone();
        let fallback_target = payload.target;
        let fallback_nid = payload.notification_id;
        let fallback_requires_ack = payload.requires_ack();
        let handler = TypedEventHandler::<ToastNotification, windows::core::IInspectable>::new(
            move |_sender, args| {
                let parsed = args
                    .as_ref()
                    .and_then(|insp| insp.cast::<ToastActivatedEventArgs>().ok())
                    .and_then(|ev| ev.Arguments().ok())
                    .and_then(|s| parse_toast_activation_args(&s.to_string()))
                    .unwrap_or(ToastAction::Open {
                        target: fallback_target,
                        notification_id: Some(fallback_nid),
                        requires_ack: fallback_requires_ack,
                    });
                let _ = tx.send(parsed);
                Ok(())
            },
        );
        let _ = toast.Activated(&handler);

        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
            APP_USER_MODEL_ID,
        ))
        .map_err(|e| format!("CreateToastNotifierWithId failed: {e}"))?;
        notifier
            .Show(&toast)
            .map_err(|e| format!("ToastNotifier::Show failed: {e}"))?;
        Ok(())
    }
}

#[cfg(not(windows))]
impl Notifier for WinToastNotifier {
    fn show(&self, _payload: &NotificationPayload, _sound: bool) -> Result<(), String> {
        Ok(())
    }
}
