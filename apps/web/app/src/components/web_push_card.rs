use crate::services::{LocalPushStatus, VapidKeyState};
use leptos::prelude::*;
use protocol::ChannelId;
use ui::{Button, ButtonVariant, Card};

#[component]
pub fn WebPushCard(
    status: Signal<LocalPushStatus>,
    device_name: Signal<String>,
    on_device_name_change: Callback<String>,
    busy: Signal<bool>,
    on_enable: Callback<()>,
    on_disable: Callback<()>,
    on_test: Callback<ChannelId>,
    on_retry_probe: Callback<()>,
    on_retry_key: Callback<()>,
) -> impl IntoView {
    view! {
        <Card>
            <h3 class="dtd-settings-title">"本机原生通知"</h3>
            {move || match status.get() {
                LocalPushStatus::Probing => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"检测中…"</span>
                    </div>
                }
                .into_any(),
                LocalPushStatus::IosNeedsHomeScreen => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"需添加到主屏幕"</span>
                    </div>
                }
                .into_any(),
                LocalPushStatus::NotSecureContext => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"需 HTTPS 访问"</span>
                    </div>
                }
                .into_any(),
                LocalPushStatus::Denied => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"通知权限已拒绝"</span>
                    </div>
                }
                .into_any(),
                LocalPushStatus::Unsupported => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"浏览器不支持"</span>
                    </div>
                }
                .into_any(),
                LocalPushStatus::ProbeFailed(_) => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"检测失败"</span>
                        <Button variant=ButtonVariant::Primary disabled=busy on_click=on_retry_probe>
                            "重新检测"
                        </Button>
                    </div>
                }
                .into_any(),
                LocalPushStatus::Enabled { channel } => {
                    let cid = channel.id;
                    view! {
                        <div class="web-push-row">
                            <span class="dtd-form-label">{channel.name}</span>
                            <div class="channel-actions">
                                <Button
                                    variant=ButtonVariant::Primary
                                    disabled=busy
                                    on_click=Callback::new(move |_| on_test.run(cid))
                                >
                                    "发送测试"
                                </Button>
                                <Button variant=ButtonVariant::Danger disabled=busy on_click=on_disable>
                                    "关闭"
                                </Button>
                            </div>
                        </div>
                    }
                    .into_any()
                }
                LocalPushStatus::Disabled { .. } => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"已停用"</span>
                        <Button variant=ButtonVariant::Primary disabled=busy on_click=on_enable>
                            {move || if busy.get() { "开启中…" } else { "重新开启" }}
                        </Button>
                    </div>
                }
                .into_any(),
                LocalPushStatus::Expired { .. } => view! {
                    <div class="web-push-row">
                        <span class="dtd-form-label">"订阅已失效"</span>
                        <Button variant=ButtonVariant::Primary disabled=busy on_click=on_enable>
                            {move || if busy.get() { "开启中…" } else { "重新订阅" }}
                        </Button>
                    </div>
                }
                .into_any(),
                LocalPushStatus::PendingServerRegistration { key_state, .. } => {
                    render_enable_controls(
                        "补登记通知",
                        key_state,
                        device_name,
                        on_device_name_change,
                        busy,
                        on_enable,
                        on_retry_key,
                    )
                    .into_any()
                }
                LocalPushStatus::ReadyToEnable { key_state } => render_enable_controls(
                    "开启通知",
                    key_state,
                    device_name,
                    on_device_name_change,
                    busy,
                    on_enable,
                    on_retry_key,
                )
                .into_any(),
            }}
        </Card>
    }
}

#[allow(clippy::too_many_arguments)]
fn render_enable_controls(
    action_label: &'static str,
    key_state: VapidKeyState,
    device_name: Signal<String>,
    on_device_name_change: Callback<String>,
    busy: Signal<bool>,
    on_enable: Callback<()>,
    on_retry_key: Callback<()>,
) -> impl IntoView {
    let key_ready = matches!(key_state, VapidKeyState::Ready);
    let key_loading = matches!(key_state, VapidKeyState::Loading);
    let key_failed = matches!(key_state, VapidKeyState::Failed(_));
    let disabled = Signal::derive(move || busy.get() || !key_ready);

    view! {
        <label class="dtd-field">
            <span>"本机名称"</span>
            <input
                class="dtd-input"
                type="text"
                placeholder="输入本机名称"
                prop:value=move || device_name.get()
                on:input=move |ev| on_device_name_change.run(event_target_value(&ev))
            />
        </label>
        <div class="channel-actions">
            {key_failed.then(|| view! {
                <Button disabled=busy on_click=on_retry_key>
                    "重试"
                </Button>
            })}
            <Button variant=ButtonVariant::Primary disabled=disabled on_click=on_enable>
                {move || {
                    if busy.get() {
                        "开启中…"
                    } else if key_loading {
                        "准备中…"
                    } else {
                        action_label
                    }
                }}
            </Button>
        </div>
    }
}
