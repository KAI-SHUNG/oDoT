use crate::island::state_machine::IslandInput;
use crate::settings::LocalSettings;
use crate::state::AppState;
use crate::windows::{open_main_settings, toggle_main_window};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime};

const MENU_ISLAND: &str = "tray_island";
const MENU_MAIN: &str = "tray_main";
const MENU_LOCK: &str = "tray_lock";
const MENU_FULLSCREEN: &str = "tray_fullscreen";
const MENU_SETTINGS: &str = "tray_settings";
const MENU_UPDATE: &str = "tray_update";
const MENU_OPEN_WEB: &str = "tray_open_web";
const MENU_QUIT: &str = "tray_quit";

pub struct TrayHandles<R: Runtime> {
    lock_item: CheckMenuItem<R>,
    fullscreen_item: CheckMenuItem<R>,
    update_item: MenuItem<R>,
}

impl<R: Runtime> Clone for TrayHandles<R> {
    fn clone(&self) -> Self {
        Self {
            lock_item: self.lock_item.clone(),
            fullscreen_item: self.fullscreen_item.clone(),
            update_item: self.update_item.clone(),
        }
    }
}

impl<R: Runtime> TrayHandles<R> {
    pub fn sync_from_settings(&self, settings: &LocalSettings) {
        let _ = self.lock_item.set_checked(settings.island.position_locked);
        let _ = self
            .fullscreen_item
            .set_checked(settings.island.hide_on_fullscreen);
    }

    pub fn set_update_available(&self, version: Option<&str>) {
        let label = match version {
            Some(ver) if !ver.trim().is_empty() => format!("发现新版本 v{}…", ver.trim()),
            _ => "检查更新…".into(),
        };
        let _ = self.update_item.set_text(label);
    }
}

/// Build the silent system tray icon and context menu per `docs/06-desktop.md §9`.
pub fn setup_tray<R: Runtime>(
    app: &AppHandle<R>,
    settings: &LocalSettings,
) -> tauri::Result<TrayHandles<R>> {
    let island_supported = crate::platform::platform_capabilities().island_supported;
    let island_item = MenuItem::with_id(
        app,
        MENU_ISLAND,
        "展开 / 收起灵动岛",
        island_supported,
        None::<&str>,
    )?;
    let main_item = MenuItem::with_id(app, MENU_MAIN, "显示 / 隐藏主体", true, None::<&str>)?;
    let lock_item = CheckMenuItem::with_id(
        app,
        MENU_LOCK,
        "锁定灵动岛位置",
        island_supported,
        settings.island.position_locked,
        None::<&str>,
    )?;
    let fullscreen_item = CheckMenuItem::with_id(
        app,
        MENU_FULLSCREEN,
        "全屏时隐藏灵动岛",
        island_supported,
        settings.island.hide_on_fullscreen,
        None::<&str>,
    )?;
    let settings_item = MenuItem::with_id(app, MENU_SETTINGS, "设置…", true, None::<&str>)?;
    let update_item = MenuItem::with_id(app, MENU_UPDATE, "检查更新…", true, None::<&str>)?;
    let web_item = MenuItem::with_id(app, MENU_OPEN_WEB, "打开网页版", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "退出 oDoT", true, None::<&str>)?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let menu = Menu::with_items(
        app,
        &[
            &island_item,
            &main_item,
            &sep1,
            &lock_item,
            &fullscreen_item,
            &settings_item,
            &update_item,
            &web_item,
            &sep2,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("odot-tray")
        .tooltip("oDoT")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_ISLAND => {
                if let Some(state) = app.try_state::<AppState>() {
                    let cfg = state.settings().island;
                    state.island().dispatch(app, &cfg, IslandInput::HotkeyToggle);
                }
            }
            MENU_MAIN => toggle_main_window(app),
            MENU_LOCK => {
                if let Some(state) = app.try_state::<AppState>() {
                    let _ = state.update_settings_in_place(|next| {
                        next.island.position_locked = !next.island.position_locked;
                    });
                }
            }
            MENU_FULLSCREEN => {
                if let Some(state) = app.try_state::<AppState>() {
                    let _ = state.update_settings_in_place(|next| {
                        next.island.hide_on_fullscreen = !next.island.hide_on_fullscreen;
                    });
                }
            }
            MENU_SETTINGS | MENU_UPDATE => open_main_settings(app),
            MENU_OPEN_WEB => {
                if let Some(state) = app.try_state::<AppState>() {
                    let s = state.settings();
                    if let Some(url) = s.effective_web_url() {
                        crate::platform::open_external_url(url);
                    }
                }
            }
            MENU_QUIT => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.shutdown();
                }
                app.exit(0);
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;

    Ok(TrayHandles {
        lock_item,
        fullscreen_item,
        update_item,
    })
}
