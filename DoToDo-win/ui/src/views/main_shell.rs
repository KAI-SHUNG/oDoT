use crate::bridge;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// Minimal login/status shell for the tray-resident Main window until F7/F8 builds the full
/// mobile-style home/list/form/settings experience. Supports configurable `server_url` + port!
#[component]
pub fn MainShellView() -> impl IntoView {
    let (logged_in, set_logged_in) = signal(false);
    let (server_url, set_server_url) = signal(String::new());
    let (device_name, set_device_name) = signal(String::new());
    let (password, set_password) = signal(String::new());
    let (error, set_error) = signal(String::new());
    let (busy, set_busy) = signal(false);

    Effect::new(move |_| {
        spawn_local(async move {
            if let Ok(settings) = bridge::fetch_settings().await {
                bridge::apply_theme_and_glass(&settings);
            }
            if let Ok(status) = bridge::fetch_auth_status().await {
                set_logged_in.set(status.logged_in);
                set_server_url.set(status.server_url);
                set_device_name.set(status.device_name);
            }
        });
        bridge::listen_event::<serde_json::Value>("auth://expired", move |_| {
            set_logged_in.set(false);
            set_error.set("会话已过期，请重新登录".into());
        });
    });

    let on_login = move |_| {
        if busy.get_untracked() {
            return;
        }
        let url = server_url.get_untracked();
        let pwd = password.get_untracked();
        let dev = device_name.get_untracked();
        set_busy.set(true);
        set_error.set(String::new());
        spawn_local(async move {
            match bridge::login(url, pwd, dev).await {
                Ok(_) => {
                    set_password.set(String::new());
                    set_logged_in.set(true);
                }
                Err(err) => set_error.set(err.to_string()),
            }
            set_busy.set(false);
        });
    };

    let on_logout = move |_| {
        spawn_local(async move {
            let _ = bridge::logout().await;
            set_logged_in.set(false);
        });
    };

    view! {
        <div class="main-shell">
            <div class="main-shell-card">
                <h2>"DoToDo"</h2>
                {move || {
                    if logged_in.get() {
                        view! {
                            <p>{move || format!("已连接到 {}", server_url.get())}</p>
                            <p>"按 Alt+/ 展开顶部灵动岛，按 Alt+Shift+/ 切换本窗口；关闭窗口会静默回到托盘。"</p>
                            <button class="main-shell-btn secondary" on:click=on_logout>"退出登录"</button>
                        }.into_any()
                    } else {
                        view! {
                            <p>"输入 DoToDo 服务器地址（支持自定义端口）与访问密码。"</p>
                            <label class="main-shell-field">
                                <span>"服务器地址"</span>
                                <input
                                    type="url"
                                    placeholder="例如 http://127.0.0.1:8080"
                                    prop:value=move || server_url.get()
                                    on:input=move |ev| set_server_url.set(event_target_value(&ev))
                                />
                            </label>
                            <label class="main-shell-field">
                                <span>"设备名称"</span>
                                <input
                                    type="text"
                                    prop:value=move || device_name.get()
                                    on:input=move |ev| set_device_name.set(event_target_value(&ev))
                                />
                            </label>
                            <label class="main-shell-field">
                                <span>"访问密码"</span>
                                <input
                                    type="password"
                                    prop:value=move || password.get()
                                    on:input=move |ev| set_password.set(event_target_value(&ev))
                                />
                            </label>
                            <div class="main-shell-err">{move || error.get()}</div>
                            <button class="main-shell-btn" disabled=move || busy.get() on:click=on_login>
                                {move || if busy.get() { "登录中…" } else { "登录" }}
                            </button>
                        }.into_any()
                    }
                }}
            </div>
        </div>
    }
}
