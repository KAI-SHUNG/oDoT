use crate::components::{Button, ButtonVariant, Card};
use crate::icons::IconLock;
use leptos::prelude::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginSubmit {
    pub server_url: Option<String>,
    pub device_name: Option<String>,
    pub password: String,
    pub public_device: bool,
}

#[component]
pub fn LoginCard(
    #[prop(default = false)] show_server_url: bool,
    #[prop(default = false)] show_device_name: bool,
    #[prop(default = true)] show_public_device: bool,
    #[prop(default = "输入访问密码，管理你的日程与待办。")] subtitle: &'static str,
    #[prop(optional, into)] default_server_url: Signal<String>,
    #[prop(optional, into)] default_device_name: Signal<String>,
    #[prop(optional, into)] loading: Signal<bool>,
    #[prop(optional, into)] error: Signal<Option<String>>,
    on_submit: Callback<LoginSubmit>,
) -> impl IntoView {
    let (server_url, set_server_url) = signal(default_server_url.get_untracked());
    let (device_name, set_device_name) = signal(default_device_name.get_untracked());
    let (password, set_password) = signal(String::new());
    let (public_device, set_public_device) = signal(false);

    Effect::new(move |_| {
        let next_url = default_server_url.get();
        if server_url.get_untracked().is_empty() && !next_url.is_empty() {
            set_server_url.set(next_url);
        }
        let next_dev = default_device_name.get();
        if device_name.get_untracked().is_empty() && !next_dev.is_empty() {
            set_device_name.set(next_dev);
        }
    });

    let submit_form = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        on_submit.run(LoginSubmit {
            server_url: show_server_url.then(|| server_url.get()),
            device_name: show_device_name.then(|| device_name.get()),
            password: password.get(),
            public_device: show_public_device && public_device.get(),
        });
    };

    view! {
        <Card class="dtd-login-card">
            <div class="dtd-login-icon">
                <IconLock size=22 />
            </div>
            <h1 class="dtd-login-title">"登录 DoToDo"</h1>
            <p class="dtd-login-subtitle">{subtitle}</p>
            <form on:submit=submit_form>
                <Show when=move || show_server_url>
                    <label class="dtd-field">
                        <span>"服务器地址"</span>
                        <input
                            class="dtd-input"
                            type="url"
                            placeholder="例如 http://127.0.0.1:8080 或 https://todo.example.com:8443"
                            prop:value=move || server_url.get()
                            on:input=move |ev| set_server_url.set(event_target_value(&ev))
                        />
                    </label>
                </Show>

                <Show when=move || show_device_name>
                    <label class="dtd-field">
                        <span>"设备名称"</span>
                        <input
                            class="dtd-input"
                            type="text"
                            placeholder="Windows-PC"
                            prop:value=move || device_name.get()
                            on:input=move |ev| set_device_name.set(event_target_value(&ev))
                        />
                    </label>
                </Show>

                <label class="dtd-field">
                    <span>"访问密码"</span>
                    <input
                        class="dtd-input"
                        type="password"
                        autocomplete="current-password"
                        prop:value=move || password.get()
                        on:input=move |ev| set_password.set(event_target_value(&ev))
                    />
                </label>

                <Show when=move || show_public_device>
                    <label class="dtd-checkbox-row">
                        <input
                            type="checkbox"
                            prop:checked=move || public_device.get()
                            on:change=move |ev| set_public_device.set(event_target_checked(&ev))
                        />
                        <span>"这是公共设备（关闭浏览器清除）"</span>
                    </label>
                </Show>

                <Button
                    variant=ButtonVariant::Primary
                    button_type="submit"
                    disabled=loading
                >
                    {move || if loading.get() { "登录中…" } else { "登录" }}
                </Button>

                <div class="dtd-login-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </div>
            </form>
        </Card>
    }
}
