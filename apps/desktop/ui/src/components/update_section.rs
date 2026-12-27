use crate::bridge::{self, LocalSettings, UpdateCheckResult};
use leptos::prelude::*;
use ui::{Button, ButtonVariant, ToggleSwitch};
use wasm_bindgen_futures::spawn_local;

/// Settings card for automatic/manual update checks, package-manager hints, and ignoring a version.
#[component]
pub fn UpdateSection(
    cached_update: ReadSignal<Option<UpdateCheckResult>>,
    auto_check: Signal<bool>,
    on_toggle_auto_check: Callback<bool>,
    on_ignored: Callback<LocalSettings>,
    on_feedback: Callback<(bool, String)>,
) -> impl IntoView {
    let (checking, set_checking) = signal(false);
    let (manual_result, set_manual_result) = signal(Option::<UpdateCheckResult>::None);

    let effective_result = Signal::derive(move || manual_result.get().or_else(|| cached_update.get()));

    let on_check = Callback::new(move |()| {
        if checking.get_untracked() {
            return;
        }
        set_checking.set(true);
        spawn_local(async move {
            match bridge::app_check_update().await {
                Ok(info) => {
                    let msg = if info.has_update {
                        format!(
                            "发现新版本 v{}（当前 v{}）",
                            info.latest_version, info.current_version
                        )
                    } else {
                        format!("当前已是最新版本 v{}", info.current_version)
                    };
                    set_manual_result.set(Some(info));
                    on_feedback.run((true, msg));
                }
                Err(err) => on_feedback.run((false, err.to_string())),
            }
            set_checking.set(false);
        });
    });

    view! {
        <div class="win-sec-title">"版本与更新"</div>
        <section class="dtd-form-card">
            <div class="dtd-form-row">
                <div class="dtd-form-stack">
                    <span class="dtd-form-label">{format!("oDoT 桌面端 v{}", env!("CARGO_PKG_VERSION"))}</span>
                    <span class="dtd-form-sub">
                        {move || match effective_result.get() {
                            Some(ref info) if info.has_update => format!("可升级至 v{}", info.latest_version),
                            Some(_) => "已是最新版本".into(),
                            None => "每 24 小时静默检查新版本，也可手动检查".into(),
                        }}
                    </span>
                </div>
                <Button disabled=checking on_click=on_check>
                    {move || if checking.get() { "检查中…" } else { "检查更新" }}
                </Button>
            </div>

            <div class="dtd-form-divider"></div>
            <div class="dtd-form-row">
                <div class="dtd-form-stack">
                    <span class="dtd-form-label">"启动时自动检查更新"</span>
                    <span class="dtd-form-sub">"仅拉取静态版本清单，关闭后不发起更新请求"</span>
                </div>
                <ToggleSwitch checked=auto_check on_change=on_toggle_auto_check />
            </div>

            {move || effective_result.get().filter(|r| r.has_update).map(|info| {
                let target_url = info.download_url.clone().unwrap_or_else(|| info.release_url.clone());
                let release_url = info.release_url.clone();
                let ver_to_ignore = info.latest_version.clone();
                let hint = info.upgrade_hint.clone();
                view! {
                    <div class="dtd-form-divider"></div>
                    <div class="dtd-form-row">
                        <div class="dtd-form-stack">
                            <span class="dtd-form-label">{format!("v{} 已发布", info.latest_version)}</span>
                            {hint.map(|cmd| view! { <span class="dtd-form-sub">{cmd}</span> })}
                        </div>
                        <div class="desktop-inline-actions">
                            <Button
                                variant=ButtonVariant::Primary
                                on_click=Callback::new(move |()| {
                                    let u = target_url.clone();
                                    spawn_local(async move { let _ = bridge::app_open_external_url(u).await; });
                                })
                            >
                                "下载更新"
                            </Button>
                            <Button
                                on_click=Callback::new(move |()| {
                                    let u = release_url.clone();
                                    spawn_local(async move { let _ = bridge::app_open_external_url(u).await; });
                                })
                            >
                                "更新日志"
                            </Button>
                            <Button
                                on_click=Callback::new(move |()| {
                                    let ver = ver_to_ignore.clone();
                                    spawn_local(async move {
                                        match bridge::app_ignore_update(ver.clone()).await {
                                            Ok(saved) => {
                                                set_manual_result.set(None);
                                                on_ignored.run(saved);
                                                on_feedback.run((true, format!("已忽略 v{ver} 的更新提醒")));
                                            }
                                            Err(err) => on_feedback.run((false, err.to_string())),
                                        }
                                    });
                                })
                            >
                                "忽略"
                            </Button>
                        </div>
                    </div>
                }
            })}
        </section>
    }
}
