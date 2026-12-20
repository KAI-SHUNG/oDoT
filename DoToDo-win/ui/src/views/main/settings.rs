use crate::bridge::{self, LocalSettingsDto};
use crate::components::hotkey_recorder::HotkeyRecorderRow;
use dotodo_ui::{
    Button, ButtonVariant, SegmentedControl, SegmentedOption, ToggleSwitch,
    icons::IconChevronLeft,
};
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn MainSettingsView(
    settings: ReadSignal<Option<LocalSettingsDto>>,
    on_back: Callback<()>,
    on_saved: Callback<LocalSettingsDto>,
    on_logout: Callback<()>,
) -> impl IntoView {
    let (draft, set_draft) = signal(settings.get_untracked());
    let (saving, set_saving) = signal(false);
    let (feedback, set_feedback) = signal(Option::<(bool, String)>::None);

    Effect::new(move |_| {
        if draft.get_untracked().is_none() {
            if let Some(s) = settings.get() {
                set_draft.set(Some(s));
            }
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
        <main class="win-main-shell">
            <header class="win-sub-header">
                <button type="button" class="win-back-btn" on:click=move |_| on_back.run(())>
                    <IconChevronLeft size=18 />
                    <span>"返回"</span>
                </button>
                <h2 class="win-sub-title">"设置"</h2>
                <button
                    type="button"
                    class="win-sub-right win-text-btn primary"
                    disabled=move || saving.get() || draft.get().is_none()
                    on:click=on_save
                >
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </header>

            {move || feedback.get().map(|(ok, msg)| {
                let cls = if ok { "win-status-msg ok" } else { "win-status-msg err" };
                view! { <div class=cls>{msg}</div> }
            })}

            {move || draft.get().map(|cur| {
                let cur_theme = Signal::derive(move || draft.get().map(|d| d.theme).unwrap_or_else(|| "system".into()));
                let cur_backdrop = Signal::derive(move || draft.get().map(|d| d.island.backdrop).unwrap_or_else(|| "none".into()));
                let locked = Signal::derive(move || draft.get().map(|d| d.island.position_locked).unwrap_or(true));
                let hide_fs = Signal::derive(move || draft.get().map(|d| d.island.hide_on_fullscreen).unwrap_or(true));
                let toast_on = Signal::derive(move || draft.get().map(|d| d.notify.toast).unwrap_or(true));
                let sound_on = Signal::derive(move || draft.get().map(|d| d.notify.sound).unwrap_or(true));
                let autostart = Signal::derive(move || draft.get().map(|d| d.startup.autostart).unwrap_or(true));
                let hk_island = Signal::derive(move || draft.get().map(|d| d.hotkeys.island_toggle).unwrap_or_default());
                let hk_main = Signal::derive(move || draft.get().map(|d| d.hotkeys.main_toggle).unwrap_or_default());

                view! {
                    <div class="win-sec-title">"服务器与连接（支持自定义端口）"</div>
                    <section class="win-form-card">
                        <div class="win-form-row">
                            <span class="win-form-label">"服务器地址"</span>
                            <input class="win-inline-input wide" type="url"
                                placeholder="http://127.0.0.1:8080"
                                prop:value=cur.server_url.clone()
                                on:input=move |ev| set_draft.update(|d| if let Some(s) = d { s.server_url = event_target_value(&ev); })
                            />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"Web 地址（可选）"</span>
                            <input class="win-inline-input wide" type="url"
                                placeholder="留空则沿用服务器地址"
                                prop:value=cur.web_base_url.clone().unwrap_or_default()
                                on:input=move |ev| set_draft.update(|d| if let Some(s) = d {
                                    let v = event_target_value(&ev);
                                    s.web_base_url = if v.trim().is_empty() { None } else { Some(v) };
                                })
                            />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"设备名称"</span>
                            <input class="win-inline-input wide" type="text"
                                prop:value=cur.device_name.clone()
                                on:input=move |ev| set_draft.update(|d| if let Some(s) = d { s.device_name = event_target_value(&ev); })
                            />
                        </div>
                    </section>

                    <div class="win-sec-title">"全局快捷键（点击录制并自动检测冲突）"</div>
                    <section class="win-form-card">
                        <HotkeyRecorderRow
                            label="展开/收起顶部灵动岛"
                            hint="默认 Alt+/"
                            action_key="island_toggle"
                            value=hk_island
                            on_change=Callback::new(move |v| set_draft.update(|d| if let Some(s) = d { s.hotkeys.island_toggle = v; }))
                            on_probe_feedback=on_probe_feedback
                        />
                        <div class="win-divider"></div>
                        <HotkeyRecorderRow
                            label="显示/隐藏主窗口"
                            hint="默认 Alt+Shift+/"
                            action_key="main_toggle"
                            value=hk_main
                            on_change=Callback::new(move |v| set_draft.update(|d| if let Some(s) = d { s.hotkeys.main_toggle = v; }))
                            on_probe_feedback=on_probe_feedback
                        />
                    </section>

                    <div class="win-sec-title">"顶部灵动岛外观与行为"</div>
                    <section class="win-form-card">
                        <div class="win-form-row">
                            <span class="win-form-label">"外观材质"</span>
                            <SegmentedControl
                                options=vec![
                                    SegmentedOption::new("none".to_string(), "大圆角半透"),
                                    SegmentedOption::new("acrylic".to_string(), "毛玻璃 8px"),
                                ]
                                value=cur_backdrop
                                on_change=Callback::new(move |v| set_draft.update(|d| if let Some(s) = d { s.island.backdrop = v; }))
                            />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"基础通透度"</span>
                            <div class="win-slider-wrap">
                                <input type="range" min="0.32" max="0.76" step="0.02"
                                    prop:value=move || format!("{:.2}", draft.get().map(|d| d.island.glass_alpha).unwrap_or(0.46))
                                    on:input=move |ev| {
                                        if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                            set_draft.update(|d| if let Some(s) = d { s.island.glass_alpha = v; });
                                        }
                                    }
                                />
                                <span class="win-form-val">{move || format!("{}%", (draft.get().map(|d| d.island.glass_alpha).unwrap_or(0.46) * 100.0).round() as i32)}</span>
                            </div>
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"白色隔色蒙版"</span>
                            <div class="win-slider-wrap">
                                <input type="range" min="0.00" max="0.30" step="0.02"
                                    prop:value=move || format!("{:.2}", draft.get().map(|d| d.island.glass_veil_alpha).unwrap_or(0.14))
                                    on:input=move |ev| {
                                        if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                            set_draft.update(|d| if let Some(s) = d { s.island.glass_veil_alpha = v; });
                                        }
                                    }
                                />
                                <span class="win-form-val">{move || format!("{}%", (draft.get().map(|d| d.island.glass_veil_alpha).unwrap_or(0.14) * 100.0).round() as i32)}</span>
                            </div>
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"锁定顶部位置"</span>
                            <ToggleSwitch checked=locked on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.island.position_locked = on; })) />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"全屏游戏/视频时自动隐藏"</span>
                            <ToggleSwitch checked=hide_fs on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.island.hide_on_fullscreen = on; })) />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"恢复顶部居中位置"</span>
                            <Button on_click=Callback::new(move |_| set_draft.update(|d| if let Some(s) = d { s.island.offset_x = 0; }))>"重置居中"</Button>
                        </div>
                    </section>

                    <div class="win-sec-title">"主题、通知与启动"</div>
                    <section class="win-form-card">
                        <div class="win-form-row">
                            <span class="win-form-label">"界面主题"</span>
                            <SegmentedControl
                                options=vec![
                                    SegmentedOption::new("system".to_string(), "跟随系统"),
                                    SegmentedOption::new("light".to_string(), "浅色"),
                                    SegmentedOption::new("dark".to_string(), "深色"),
                                ]
                                value=cur_theme
                                on_change=Callback::new(move |v| set_draft.update(|d| if let Some(s) = d { s.theme = v; }))
                            />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"桌面 Toast 提醒"</span>
                            <ToggleSwitch checked=toast_on on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.notify.toast = on; })) />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"提醒提示音"</span>
                            <ToggleSwitch checked=sound_on on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.notify.sound = on; })) />
                        </div>
                        <div class="win-divider"></div>
                        <div class="win-form-row">
                            <span class="win-form-label">"开机静默自启"</span>
                            <ToggleSwitch checked=autostart on_change=Callback::new(move |on| set_draft.update(|d| if let Some(s) = d { s.startup.autostart = on; })) />
                        </div>
                    </section>

                    <section class="win-form-card">
                        <Button variant=ButtonVariant::Danger class="win-danger-btn" on_click=on_logout>
                            "退出登录"
                        </Button>
                    </section>
                }
            })}
        </main>
    }
}
