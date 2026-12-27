use crate::bridge::{self, StoreSnapshot};
use leptos::prelude::*;
use ui::{Button, Card, LoginCard, LoginSubmit};
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn MainLoginView(
    initial_url: ReadSignal<String>,
    initial_device: ReadSignal<String>,
    initial_error: ReadSignal<String>,
    local_item_count: ReadSignal<usize>,
    on_logged_in: Callback<String>,
    on_entered_local: Callback<StoreSnapshot>,
) -> impl IntoView {
    let (error, set_error) = signal(Option::<String>::None);
    let (busy, set_busy) = signal(false);

    Effect::new(move |_| {
        let e = initial_error.get();
        if !e.is_empty() {
            set_error.set(Some(e));
        }
    });

    let handle_submit = Callback::new(move |sub: LoginSubmit| {
        if busy.get_untracked() {
            return;
        }
        let url = sub.server_url.unwrap_or_default();
        let dev = sub.device_name.unwrap_or_default();
        set_busy.set(true);
        set_error.set(None);
        spawn_local(async move {
            match bridge::login(url.clone(), sub.password, dev).await {
                Ok(_) => on_logged_in.run(url),
                Err(err) => set_error.set(Some(err.to_string())),
            }
            set_busy.set(false);
        });
    });

    let handle_enter_local = Callback::new(move |()| {
        if busy.get_untracked() {
            return;
        }
        set_busy.set(true);
        set_error.set(None);
        spawn_local(async move {
            match bridge::enter_local_mode().await {
                Ok(snap) => on_entered_local.run(snap),
                Err(err) => set_error.set(Some(err.to_string())),
            }
            set_busy.set(false);
        });
    });

    view! {
        <div class="dtd-login-wrap desktop-login-stack">
            <LoginCard
                show_server_url=true
                show_device_name=true
                show_public_device=false
                subtitle="连接你的自托管服务器，或直接选择下方本地独立运行。"
                default_server_url=initial_url
                default_device_name=initial_device
                loading=busy
                error=error
                on_submit=handle_submit
            />

            <Card class="desktop-local-fork-card">
                <div class="desktop-local-fork-title">"无需服务器？"</div>
                <p class="desktop-local-fork-desc">
                    "数据保存在本机 SQLite，支持托盘常驻与到点系统提醒；日后可随时在设置中连接服务器并导入数据。"
                </p>
                <Button class="desktop-local-fork-btn" disabled=busy on_click=handle_enter_local>
                    {move || {
                        let n = local_item_count.get();
                        if n > 0 {
                            format!("本地运行（本机已有 {n} 条待办）")
                        } else {
                            "本地运行（独立单机模式）".into()
                        }
                    }}
                </Button>
            </Card>
        </div>
    }
}
