use crate::components::{BarkChannelCard, ChannelListCard, WebPushCard};
use crate::push::{
    PushSupport, detect_device_name, inspect_push_support, request_permission_and_subscribe,
    unsubscribe_browser_push,
};
use crate::services::{WebServices, channels::evaluate_disable_push};
use crate::theme::{ThemePreference, apply_and_save_theme, load_theme};
use leptos::prelude::*;
use protocol::{Channel, ChannelConfig, ChannelId};
use ui::{Card, SegmentedControl, SegmentedOption, SubpageHeader};

#[component]
pub fn SettingsPage(on_back: Callback<()>) -> impl IntoView {
    let channel_svc = StoredValue::new(expect_context::<WebServices>().channels);

    let (theme, set_theme) = signal(load_theme());
    let (channels, set_channels) = signal(Vec::<Channel>::new());
    let (loading_channels, set_loading_channels) = signal(true);
    let (status_msg, set_status_msg) = signal(Option::<String>::None);
    let (push_support, set_push_support) = signal(Option::<PushSupport>::None);
    let (vapid_key, set_vapid_key) = signal(Option::<String>::None);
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
        wasm_bindgen_futures::spawn_local(async move {
            set_push_support.set(Some(inspect_push_support().await));
        });
    };

    Effect::new(move |_| {
        reload_channels();
        refresh_push();
        let svc = channel_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(key) = svc.web_push_public_key().await {
                set_vapid_key.set(Some(key));
            }
        });
    });

    let matched_web_push = Signal::derive(move || {
        let Some(PushSupport::Ready {
            endpoint: Some(ep),
        }) = push_support.get()
        else {
            return None;
        };
        channels.get().into_iter().find(|ch| {
            matches!(&ch.config, ChannelConfig::WebPush(wp) if wp.endpoint == ep)
        })
    });

    let enable_web_push = Callback::new(move |_| {
        if push_busy.get_untracked() {
            return;
        }
        let svc = channel_svc.get_value();
        let cached_key = vapid_key.get_untracked();
        let name = push_name.get_untracked();
        set_push_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let key = match cached_key {
                Some(k) => Ok(k),
                None => svc.web_push_public_key().await.map_err(|e| e.to_string()),
            };
            match key {
                Ok(pub_key) => {
                    set_vapid_key.set(Some(pub_key.clone()));
                    match request_permission_and_subscribe(&pub_key).await {
                        Ok(sub) => {
                            match svc
                                .create_web_push_channel(name, sub.endpoint, sub.p256dh, sub.auth)
                                .await
                            {
                                Ok(ch) => {
                                    set_status_msg.set(Some(format!(
                                        "已开启本机原生通知「{}」",
                                        ch.name
                                    )));
                                    reload_channels();
                                    refresh_push();
                                }
                                Err(err) => {
                                    set_status_msg.set(Some(format!("保存订阅失败：{err}")));
                                }
                            }
                        }
                        Err(err) => {
                            set_status_msg.set(Some(err));
                            refresh_push();
                        }
                    }
                }
                Err(err) => set_status_msg.set(Some(format!("获取推送公钥失败：{err}"))),
            }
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
        let svc = channel_svc.get_value();
        let matched_id = matched_web_push.get_untracked().map(|c| c.id);
        set_push_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let local_res = unsubscribe_browser_push().await.map(|_| ());
            let server_res = match matched_id {
                Some(cid) => Some(svc.delete_channel(cid).await.map_err(|e| e.to_string())),
                None => None,
            };
            let (_, msg) = evaluate_disable_push(local_res, server_res);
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
                Ok(resp) => {
                    set_status_msg.set(Some(format!("测试通知已发送（{}ms）", resp.latency_ms)));
                    reload_channels();
                }
                Err(err) => {
                    set_status_msg.set(Some(format!("测试发送失败：{err}")));
                    reload_channels();
                }
            }
        });
    });

    let delete_channel = Callback::new(move |id: ChannelId| {
        let svc = channel_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.delete_channel(id).await {
                Ok(()) => {
                    set_status_msg.set(Some("已删除通知通道".to_string()));
                    reload_channels();
                    refresh_push();
                }
                Err(err) => set_status_msg.set(Some(format!("删除失败：{err}"))),
            }
        });
    });

    let theme_options = vec![
        SegmentedOption::new(ThemePreference::System, "跟随系统"),
        SegmentedOption::new(ThemePreference::Light, "浅色"),
        SegmentedOption::new(ThemePreference::Dark, "深色"),
    ];

    view! {
        <main class="dtd-main-stack">
            <SubpageHeader title="设置" on_back=on_back />

            <Card>
                <h3 class="settings-section-title">"外观主题"</h3>
                <SegmentedControl
                    options=theme_options
                    aria_label="外观主题"
                    value=Signal::derive(move || theme.get())
                    on_change=Callback::new(move |pref: ThemePreference| {
                        set_theme.set(pref);
                        apply_and_save_theme(pref);
                    })
                />
            </Card>

            <WebPushCard
                support=push_support.into()
                matched_channel=matched_web_push
                device_name=push_name.into()
                on_device_name_change=Callback::new(move |v| set_push_name.set(v))
                busy=push_busy.into()
                on_enable=enable_web_push
                on_disable=disable_web_push
                on_test=test_channel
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
