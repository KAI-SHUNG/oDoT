use crate::bridge;
use dotodo_ui::{Button, ButtonVariant};
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn MainLoginView(
    initial_url: ReadSignal<String>,
    initial_device: ReadSignal<String>,
    initial_error: ReadSignal<String>,
    on_logged_in: Callback<String>,
) -> impl IntoView {
    let (server_url, set_server_url) = signal(initial_url.get_untracked());
    let (device_name, set_device_name) = signal(initial_device.get_untracked());
    let (password, set_password) = signal(String::new());
    let (error, set_error) = signal(initial_error.get_untracked());
    let (busy, set_busy) = signal(false);

    Effect::new(move |_| {
        let u = initial_url.get();
        if server_url.get_untracked().is_empty() && !u.is_empty() {
            set_server_url.set(u);
        }
        let d = initial_device.get();
        if device_name.get_untracked().is_empty() && !d.is_empty() {
            set_device_name.set(d);
        }
        let e = initial_error.get();
        if !e.is_empty() {
            set_error.set(e);
        }
    });

    let do_login = move || {
        if busy.get_untracked() {
            return;
        }
        let url = server_url.get_untracked();
        let pwd = password.get_untracked();
        let dev = device_name.get_untracked();
        set_busy.set(true);
        set_error.set(String::new());
        spawn_local(async move {
            match bridge::login(url.clone(), pwd, dev).await {
                Ok(_) => {
                    set_password.set(String::new());
                    on_logged_in.run(url);
                }
                Err(err) => set_error.set(err.to_string()),
            }
            set_busy.set(false);
        });
    };

    view! {
        <div class="win-login-wrap">
            <form
                class="win-login-card"
                on:submit=move |ev: web_sys::SubmitEvent| {
                    ev.prevent_default();
                    do_login();
                }
            >
                <h2>"登录 DoToDo"</h2>
                <p class="win-login-hint">"输入你的服务器地址（支持自定义端口）与访问密码。"</p>
                <label class="win-field">
                    <span>"服务器地址"</span>
                    <input
                        type="url"
                        placeholder="例如 http://127.0.0.1:8080 或 https://todo.example.com:8443"
                        prop:value=move || server_url.get()
                        on:input=move |ev| set_server_url.set(event_target_value(&ev))
                    />
                </label>
                <label class="win-field">
                    <span>"设备名称"</span>
                    <input
                        type="text"
                        placeholder="Windows-PC"
                        prop:value=move || device_name.get()
                        on:input=move |ev| set_device_name.set(event_target_value(&ev))
                    />
                </label>
                <label class="win-field">
                    <span>"访问密码"</span>
                    <input
                        type="password"
                        prop:value=move || password.get()
                        on:input=move |ev| set_password.set(event_target_value(&ev))
                    />
                </label>
                {move || {
                    let msg = error.get();
                    (!msg.is_empty()).then(|| view! { <div class="win-status-msg err">{msg}</div> })
                }}
                <Button variant=ButtonVariant::Primary button_type="submit" disabled=busy>
                    {move || if busy.get() { "登录中…" } else { "登录" }}
                </Button>
            </form>
        </div>
    }
}
