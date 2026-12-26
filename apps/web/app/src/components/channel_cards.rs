use crate::services::channels::endpoint_host;
use leptos::prelude::*;
use protocol::{Channel, ChannelConfig, ChannelId};
use ui::{Button, ButtonVariant, Card};

#[component]
pub fn ChannelListCard(
    channels: Signal<Vec<Channel>>,
    loading: Signal<bool>,
    status_msg: Signal<Option<String>>,
    on_test: Callback<ChannelId>,
    on_delete: Callback<ChannelId>,
) -> impl IntoView {
    view! {
        <Card>
            <h3 class="settings-section-title">"已保存的通知通道"</h3>
            <Show when=move || status_msg.get().is_some()>
                <p class="settings-hint">{move || status_msg.get().unwrap_or_default()}</p>
            </Show>
            {move || {
                if loading.get() {
                    return view! { <div class="settings-hint">"加载中…"</div> }.into_any();
                }
                let list = channels.get();
                if list.is_empty() {
                    return view! { <div class="settings-hint">"尚未配置通知通道"</div> }.into_any();
                }
                view! {
                    <div class="channel-list">
                        {list
                            .into_iter()
                            .map(|ch| {
                                let cid = ch.id;
                                let suffix = if ch.enabled {
                                    ""
                                } else if ch.last_delivery.as_ref().is_some_and(|d| !d.ok) {
                                    "（已失效）"
                                } else {
                                    "（已停用）"
                                };
                                let detail = match &ch.config {
                                    ChannelConfig::Bark(b) => {
                                        format!("Bark · {} ({}){suffix}", b.device_key, b.server)
                                    }
                                    ChannelConfig::WebPush(wp) => {
                                        format!("系统原生通知 · {}{suffix}", endpoint_host(&wp.endpoint))
                                    }
                                    ChannelConfig::Desktop(_) => {
                                        format!("Windows 桌面通知{suffix}")
                                    }
                                    ChannelConfig::Webhook(w) => {
                                        format!("Webhook · {}{suffix}", w.url)
                                    }
                                };
                                view! {
                                    <div class="channel-row">
                                        <div class="channel-info">
                                            <div class="channel-name">{ch.name}</div>
                                            <div class="channel-detail">{detail}</div>
                                        </div>
                                        <div class="channel-actions">
                                            <Button on_click=Callback::new(move |_| on_test.run(cid))>
                                                "测试"
                                            </Button>
                                            <Button
                                                variant=ButtonVariant::Danger
                                                on_click=Callback::new(move |_| on_delete.run(cid))
                                            >
                                                "删除"
                                            </Button>
                                        </div>
                                    </div>
                                }
                            })
                            .collect_view()}
                    </div>
                }
                .into_any()
            }}
        </Card>
    }
}

#[component]
pub fn BarkChannelCard(
    name: Signal<String>,
    server: Signal<String>,
    key: Signal<String>,
    on_name: Callback<String>,
    on_server: Callback<String>,
    on_key: Callback<String>,
    on_submit: Callback<()>,
) -> impl IntoView {
    view! {
        <Card>
            <h3 class="settings-section-title">"添加 iOS Bark 通知通道（可选）"</h3>
            <p class="settings-hint">
                "如仍希望通过 Bark 推送，可填写 api.day.app/ 后面的短 Key 或粘贴整条 Bark URL。"
            </p>
            <label class="dtd-field">
                <span>"通道名称"</span>
                <input
                    class="dtd-input"
                    type="text"
                    prop:value=move || name.get()
                    on:input=move |ev| on_name.run(event_target_value(&ev))
                />
            </label>
            <label class="dtd-field">
                <span>"Bark 服务器"</span>
                <input
                    class="dtd-input"
                    type="url"
                    prop:value=move || server.get()
                    on:input=move |ev| on_server.run(event_target_value(&ev))
                />
            </label>
            <label class="dtd-field">
                <span>"Bark Key（curl 中的那串）"</span>
                <input
                    class="dtd-input"
                    type="password"
                    placeholder="如 AbCdEf123456… 或粘贴整条 Bark URL"
                    prop:value=move || key.get()
                    on:input=move |ev| on_key.run(event_target_value(&ev))
                />
            </label>
            <Button variant=ButtonVariant::Primary on_click=on_submit>
                "保存 Bark 通道"
            </Button>
        </Card>
    }
}
