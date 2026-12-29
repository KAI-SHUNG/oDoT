use crate::components::{BarkChannelCard, ChannelListCard, WebPushCard};
use crate::push::{PushSupport, detect_device_name, inspect_push_support};
use crate::services::{
    LocalPushStatus, PushSubscriptionService, VapidKeyState, WebServices,
    derive_local_push_status, find_matching_web_push_channel,
};
use crate::theme::{ThemePreference, apply_and_save_theme, load_theme};
use leptos::prelude::*;
use protocol::{Channel, ChannelId};
use ui::{Card, SegmentedControl, SegmentedOption, SubpageHeader};

#[component]
pub fn SettingsPage(on_back: Callback<()>) -> impl IntoView {
    let channel_svc = StoredValue::new(expect_context::<WebServices>().channels);
    let push_svc = StoredValue::new(PushSubscriptionService::new(channel_svc.get_value()));

    let (theme, set_theme) = signal(load_theme());
    let (channels, set_channels) = signal(Vec::<Channel>::new());
    let (loading_channels, set_loading_channels) = signal(true);
    let (status_msg, set_status_msg) = signal(Option::<String>::None);
    let (push_support, set_push_support) = signal(Option::<PushSupport>::None);
    let (vapid_key, set_vapid_key) = signal(Option::<String>::None);
    let (vapid_key_state, set_vapid_key_state) = signal(VapidKeyState::Loading);
    let (push_name, set_push_name) = signal(detect_device_name());
    let (push_busy, set_push_busy) = signal(false);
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
        set_vapid_key_state.set(VapidKeyState::Loading);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.web_push_public_key().await {
                Ok(key) => {
                    set_vapid_key.set(Some(key));
                    set_vapid_key_state.set(VapidKeyState::Ready);
                }
                Err(err) => {
                    set_vapid_key.set(None);
                    set_vapid_key_state.set(VapidKeyState::Failed(err.to_string()));
                }
            }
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
        find_matching_web_push_channel(sup.as_ref(), &list)
    });

    let local_push_status = Signal::derive(move || {
        let sup = push_support.get();
        derive_local_push_status(
            sup.as_ref(),
            matched_web_push.get(),
            loading_channels.get(),
            vapid_key_state.get(),
        )
    });

    let enable_web_push = Callback::new(move |_| {
        if push_busy.get_untracked() {
            return;
        }
        let Some(pub_key) = vapid_key.get_untracked() else {
            prefetch_vapid_key();
            return;
        };
        let prefer_existing = matches!(
            local_push_status.get_untracked(),
            LocalPushStatus::PendingServerRegistration { .. }
        );
        let svc = push_svc.get_value();
        let name = push_name.get_untracked();
        set_push_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.enable_or_register(name, &pub_key, prefer_existing).await {
                Ok(ch) => set_status_msg.set(Some(format!("已开启本机原生通知「{}」", ch.name))),
                Err(err) => set_status_msg.set(Some(err)),
            }
            reload_channels();
            refresh_push();
            set_push_busy.set(false);
        });
    });

    let disable_web_push = Callback::new(move |_| {
        if push_busy.get_untracked() {
            return;
        }
        if loading_channels.get_untracked() {
            set_status_msg.set(Some("正在同步通道列表，请稍后再试".to_string()));
            return;
        }
        let svc = push_svc.get_value();
        let matched_id = matched_web_push.get_untracked().map(|c| c.id);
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
        let svc = channel_svc.get_value();
        let (name, server, key) = (bark_name.get(), bark_server.get(), bark_key.get());
        wasm_bindgen_futures::spawn_local(async move {
            match svc.create_bark_channel(name, &server, &key).await {
                Ok(ch) => {
                    set_bark_key.set(String::new());
                    set_status_msg.set(Some(format!("已保存 Bark 通道「{}」", ch.name)));
                    reload_channels();
                }
                Err(err) => set_status_msg.set(Some(format!("保存失败：{err}"))),
            }
        });
    });

    let test_channel = Callback::new(move |id: ChannelId| {
        let svc = channel_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.test_channel(id).await {
                Ok(resp) => set_status_msg.set(Some(format!("测试通知已发送（{}ms）", resp.latency_ms))),
                Err(err) => set_status_msg.set(Some(format!("测试发送失败：{err}"))),
            }
            reload_channels();
        });
    });

    let delete_channel = Callback::new(move |id: ChannelId| {
        let svc = push_svc.get_value();
        let matched_local_id = matched_web_push.get_untracked().map(|c| c.id);
        wasm_bindgen_futures::spawn_local(async move {
            let msg = match svc.delete_channel_syncing_local(id, matched_local_id).await {
                Ok(ok_msg) => ok_msg,
                Err(err_msg) => err_msg,
            };
            set_status_msg.set(Some(msg));
            reload_channels();
            refresh_push();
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
                busy=push_busy.into()
                on_enable=enable_web_push
                on_disable=disable_web_push
                on_test=test_channel
                on_retry_probe=Callback::new(move |_| refresh_push())
                on_retry_key=Callback::new(move |_| prefetch_vapid_key())
            />

            <ChannelListCard
                channels=channels.into()
                loading=loading_channels.into()
                status_msg=status_msg.into()
                on_test=test_channel
                on_delete=delete_channel
            />

            <BarkChannelCard
                name=bark_name.into()
                server=bark_server.into()
                key=bark_key.into()
                on_name=Callback::new(move |v| set_bark_name.set(v))
                on_server=Callback::new(move |v| set_bark_server.set(v))
                on_key=Callback::new(move |v| set_bark_key.set(v))
                on_submit=add_bark
            />
        </main>
    }
}
