use crate::bridge;
use leptos::prelude::*;
use ui::{LoginCard, LoginSubmit};
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn MainLoginView(
    initial_url: ReadSignal<String>,
    initial_device: ReadSignal<String>,
    initial_error: ReadSignal<String>,
    on_logged_in: Callback<String>,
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

    view! {
        <div class="dtd-login-wrap">
            <LoginCard
                show_server_url=true
                show_device_name=true
                show_public_device=false
                subtitle="输入你的服务器地址（支持自定义端口）与访问密码。"
                default_server_url=initial_url
                default_device_name=initial_device
                loading=busy
                error=error
                on_submit=handle_submit
            />
        </div>
    }
}
