use crate::services::{LocalPushStatus, VapidKeyState, channels::endpoint_host};
use leptos::prelude::*;
use protocol::{ChannelConfig, ChannelId};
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
            <h3 class="settings-section-title">"本机原生通知（iOS / 浏览器）"</h3>
            {move || match status.get() {
                LocalPushStatus::Probing => view! {
                    <p class="settings-hint">"正在检测本机推送能力…"</p>
                }
                .into_any(),
                LocalPushStatus::IosNeedsHomeScreen => view! {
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
                LocalPushStatus::NotSecureContext => view! {
                    <p class="settings-hint">
                        "浏览器原生推送要求通过 HTTPS 访问（或 localhost 本地调试）。请使用 HTTPS 域名打开后再开启。"
                    </p>
                }
                .into_any(),
                LocalPushStatus::Denied => view! {
                    <p class="settings-hint">
                        "本机已拒绝通知权限。请在 iOS「设置 → 通知 → oDoT」或浏览器站点权限中重新允许后刷新本页。"
                    </p>
                }
                .into_any(),
                LocalPushStatus::Unsupported => view! {
                    <p class="settings-hint">
                        "当前浏览器不支持 Web Push（iOS 需 16.4 及以上系统并添加到主屏幕）。可改用下方 Bark 通道。"
                    </p>
                }
                .into_any(),
                LocalPushStatus::ProbeFailed(err) => view! {
                    <p class="settings-hint">{format!("本机推送状态探测失败：{err}")}</p>
                    <Button variant=ButtonVariant::Primary disabled=busy on_click=on_retry_probe>
                        "重新检测"
                    </Button>
                }
                .into_any(),
                LocalPushStatus::Enabled { channel } => {
                    let cid = channel.id;
                    let host = match &channel.config {
                        ChannelConfig::WebPush(wp) => endpoint_host(&wp.endpoint).to_string(),
                        _ => String::new(),
                    };
                    view! {
                        <p class="settings-hint settings-status-ok">
                            {format!("已开启本机系统通知 · {}（{}）", channel.name, host)}
                        </p>
                        <div class="channel-actions">
                            <Button
                                variant=ButtonVariant::Primary
                                disabled=busy
                                on_click=Callback::new(move |_| on_test.run(cid))
                            >
                                "发送测试"
                            </Button>
                            <Button variant=ButtonVariant::Danger disabled=busy on_click=on_disable>
                                "关闭本机通知"
                            </Button>
                        </div>
                    }
                    .into_any()
                }
                LocalPushStatus::Disabled { .. } => view! {
                    <p class="settings-hint">"本机推送通道当前已停用，请点击下方重新开启。"</p>
                    <Button variant=ButtonVariant::Primary disabled=busy on_click=on_enable>
                        {move || if busy.get() { "开启中…" } else { "重新开启本机通知" }}
                    </Button>
                }
                .into_any(),
                LocalPushStatus::Expired { reason, .. } => {
                    let detail = reason
                        .as_deref()
                        .map(|r| format!("（{r}）"))
                        .unwrap_or_default();
                    view! {
                        <p class="settings-hint">
                            {format!("本机推送订阅已失效{detail}，请点击下方重新开启。")}
                        </p>
                        <Button variant=ButtonVariant::Primary disabled=busy on_click=on_enable>
                            {move || if busy.get() { "开启中…" } else { "重新订阅本机通知" }}
                        </Button>
                    }
                    .into_any()
                }
                LocalPushStatus::PendingServerRegistration { endpoint, key_state } => {
                    let host = endpoint_host(&endpoint).to_string();
                    render_enable_controls(
                        format!("本机浏览器已存在推送订阅（{host}），但尚未登记到服务端，点击下方直接补登记。"),
                        "补登记本机通知",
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
                    "直接通过苹果 / 浏览器系统推送提醒，免装第三方 App；点击通知可直接打开对应条目。".to_string(),
                    "开启本机原生通知",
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
    hint: String,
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
    let key_error = match key_state {
        VapidKeyState::Failed(msg) => Some(msg),
        _ => None,
    };
    let disabled = Signal::derive(move || busy.get() || !key_ready);

    view! {
        <p class="settings-hint">{hint}</p>
        <label class="dtd-field">
            <span>"本机名称"</span>
            <input
                class="dtd-input"
                type="text"
                prop:value=move || device_name.get()
                on:input=move |ev| on_device_name_change.run(event_target_value(&ev))
            />
        </label>
        {key_error.map(|err| view! {
            <p class="settings-hint">{format!("获取服务端推送公钥失败：{err}")}</p>
            <Button disabled=busy on_click=on_retry_key>
                "重试加载公钥"
            </Button>
        })}
        <Button variant=ButtonVariant::Primary disabled=disabled on_click=on_enable>
            {move || {
                if busy.get() {
                    "开启中…"
                } else if key_loading {
                    "正在准备推送配置…"
                } else {
                    action_label
                }
            }}
        </Button>
    }
}
