use leptos::prelude::*;
use protocol::{Channel, ChannelId};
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
            <h3 class="dtd-settings-title">"通知通道"</h3>
            <Show when=move || status_msg.get().is_some()>
                <div class="dtd-status-msg is-ok">{move || status_msg.get().unwrap_or_default()}</div>
            </Show>
            {move || {
                if loading.get() {
                    return view! { <div class="dtd-empty">"加载中…"</div> }.into_any();
                }
                let list = channels.get();
                if list.is_empty() {
                    return view! { <div class="dtd-empty">"无"</div> }.into_any();
                }
                view! {
                    <div class="channel-list">
                        {list
                            .into_iter()
                            .map(|ch| {
                                let cid = ch.id;
                                view! {
                                    <div class="channel-row">
                                        <div class="channel-info">
                                            <div class="channel-name">{ch.name}</div>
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
            <h3 class="dtd-settings-title">"Bark 通知"</h3>
            <label class="dtd-field">
                <span>"通道名称"</span>
                <input
                    class="dtd-input"
                    type="text"
                    placeholder="我的 iPhone"
                    prop:value=move || name.get()
                    on:input=move |ev| on_name.run(event_target_value(&ev))
                />
            </label>
            <label class="dtd-field">
                <span>"Bark 服务器"</span>
                <input
                    class="dtd-input"
                    type="url"
                    placeholder="https://api.day.app"
                    prop:value=move || server.get()
                    on:input=move |ev| on_server.run(event_target_value(&ev))
                />
            </label>
            <label class="dtd-field">
                <span>"Bark Key"</span>
                <input
                    class="dtd-input"
                    type="password"
                    placeholder="Bark Key 或完整 URL"
                    prop:value=move || key.get()
                    on:input=move |ev| on_key.run(event_target_value(&ev))
                />
            </label>
            <Button variant=ButtonVariant::Primary on_click=on_submit>
                "保存"
            </Button>
        </Card>
    }
}
