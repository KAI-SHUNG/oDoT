use crate::bridge::{self, UpdateCheckResult};
use leptos::prelude::*;
use ui::{Button, ButtonVariant};
use wasm_bindgen_futures::spawn_local;

/// Settings card for checking GitHub Releases updates on demand and opening the download link.
#[component]
pub fn UpdateSection(on_feedback: Callback<(bool, String)>) -> impl IntoView {
    let (checking, set_checking) = signal(false);
    let (result, set_result) = signal(Option::<UpdateCheckResult>::None);

    let on_check = Callback::new(move |()| {
        if checking.get_untracked() {
            return;
        }
        set_checking.set(true);
        spawn_local(async move {
            match bridge::app_check_update().await {
                Ok(info) => {
                    let msg = if info.has_update {
                        format!("发现新版本 v{}（当前 v{}）", info.latest_version, info.current_version)
                    } else {
                        format!("当前已是最新版本 v{}", info.current_version)
                    };
                    set_result.set(Some(info));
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
                        {move || match result.get() {
                            Some(ref info) if info.has_update => format!("可升级至 v{}", info.latest_version),
                            Some(_) => "已是最新版本".into(),
                            None => "点击检查 GitHub Releases 最新版本".into(),
                        }}
                    </span>
                </div>
                <Button disabled=checking on_click=on_check>
                    {move || if checking.get() { "检查中…" } else { "检查更新" }}
                </Button>
            </div>

            {move || result.get().filter(|r| r.has_update).map(|info| {
                let target_url = info.download_url.clone().unwrap_or_else(|| info.release_url.clone());
                let release_url = info.release_url.clone();
                view! {
                    <div class="dtd-form-divider"></div>
                    <div class="dtd-form-row">
                        <span class="dtd-form-label">{format!("v{} 安装包已就绪", info.latest_version)}</span>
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
                        </div>
                    </div>
                }
            })}
        </section>
    }
}
