use crate::core::error::CoreError;
use crate::hotkeys::{HotkeyAction, HotkeyManager};
use crate::settings::{
    LocalSettings, SettingsError, save_settings_atomic, validate_and_normalize_settings,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub type SettingsHook = Arc<dyn Fn(&LocalSettings) + Send + Sync>;

/// Narrow persistence abstraction so disk-failure rollback & concurrency tests require no
/// OS filesystem permission tricks.
pub trait SettingsPersistence: Send + Sync {
    fn save(&self, settings: &LocalSettings) -> Result<(), SettingsError>;
}

pub struct AtomicFileSettingsPersistence {
    path: PathBuf,
}

impl AtomicFileSettingsPersistence {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl SettingsPersistence for AtomicFileSettingsPersistence {
    fn save(&self, settings: &LocalSettings) -> Result<(), SettingsError> {
        save_settings_atomic(&self.path, settings)
    }
}

struct SettingsInner {
    settings: LocalSettings,
    hotkeys: HotkeyManager,
}

/// Serialized coordinator for local settings validation, global hotkey rebinding (with rollback
/// on both OS conflict and disk write failure), atomic persistence, and change notifications.
pub struct SettingsService {
    persistence: Arc<dyn SettingsPersistence>,
    inner: Mutex<SettingsInner>,
    on_settings_changed: Mutex<Option<SettingsHook>>,
}

impl SettingsService {
    pub fn new(
        settings_path: PathBuf,
        initial_settings: LocalSettings,
        hotkeys: HotkeyManager,
    ) -> Self {
        Self::with_persistence(
            Arc::new(AtomicFileSettingsPersistence::new(settings_path)),
            initial_settings,
            hotkeys,
        )
    }

    pub fn with_persistence(
        persistence: Arc<dyn SettingsPersistence>,
        initial_settings: LocalSettings,
        hotkeys: HotkeyManager,
    ) -> Self {
        Self {
            persistence,
            inner: Mutex::new(SettingsInner {
                settings: initial_settings,
                hotkeys,
            }),
            on_settings_changed: Mutex::new(None),
        }
    }

    pub fn set_hook(&self, hook: SettingsHook) {
        *self.on_settings_changed.lock().unwrap() = Some(hook);
    }

    pub fn get(&self) -> LocalSettings {
        self.inner.lock().unwrap().settings.clone()
    }

    pub fn register_initial_hotkeys(&self) -> Vec<CoreError> {
        let mut guard = self.inner.lock().unwrap();
        let hotkeys = guard.settings.hotkeys.clone();
        guard.hotkeys.apply_startup(&hotkeys)
    }

    pub fn test_accelerator(
        &self,
        accelerator: &str,
        for_action: Option<HotkeyAction>,
    ) -> Result<String, CoreError> {
        self.inner
            .lock()
            .unwrap()
            .hotkeys
            .test_accelerator(accelerator, for_action)
    }

    /// Validate, rebind global hotkeys (atomically rolling back if either rebind or disk save
    /// fails), persist to disk, and notify hooks. Returns `(saved, server_url_changed)`.
    pub fn update(&self, mut next: LocalSettings) -> Result<(LocalSettings, bool), CoreError> {
        validate_and_normalize_settings(&mut next)?;
        let (saved, server_url_changed) = {
            let mut guard = self.inner.lock().unwrap();
            let old = guard.settings.clone();
            if next.device_id.trim().is_empty() && !old.device_id.trim().is_empty() {
                next.device_id = old.device_id.clone();
            }
            let hotkeys_changed = next.hotkeys != old.hotkeys;

            if hotkeys_changed {
                let applied = guard.hotkeys.apply(&next.hotkeys)?;
                next.hotkeys = applied;
            }

            if let Err(err) = self.persistence.save(&next) {
                if hotkeys_changed {
                    let _ = guard.hotkeys.apply(&old.hotkeys);
                }
                return Err(CoreError::from(err));
            }

            let url_changed = next.server_url != old.server_url;
            guard.settings = next.clone();
            (next, url_changed)
        };

        self.notify(&saved);
        Ok((saved, server_url_changed))
    }

    /// Mutate the latest settings in place under the write lock (preventing stale-snapshot
    /// clobbering during concurrent updates such as tray toggles, drag end, or login).
    pub fn update_in_place<F>(&self, mutate: F) -> Result<(LocalSettings, bool), CoreError>
    where
        F: FnOnce(&mut LocalSettings),
    {
        let (saved, server_url_changed) = {
            let mut guard = self.inner.lock().unwrap();
            let old = guard.settings.clone();
            let mut next = old.clone();
            mutate(&mut next);
            validate_and_normalize_settings(&mut next)?;

            let hotkeys_changed = next.hotkeys != old.hotkeys;
            if hotkeys_changed {
                let applied = guard.hotkeys.apply(&next.hotkeys)?;
                next.hotkeys = applied;
            }

            if let Err(err) = self.persistence.save(&next) {
                if hotkeys_changed {
                    let _ = guard.hotkeys.apply(&old.hotkeys);
                }
                return Err(CoreError::from(err));
            }

            let url_changed = next.server_url != old.server_url;
            guard.settings = next.clone();
            (next, url_changed)
        };

        self.notify(&saved);
        Ok((saved, server_url_changed))
    }

    /// Persist resized Main window logical dimensions against the latest in-memory settings
    /// under the write lock so a resize can never overwrite concurrent settings changes.
    pub fn save_main_window_size(&self, width: u32, height: u32) {
        let mut guard = self.inner.lock().unwrap();
        let mut candidate = guard.settings.clone();
        candidate.main_window.width = width;
        candidate.main_window.height = height;
        candidate.clamp_bounds();
        if guard.settings.main_window == candidate.main_window {
            return;
        }
        if let Err(err) = self.persistence.save(&candidate) {
            tracing::warn!("failed to persist main window size: {err}");
            return;
        }
        guard.settings.main_window = candidate.main_window;
    }

    fn notify(&self, settings: &LocalSettings) {
        if let Some(hook) = self.on_settings_changed.lock().unwrap().clone() {
            hook(settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::{HotkeyRegistrar, parse_accelerator};
    use crate::settings::ThemePref;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri_plugin_global_shortcut::Shortcut;

    #[derive(Default)]
    struct StubRegistrar {
        occupied: Mutex<HashSet<Shortcut>>,
        registered: Mutex<HashMap<Shortcut, HotkeyAction>>,
    }

    impl HotkeyRegistrar for StubRegistrar {
        fn register(&self, sc: Shortcut, action: HotkeyAction) -> Result<(), String> {
            if self.occupied.lock().unwrap().contains(&sc) {
                return Err("occupied".into());
            }
            self.registered.lock().unwrap().insert(sc, action);
            Ok(())
        }
        fn unregister(&self, sc: Shortcut) -> Result<(), String> {
            self.registered.lock().unwrap().remove(&sc);
            Ok(())
        }
        fn probe(&self, sc: Shortcut) -> Result<(), String> {
            if self.occupied.lock().unwrap().contains(&sc)
                || self.registered.lock().unwrap().contains_key(&sc)
            {
                return Err("occupied".into());
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct MemoryPersistence {
        fail_writes: AtomicBool,
        saved: Mutex<Option<LocalSettings>>,
    }

    impl SettingsPersistence for MemoryPersistence {
        fn save(&self, settings: &LocalSettings) -> Result<(), SettingsError> {
            if self.fail_writes.load(Ordering::SeqCst) {
                return Err(SettingsError::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "read-only disk",
                )));
            }
            *self.saved.lock().unwrap() = Some(settings.clone());
            Ok(())
        }
    }

    #[test]
    fn rolls_back_rebound_hotkeys_when_disk_persistence_fails() {
        let reg = Arc::new(StubRegistrar::default());
        let persistence = Arc::new(MemoryPersistence::default());
        let svc = SettingsService::with_persistence(
            persistence.clone(),
            LocalSettings::default(),
            HotkeyManager::new(reg.clone()),
        );
        assert!(svc.register_initial_hotkeys().is_empty());

        let (orig_island_sc, _) = parse_accelerator("Alt+/").unwrap();
        let (new_island_sc, _) = parse_accelerator("Ctrl+Alt+K").unwrap();
        assert!(reg.registered.lock().unwrap().contains_key(&orig_island_sc));

        // Fail disk save after hotkey rebind succeeds -> must roll back to Alt+/!
        persistence.fail_writes.store(true, Ordering::SeqCst);
        let mut next = svc.get();
        next.hotkeys.island_toggle = "Ctrl+Alt+K".into();
        let err = svc.update(next).unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)));

        assert_eq!(svc.get().hotkeys.island_toggle, "Alt+/");
        let reg_map = reg.registered.lock().unwrap();
        assert!(reg_map.contains_key(&orig_island_sc));
        assert!(!reg_map.contains_key(&new_island_sc));
    }

    #[test]
    fn validates_url_and_rolls_back_conflicting_hotkeys() {
        let reg = Arc::new(StubRegistrar::default());
        let (occupied_sc, _) = parse_accelerator("Ctrl+Alt+Z").unwrap();
        reg.occupied.lock().unwrap().insert(occupied_sc);

        let persistence = Arc::new(MemoryPersistence::default());
        let svc = SettingsService::with_persistence(
            persistence,
            LocalSettings::default(),
            HotkeyManager::new(reg),
        );
        assert!(svc.register_initial_hotkeys().is_empty());

        let mut s = svc.get();
        s.server_url = "http://127.0.0.1:8787/api/v1/".into();
        s.web_base_url = Some("http://127.0.0.1:5173/api/v1/".into());
        let (saved, url_changed) = svc.update(s).unwrap();
        assert!(url_changed);
        assert_eq!(saved.server_url, "http://127.0.0.1:8787");
        assert_eq!(
            saved.web_base_url.as_deref(),
            Some("http://127.0.0.1:5173/api/v1")
        );

        let mut bad_url = svc.get();
        bad_url.server_url = "not-a-url".into();
        assert!(matches!(svc.update(bad_url), Err(CoreError::Validation(_))));

        let mut conflict = svc.get();
        conflict.hotkeys.island_toggle = "Ctrl+Alt+Z".into();
        assert!(matches!(
            svc.update(conflict),
            Err(CoreError::HotkeyConflict(_))
        ));
        assert_eq!(svc.get().hotkeys.island_toggle, "Alt+/");
    }

    #[test]
    fn save_main_window_size_preserves_latest_settings_without_clobbering() {
        let reg = Arc::new(StubRegistrar::default());
        let persistence = Arc::new(MemoryPersistence::default());
        let svc = SettingsService::with_persistence(
            persistence.clone(),
            LocalSettings::default(),
            HotkeyManager::new(reg),
        );

        let mut updated = svc.get();
        updated.server_url = "https://todo.example.com:8443".into();
        updated.theme = ThemePref::Dark;
        svc.update(updated).unwrap();

        svc.save_main_window_size(420, 700);

        let on_disk = persistence.saved.lock().unwrap().clone().unwrap();
        assert_eq!(on_disk.server_url, "https://todo.example.com:8443");
        assert_eq!(on_disk.theme, ThemePref::Dark);
        assert_eq!(on_disk.main_window.width, 420);
        assert_eq!(on_disk.main_window.height, 700);
        assert_eq!(svc.get(), on_disk);
    }
}
