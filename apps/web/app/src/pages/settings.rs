use crate::auth::get_or_create_device_id;
use crate::components::{BarkChannelCard, ChannelListCard, WebPushCard};
use crate::push::{PushSupport, detect_device_name, inspect_push_support};
use crate::services::{
    PushSubscriptionService, VapidKeyState, WebServices, derive_local_push_status,
    find_matching_web_push_channel, needs_endpoint_sync, push_enable_plan,
};
use crate::theme::{ThemePreference, apply_and_save_theme, load_theme};
use leptos::prelude::*;
use protocol::{Channel, ChannelId};
use ui::{Card, SegmentedControl, SegmentedOption, SubpageHeader};

#[component]
pub fn SettingsPage(on_back: Callback<()>) -> impl IntoView {
    let channel_svc = StoredValue::new(expect_context::<WebServices>().channels);
    let push_svc = StoredValue::new(PushSubscriptionService::new(channel_svc.get_value()));
    let device_id = StoredValue::new(get_or_create_device_id());
    let synced_sub = StoredValue::new(false);

    let (theme, set_theme) = signal(load_theme());
    let (channels, set_channels) = signal(Vec::<Channel>::new());
    let (loading_channels, set_loading_channels) = signal(true);
    let (status_msg, set_status_msg) = signal(Option::<String>::None);
    let (push_support, set_push_support) = signal(Option::<PushSupport>::None);
    let (vapid_key, set_vapid_key) = signal(Option::<Result<String, String>>::None);
    let (push_name, set_push_name) = signal(detect_device_name());
    let (push_busy, set_push_busy) = signal(false);
    let (bark_busy, set_bark_busy) = signal(false);
    let (list_busy, set_list_busy) = signal(false);
    let (bark_name, set_bark_name) = signal("我的 iPhone".to_string());
    let (bark_server, set_bark_server) = signal("https://api.day.app".to_string());
    let (bark_key, set_bark_key) = signal(String::new());

    let reload_channels = move || {
        let svc = channel_svc.get_value();
        set_loading_channels.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) = svc.list_channels().await {
                set_channels.set(list);
            }
            set_loading_channels.set(false);
        });
    };

    let refresh_push = move || {
        set_push_support.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            set_push_support.set(Some(inspect_push_support().await));
        });
    };

    let prefetch_vapid_key = move || {
        let svc = channel_svc.get_value();
        set_vapid_key.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            set_vapid_key.set(Some(svc.web_push_public_key().await.map_err(|e| e.to_string())));
        });
    };

    Effect::new(move |_| {
        reload_channels();
        refresh_push();
        prefetch_vapid_key();
    });

    let matched_web_push = Signal::derive(move || {
        let sup = push_support.get();
        let list = channels.get();
        device_id.with_value(|id| find_matching_web_push_channel(sup.as_ref(), &list, Some(id)))
    });

    Effect::new(move |_| {
        if synced_sub.get_value() {
            return;
        }
        let Some(Ok(pub_key)) = vapid_key.get() else { return };
        let (sup, matched) = (push_support.get(), matched_web_push.get());
        if device_id.with_value(|id| needs_endpoint_sync(sup.as_ref(), matched.as_ref(), id))
            && let Some(ch) = matched
        {
            synced_sub.set_value(true);
            let (svc, did) = (push_svc.get_value(), device_id.get_value());
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(Some(_)) = svc.sync_existing_subscription(ch.name, did, &pub_key).await {
                    reload_channels();
                }
            });
        }
    });

    let local_push_status = Signal::derive(move || {
        let key_state = match vapid_key.get() {
            None => VapidKeyState::Loading,
            Some(Ok(_)) => VapidKeyState::Ready,
            Some(Err(e)) => VapidKeyState::Failed(e),
        };
        derive_local_push_status(push_support.get().as_ref(), matched_web_push.get(), loading_channels.get(), key_state)
    });

    let enable_web_push = Callback::new(move |_| {
        if push_busy.get_untracked() { return; }
        let Some(Ok(pub_key)) = vapid_key.get_untracked() else { prefetch_vapid_key(); return; };
        let (prefer_existing, force_resub, replace_id) = push_enable_plan(&local_push_status.get_untracked());
        let (svc, name, did) = (push_svc.get_value(), push_name.get_untracked(), device_id.get_value());
        set_push_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let msg = svc.enable_or_register(name, did, &pub_key, prefer_existing, force_resub, replace_id).await
                .map_or_else(|e| e, |ch| format!("已开启本机原生通知「{}」", ch.name));
            set_status_msg.set(Some(msg));
            reload_channels();
            refresh_push();
            set_push_busy.set(false);
        });
    });

    let disable_web_push = Callback::new(move |_| {
        if push_busy.get_untracked() { return; }
        if loading_channels.get_untracked() {
            set_status_msg.set(Some("正在同步通道列表，请稍后再试".to_string()));
            return;
        }
        let (svc, matched_id) = (push_svc.get_value(), matched_web_push.get_untracked().map(|c| c.id));
        set_push_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let (_, msg) = svc.disable(matched_id).await;
            set_status_msg.set(Some(msg));
            reload_channels();
            refresh_push();
            set_push_busy.set(false);
        });
    });

    let add_bark = Callback::new(move |_| {
        if bark_busy.get_untracked() { return; }
        let (svc, name, server, key) = (channel_svc.get_value(), bark_name.get(), bark_server.get(), bark_key.get());
        set_bark_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.create_bark_channel(name, &server, &key).await {
                Ok(ch) => {
                    set_bark_key.set(String::new());
                    set_status_msg.set(Some(format!("已保存 Bark 通道「{}」", ch.name)));
                    reload_channels();
                }
                Err(err) => set_status_msg.set(Some(format!("保存失败：{err}"))),
            }
            set_bark_busy.set(false);
        });
    });

    let test_channel = Callback::new(move |id: ChannelId| {
        if list_busy.get_untracked() { return; }
        let svc = channel_svc.get_value();
        set_list_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let msg = match svc.test_channel(id).await {
                Ok(resp) => format!("测试通知已发送（{}ms）", resp.latency_ms),
                Err(err) => format!("测试发送失败：{err}"),
            };
            set_status_msg.set(Some(msg));
            reload_channels();
            set_list_busy.set(false);
        });
    });

    let delete_channel = Callback::new(move |id: ChannelId| {
        if list_busy.get_untracked() { return; }
        let (svc, matched_local_id) = (push_svc.get_value(), matched_web_push.get_untracked().map(|c| c.id));
        set_list_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let msg = svc.delete_channel_syncing_local(id, matched_local_id).await.unwrap_or_else(|e| e);
            set_status_msg.set(Some(msg));
            reload_channels();
            refresh_push();
            set_list_busy.set(false);
        });
    });

    let theme_options = vec![
        SegmentedOption::new(ThemePreference::System, "跟随系统"),
        SegmentedOption::new(ThemePreference::Light, "浅色"),
        SegmentedOption::new(ThemePreference::Dark, "深色"),
    ];

    view! {
        <main class="dtd-main-stack dtd-settings-page">
            <SubpageHeader title="设置" on_back=on_back />

            <Card>
                <div class="dtd-theme-row">
                    <h3 class="dtd-settings-title">"外观主题"</h3>
                    <SegmentedControl
                        options=theme_options
                        aria_label="外观主题"
                        value=Signal::derive(move || theme.get())
                        on_change=Callback::new(move |pref: ThemePreference| {
                            set_theme.set(pref);
                            apply_and_save_theme(pref);
                        })
                    />
                </div>
            </Card>

            <WebPushCard
                status=local_push_status
                device_name=push_name.into()
                on_device_name_change=Callback::new(move |v| set_push_name.set(v))
                busy=Signal::derive(move || push_busy.get() || list_busy.get())
                on_enable=enable_web_push
                on_disable=disable_web_push
                on_test=test_channel
                on_retry_probe=Callback::new(move |_| refresh_push())
                on_retry_key=Callback::new(move |_| prefetch_vapid_key())
            />

            <ChannelListCard
                channels=channels.into()
                loading=loading_channels.into()
                busy=list_busy.into()
                status_msg=status_msg.into()
                on_test=test_channel
                on_delete=delete_channel
            />

            <BarkChannelCard
                name=bark_name.into()
                server=bark_server.into()
                key=bark_key.into()
                busy=bark_busy.into()
                on_name=Callback::new(move |v| set_bark_name.set(v))
                on_server=Callback::new(move |v| set_bark_server.set(v))
                on_key=Callback::new(move |v| set_bark_key.set(v))
                on_submit=add_bark
            />
        </main>
    }
}
