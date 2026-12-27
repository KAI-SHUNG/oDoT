use crate::bridge::{self, AppMode, ConnectServerResult, LocalMigrationMode, LocalSettings};
use leptos::prelude::*;
use ui::{Button, ButtonVariant, ToggleSwitch};
use wasm_bindgen_futures::spawn_local;

/// Settings section handling both Remote server connection settings and Local-mode
/// migration to a deployed server (plus JSON backup export/import).
#[component]
pub fn ModeAndServerSection(
    app_mode: ReadSignal<AppMode>,
    local_item_count: ReadSignal<usize>,
    draft: ReadSignal<Option<LocalSettings>>,
    set_draft: WriteSignal<Option<LocalSettings>>,
    on_feedback: Callback<(bool, String)>,
    on_connected_server: Callback<ConnectServerResult>,
) -> impl IntoView {
    let (show_connect, set_show_connect) = signal(false);
    let (conn_url, set_conn_url) = signal(String::new());
    let (conn_password, set_conn_password) = signal(String::new());
    let (import_local, set_import_local) = signal(true);
    let (connecting, set_connecting) = signal(false);

    let (show_backup, set_show_backup) = signal(false);
    let (backup_text, set_backup_text) = signal(String::new());
    let (backup_busy, set_backup_busy) = signal(false);

    Effect::new(move |_| {
        if conn_url.get_untracked().is_empty()
            && let Some(s) = draft.get()
            && !s.server_url.is_empty()
        {
            set_conn_url.set(s.server_url);
        }
    });

    let on_connect_submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if connecting.get_untracked() {
            return;
        }
        let url = conn_url.get_untracked();
        let pw = conn_password.get_untracked();
        let dev = draft
            .get_untracked()
            .map(|d| d.device_name)
            .unwrap_or_default();
        let migration = if import_local.get_untracked() && local_item_count.get_untracked() > 0 {
            LocalMigrationMode::ImportToServer
        } else {
            LocalMigrationMode::KeepLocalOnly
        };

        set_connecting.set(true);
        spawn_local(async move {
            match bridge::connect_server(url, pw, dev, migration).await {
                Ok(res) => {
                    set_conn_password.set(String::new());
                    set_show_connect.set(false);
                    on_connected_server.run(res);
                }
                Err(err) => on_feedback.run((false, err.to_string())),
            }
            set_connecting.set(false);
        });
    };

    let on_export = Callback::new(move |()| {
        if backup_busy.get_untracked() {
            return;
        }
        set_backup_busy.set(true);
        spawn_local(async move {
            match bridge::export_local_backup().await {
                Ok(json) => {
                    set_backup_text.set(json);
                    set_show_backup.set(true);
                    on_feedback.run((true, "已生成本地 JSON 备份，可直接复制保存".into()));
                }
                Err(err) => on_feedback.run((false, err.to_string())),
            }
            set_backup_busy.set(false);
        });
    });

    let on_import = Callback::new(move |()| {
        if backup_busy.get_untracked() {
            return;
        }
        let raw = backup_text.get_untracked();
        if raw.trim().is_empty() {
            on_feedback.run((false, "请先粘贴 JSON 备份内容".into()));
            return;
        }
        set_backup_busy.set(true);
        spawn_local(async move {
            match bridge::import_local_backup(raw).await {
                Ok(res) => {
                    on_feedback.run((true, format!("已成功导入 {} 条本地记录", res.imported_count)));
                }
                Err(err) => on_feedback.run((false, err.to_string())),
            }
            set_backup_busy.set(false);
        });
    });

    view! {
        {move || {
            let cur = draft.get()?;
            if app_mode.get() == AppMode::Local {
                let count = local_item_count.get();
                return Some(view! {
                    <div class="win-sec-title">"运行模式（本地独立运行）"</div>
                    <section class="dtd-form-card">
                        <div class="dtd-form-row">
                            <div class="dtd-form-stack">
                                <span class="dtd-form-label">"独立本机数据库"</span>
                                <span class="dtd-form-sub">
                                    {format!("当前有 {count} 条本机待办，仅本地存储与托盘到点提醒")}
                                </span>
                            </div>
                            <Button on_click=Callback::new(move |_| set_show_connect.update(|v| *v = !*v))>
                                {move || if show_connect.get() { "收起" } else { "连接服务器" }}
                            </Button>
                        </div>

                        <Show when=move || show_connect.get()>
                            <div class="dtd-form-divider"></div>
                            <form class="desktop-connect-panel" on:submit=on_connect_submit>
                                <div class="dtd-form-row">
                                    <span class="dtd-form-label">"服务器地址"</span>
                                    <input class="dtd-inline-input win-inline-wide" type="url"
                                        placeholder="http://127.0.0.1:8081"
                                        prop:value=move || conn_url.get()
                                        on:input=move |ev| set_conn_url.set(event_target_value(&ev))
                                    />
                                </div>
                                <div class="dtd-form-divider"></div>
                                <div class="dtd-form-row">
                                    <span class="dtd-form-label">"访问密码"</span>
                                    <input class="dtd-inline-input win-inline-wide" type="password"
                                        placeholder="输入服务器密码"
                                        prop:value=move || conn_password.get()
                                        on:input=move |ev| set_conn_password.set(event_target_value(&ev))
                                    />
                                </div>
                                <Show when=move || { local_item_count.get() > 0 }>
                                    <div class="dtd-form-divider"></div>
                                    <div class="dtd-form-row">
                                        <div class="dtd-form-stack">
                                            <span class="dtd-form-label">"导入本机待办到服务器"</span>
                                            <span class="dtd-form-sub">"关闭则保留本机库不上传，以后可随时切回"</span>
                                        </div>
                                        <ToggleSwitch
                                            checked=Signal::derive(move || import_local.get())
                                            on_change=Callback::new(move |on| set_import_local.set(on))
                                        />
                                    </div>
                                </Show>
                                <div class="desktop-connect-actions">
                                    <Button
                                        variant=ButtonVariant::Primary
                                        button_type="submit"
                                        disabled=connecting
                                    >
                                        {move || if connecting.get() { "连接并迁移中…" } else { "登录并切换为远端" }}
                                    </Button>
                                </div>
                            </form>
                        </Show>

                        <div class="dtd-form-divider"></div>
                        <div class="dtd-form-row">
                            <span class="dtd-form-label">"本地数据备份 (JSON)"</span>
                            <div class="desktop-inline-actions">
                                <Button disabled=backup_busy on_click=on_export>"导出"</Button>
                                <Button on_click=Callback::new(move |_| set_show_backup.update(|v| *v = !*v))>
                                    {move || if show_backup.get() { "隐藏" } else { "导入" }}
                                </Button>
                            </div>
                        </div>

                        <Show when=move || show_backup.get()>
                            <div class="desktop-backup-box">
                                <textarea
                                    class="desktop-backup-textarea"
                                    rows="5"
                                    placeholder="粘贴导出的 JSON 备份内容…"
                                    prop:value=move || backup_text.get()
                                    on:input=move |ev| set_backup_text.set(event_target_value(&ev))
                                />
                                <Button variant=ButtonVariant::Primary disabled=backup_busy on_click=on_import>
                                    "确认导入到本地库"
                                </Button>
                            </div>
                        </Show>
                    </section>
                }.into_any());
            }

            Some(view! {
                <div class="win-sec-title">"服务器与连接（支持自定义端口）"</div>
                <section class="dtd-form-card">
                    <div class="dtd-form-row">
                        <span class="dtd-form-label">"服务器地址"</span>
                        <input class="dtd-inline-input win-inline-wide" type="url"
                            placeholder="http://127.0.0.1:8081"
                            prop:value=cur.server_url.clone()
                            on:input=move |ev| set_draft.update(|d| if let Some(s) = d { s.server_url = event_target_value(&ev); })
                        />
                    </div>
                    <div class="dtd-form-divider"></div>
                    <div class="dtd-form-row">
                        <span class="dtd-form-label">"Web 地址（可选）"</span>
                        <input class="dtd-inline-input win-inline-wide" type="url"
                            placeholder="留空则沿用服务器地址"
                            prop:value=cur.web_base_url.clone().unwrap_or_default()
                            on:input=move |ev| set_draft.update(|d| if let Some(s) = d {
                                let v = event_target_value(&ev);
                                s.web_base_url = if v.trim().is_empty() { None } else { Some(v) };
                            })
                        />
                    </div>
                    <div class="dtd-form-divider"></div>
                    <div class="dtd-form-row">
                        <span class="dtd-form-label">"设备名称"</span>
                        <input class="dtd-inline-input win-inline-wide" type="text"
                            prop:value=cur.device_name.clone()
                            on:input=move |ev| set_draft.update(|d| if let Some(s) = d { s.device_name = event_target_value(&ev); })
                        />
                    </div>
                </section>
            }.into_any())
        }}
    }
}
