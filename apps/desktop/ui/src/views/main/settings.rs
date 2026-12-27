use crate::bridge::{
    self, AppMode, ConnectServerResult, HotkeyAction, LocalSettings, PlatformCapabilities,
    ThemePref, UpdateCheckResult,
};
use crate::components::hotkey_recorder::HotkeyRecorderRow;
use crate::components::mode_section::ModeAndServerSection;
use crate::components::update_section::UpdateSection;
use leptos::prelude::*;
use ui::{
    Button, ButtonVariant, SegmentedControl, SegmentedOption, SubpageHeader, ToggleSwitch,
};
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn MainSettingsView(
    app_mode: ReadSignal<AppMode>,
    local_item_count: ReadSignal<usize>,
    settings: ReadSignal<Option<LocalSettings>>,
    cached_update: ReadSignal<Option<UpdateCheckResult>>,
    on_back: Callback<()>,
    on_saved: Callback<LocalSettings>,
    on_connected_server: Callback<ConnectServerResult>,
    on_logout: Callback<()>,
) -> impl IntoView {
    let (draft, set_draft) = signal(settings.get_untracked());
    let (caps, set_caps) = signal(Option::<PlatformCapabilities>::None);
    let (saving, set_saving) = signal(false);
    let (feedback, set_feedback) = signal(Option::<(bool, String)>::None);

    Effect::new(move |_| {
        spawn_local(async move {
            if let Ok(c) = bridge::fetch_platform_capabilities().await {
                set_caps.set(Some(c));
            }
        });
    });

    Effect::new(move |_| {
        if draft.get_untracked().is_none()
            && let Some(s) = settings.get()
        {
            set_draft.set(Some(s));
        }
    });

    let on_save = move |_| {
        let Some(cur) = draft.get_untracked() else {
            return;
        };
        if saving.get_untracked() {
            return;
        }
        set_saving.set(true);
        set_feedback.set(None);
        spawn_local(async move {
            match bridge::save_settings(cur).await {
                Ok(saved) => {
                    bridge::apply_theme_and_glass(&saved);
                    set_draft.set(Some(saved.clone()));
                    on_saved.run(saved);
                    set_feedback.set(Some((true, "设置已保存并立即生效".into())));
                }
                Err(err) => set_feedback.set(Some((false, err.to_string()))),
            }
            set_saving.set(false);
        });
    };

    let on_probe_feedback = Callback::new(move |msg: (bool, String)| set_feedback.set(Some(msg)));

    view! {
        <main class="dtd-main-stack">
            <SubpageHeader title="设置" on_back=on_back>
                <button
                    type="button"
                    class="dtd-text-btn dtd-text-btn-primary"
                    disabled=move || saving.get() || draft.get().is_none()
                    on:click=on_save
                >
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </SubpageHeader>

            {move || feedback.get().map(|(ok, msg)| {
                let cls = if ok { "dtd-status-msg is-ok" } else { "dtd-status-msg is-err" };
                view! { <div class=cls>{msg}</div> }
            })}

            <ModeAndServerSection
                app_mode=app_mode
                local_item_count=local_item_count
                draft=draft
                set_draft=set_draft
                on_feedback=on_probe_feedback
                on_connected_server=on_connected_server
            />

            {move || draft.get().map(|_| {
                let cur_theme = Signal::derive(move || {
                    draft.get().map(|d| d.theme.as_str().to_string()).unwrap_or_else(|| "system".into())
                });
                let locked = Signal::derive(move || draft.get().map(|d| d.island.position_locked).unwrap_or(true));
                let hide_fs = Signal::derive(move || draft.get().map(|d| d.island.hide_on_fullscreen).unwrap_or(true));
                let toast_on = Signal::derive(move || draft.get().map(|d| d.notify.toast).unwrap_or(true));
                let sound_on = Signal::derive(move || draft.get().map(|d| d.notify.sound).unwrap_or(true));
                let autostart = Signal::derive(move || draft.get().map(|d| d.startup.autostart).unwrap_or(true));
                let auto_update = Signal::derive(move || draft.get().map(|d| d.update.auto_check).unwrap_or(true));
                let hk_island = Signal::derive(move || draft.get().map(|d| d.hotkeys.island_toggle).unwrap_or_default());
                let hk_main = Signal::derive(move || draft.get().map(|d| d.hotkeys.main_toggle).unwrap_or_default());

                view! {
                    <div class="win-sec-title">"全局快捷键（点击录制并自动检测冲突）"</div>
                    <section class="dtd-form-card">
                        <HotkeyRecorderRow
                            label="展开/收起顶部灵动岛"
                            hint="默认 Alt+/"
                            action=HotkeyAction::IslandToggle
                            value=hk_island
                            on_change=Callback::new(move |v| set_draft.update(|d| if let Some(s) = d { s.hotkeys.island_toggle = v; }))
                            on_probe_feedback=on_probe_feedback
                        />
                        <div class="dtd-form-divider"></div>
                        <HotkeyRecorderRow
                            label="显示/隐藏主窗口"
                            hint="默认 Alt+Shift+/"
                            action=HotkeyAction::MainToggle
                            value=hk_main
                            on_change=Callback::new(move |v| set_draft.update(|d| if let Some(s) = d { s.hotkeys.main_toggle = v; }))
                            on_probe_feedback=on_probe_feedback
                        />
                    </section>

                    <div class="win-sec-title">"顶部灵动岛外观与行为"</div>
                    {move || caps.get().and_then(|c| c.island_reason).map(|reason| {
                        view! { <div class="dtd-status-msg">{reason}</div> }
                    })}
                    <Show when=move || caps.get().map(|c| c.island_supported).unwrap_or(true)>
                    <section class="dtd-form-card">
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"基础通透度"</span>
                            <div class="win-slider-wrap">
                                <input type="range" min="0.32" max="0.76" step="0.02"
                                    prop:value=move || format!("{:.2}", draft.get().map(|d| d.island.glass_alpha).unwrap_or(0.64))
                                    on:input=move |ev| {
                                        if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                            set_draft.update(|d| if let Some(s) = d { s.island.glass_alpha = v; });
                                        }
                                    }
                                />
                                <span class="dtd-form-value">{move || format!("{}%", (draft.get().map(|d| d.island.glass_alpha).unwrap_or(0.64) * 100.0).round() as i32)}</span>
                            </div>
                        </div>
                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"白色隔色蒙版"</span>
                            <div class="win-slider-wrap">
                                <input type="range" min="0.00" max="0.30" step="0.02"
                                    prop:value=move || format!("{:.2}", draft.get().map(|d| d.island.glass_veil_alpha).unwrap_or(0.20))
                                    on:input=move |ev| {
                                        if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                            set_draft.update(|d| if let Some(s) = d { s.island.glass_veil_alpha = v; });
                                        }
                                    }
                                />
                                <span class="dtd-form-value">{move || format!("{}%", (draft.get().map(|d| d.island.glass_veil_alpha).unwrap_or(0.20) * 100.0).round() as i32)}</span>
                            </div>
                        </div>
                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <div class="dtd-form-stack">
                                <span class="dtd-form-label">"锁定顶部位置"</span>
                                <span class="dtd-form-sub">"解锁后按住胶囊左右拖动，靠近居中自动吸附"</span>
                            </div>
                            <ToggleSwitch checked=locked on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.island.position_locked = on; })) />
                        </div>
                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"全屏游戏/视频时自动隐藏"</span>
                            <ToggleSwitch checked=hide_fs on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.island.hide_on_fullscreen = on; })) />
                        </div>
                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"恢复顶部居中位置"</span>
                            <Button on_click=Callback::new(move |_| set_draft.update(|d| if let Some(s) = d { s.island.offset_x = 0; }))>"重置居中"</Button>
                        </div>
                    </section>
                    </Show>

                    <div class="win-sec-title">"主题、通知与启动"</div>
                    <section class="dtd-form-card">
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"界面主题"</span>
                            <SegmentedControl
                                options=vec![
                                    SegmentedOption::new("system".to_string(), "跟随系统"),
                                    SegmentedOption::new("light".to_string(), "浅色"),
                                    SegmentedOption::new("dark".to_string(), "深色"),
                                ]
                                value=cur_theme
                                on_change=Callback::new(move |v: String| set_draft.update(|d| if let Some(s) = d { s.theme = ThemePref::from_str_lossy(&v); }))
                            />
                        </div>
                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"桌面系统提醒"</span>
                            <ToggleSwitch checked=toast_on on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.notify.toast = on; })) />
                        </div>
                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"提醒提示音"</span>
                            <ToggleSwitch checked=sound_on on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.notify.sound = on; })) />
                        </div>
                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"开机静默自启"</span>
                            <ToggleSwitch checked=autostart on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.startup.autostart = on; })) />
                        </div>
                    </section>

                    <UpdateSection
                        cached_update=cached_update
                        auto_check=auto_update
                        on_toggle_auto_check=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.update.auto_check = on; }))
                        on_ignored=Callback::new(move |saved: LocalSettings| {
                            set_draft.set(Some(saved.clone()));
                            on_saved.run(saved);
                        })
                        on_feedback=on_probe_feedback
                    />

                    <section class="dtd-form-card">
                        <Button variant=ButtonVariant::Danger class="dtd-danger-btn" on_click=on_logout>
                            {move || if app_mode.get() == AppMode::Local { "切换运行模式（返回入口页）" } else { "退出登录" }}
                        </Button>
                    </section>
                }
            })}
        </main>
    }
}
