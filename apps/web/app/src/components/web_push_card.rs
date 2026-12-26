use crate::push::PushSupport;
use crate::services::channels::endpoint_host;
use leptos::prelude::*;
use protocol::{Channel, ChannelConfig, ChannelId};
use ui::{Button, ButtonVariant, Card};

#[component]
pub fn WebPushCard(
    support: Signal<Option<PushSupport>>,
    matched_channel: Signal<Option<Channel>>,
    device_name: Signal<String>,
    on_device_name_change: Callback<String>,
    busy: Signal<bool>,
    on_enable: Callback<()>,
    on_disable: Callback<()>,
    on_test: Callback<ChannelId>,
) -> impl IntoView {
    view! {
        <Card>
            <h3 class="settings-section-title">"本机原生通知（iOS / 浏览器）"</h3>
            {move || {
                let Some(state) = support.get() else {
                    return view! { <p class="settings-hint">"正在检测本机推送能力…"</p> }.into_any();
                };

                match state {
                    PushSupport::IosNeedsHomeScreen => view! {
                        <p class="settings-hint">
                            "iOS 原生通知需以主屏幕应用（PWA）运行，无需安装 Bark："
                        </p>
                        <ol class="settings-steps">
                            <li>"点击 Safari 底部「分享」按钮"</li>
                            <li>"选择「添加到主屏幕」并确认"</li>
                            <li>"从主屏幕打开 oDoT，再回到本页一键开启通知"</li>
                        </ol>
                    }
                    .into_any(),
                    PushSupport::NotSecureContext => view! {
                        <p class="settings-hint">
                            "浏览器原生推送要求通过 HTTPS 访问（或 localhost 本地调试）。请使用 HTTPS 域名打开后再开启。"
                        </p>
                    }
                    .into_any(),
                    PushSupport::Denied => view! {
                        <p class="settings-hint">
                            "本机已拒绝通知权限。请在 iOS「设置 → 通知 → oDoT」或浏览器站点权限中重新允许后刷新本页。"
                        </p>
                    }
                    .into_any(),
                    PushSupport::Unsupported => view! {
                        <p class="settings-hint">
                            "当前浏览器不支持 Web Push（iOS 需 16.4 及以上系统并添加到主屏幕）。可改用下方 Bark 通道。"
                        </p>
                    }
                    .into_any(),
                    PushSupport::Ready { .. } => {
                        if let Some(ch) = matched_channel.get() {
                            let cid = ch.id;
                            let host = match &ch.config {
                                ChannelConfig::WebPush(wp) => endpoint_host(&wp.endpoint).to_string(),
                                _ => String::new(),
                            };
                            if ch.enabled {
                                view! {
                                    <p class="settings-hint settings-status-ok">
                                        {format!("已开启本机系统通知 · {}（{}）", ch.name, host)}
                                    </p>
                                    <div class="channel-actions">
                                        <Button
                                            variant=ButtonVariant::Primary
                                            disabled=busy
                                            on_click=Callback::new(move |_| on_test.run(cid))
                                        >
                                            "发送测试"
                                        </Button>
                                        <Button
                                            variant=ButtonVariant::Danger
                                            disabled=busy
                                            on_click=on_disable
                                        >
                                            "关闭本机通知"
                                        </Button>
                                    </div>
                                }
                                .into_any()
                            } else {
                                let hint = if ch.last_delivery.as_ref().is_some_and(|d| !d.ok) {
                                    "本机推送订阅已失效（可能系统重置了权限），请点击下方重新开启。"
                                } else {
                                    "本机推送通道当前已停用，请点击下方重新开启。"
                                };
                                view! {
                                    <p class="settings-hint">{hint}</p>
                                    <Button
                                        variant=ButtonVariant::Primary
                                        disabled=busy
                                        on_click=on_enable
                                    >
                                        {move || if busy.get() { "开启中…" } else { "重新开启本机通知" }}
                                    </Button>
                                }
                                .into_any()
                            }
                        } else {
                            view! {
                                <p class="settings-hint">
                                    "直接通过苹果 / 浏览器系统推送提醒，免装第三方 App；点击通知可直接打开对应条目。"
                                </p>
                                <label class="dtd-field">
                                    <span>"本机名称"</span>
                                    <input
                                        class="dtd-input"
                                        type="text"
                                        prop:value=move || device_name.get()
                                        on:input=move |ev| {
                                            on_device_name_change.run(event_target_value(&ev))
                                        }
                                    />
                                </label>
                                <Button
                                    variant=ButtonVariant::Primary
                                    disabled=busy
                                    on_click=on_enable
                                >
                                    {move || if busy.get() { "开启中…" } else { "开启本机原生通知" }}
                                </Button>
                            }
                            .into_any()
                        }
                    }
                }
            }}
        </Card>
    }
}
