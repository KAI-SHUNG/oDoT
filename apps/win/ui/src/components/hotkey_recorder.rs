use crate::bridge::{self, HotkeyAction};
use crate::hotkey_capture::key_chord_to_accelerator;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// Interactive global hotkey recorder with live OS + self conflict probing (`hotkey_record_test`).
#[component]
pub fn HotkeyRecorderRow(
    label: &'static str,
    hint: &'static str,
    action: HotkeyAction,
    #[prop(into)] value: Signal<String>,
    on_change: Callback<String>,
    on_probe_feedback: Callback<(bool, String)>,
) -> impl IntoView {
    let (recording, set_recording) = signal(false);

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        if !recording.get_untracked() {
            return;
        }
        ev.prevent_default();
        ev.stop_propagation();
        if ev.key() == "Escape" {
            set_recording.set(false);
            return;
        }
        match key_chord_to_accelerator(
            &ev.key(),
            &ev.code(),
            ev.ctrl_key(),
            ev.alt_key(),
            ev.shift_key(),
            ev.meta_key(),
        ) {
            Ok(None) => {} // Still holding modifier key.
            Ok(Some(accel)) => {
                set_recording.set(false);
                spawn_local(async move {
                    match bridge::hotkey_record_test(accel, Some(action)).await {
                        Ok(res) => {
                            on_change.run(res.normalized.clone());
                            on_probe_feedback.run((
                                true,
                                format!("{label} 可用：{}（点击保存生效）", res.normalized),
                            ));
                        }
                        Err(err) => {
                            on_probe_feedback.run((false, format!("快捷键冲突：{err}")));
                        }
                    }
                });
            }
            Err(msg) => {
                on_probe_feedback.run((false, msg.to_string()));
            }
        }
    };

    view! {
        <div class="dtd-form-row">
            <div class="dtd-form-stack">
                <span class="dtd-form-label">{label}</span>
                <span class="dtd-form-sub">{hint}</span>
            </div>
            <div class="win-hotkey-rec">
                <button
                    type="button"
                    class=move || if recording.get() { "win-hotkey-box is-recording" } else { "win-hotkey-box" }
                    on:click=move |_| set_recording.set(true)
                    on:blur=move |_| set_recording.set(false)
                    on:keydown=on_keydown
                >
                    {move || {
                        if recording.get() {
                            "请按下组合键…".to_string()
                        } else {
                            let cur = value.get();
                            if cur.is_empty() { "未绑定".to_string() } else { cur }
                        }
                    }}
                </button>
                <button
                    type="button"
                    class="dtd-text-btn"
                    title="禁用此快捷键"
                    on:click=move |_| {
                        on_change.run(String::new());
                        on_probe_feedback.run((true, format!("已清除 {label}（点击保存生效）")));
                    }
                >
                    "清除"
                </button>
            </div>
        </div>
    }
}
