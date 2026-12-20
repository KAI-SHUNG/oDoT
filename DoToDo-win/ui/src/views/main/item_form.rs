use crate::bridge;
use crate::components::schedule_card::ScheduleCard;
use crate::main_form::MainItemDraft;
use dotodo_protocol::{CivilDate, Item, Priority, TzName};
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn MainItemFormView(
    item: Option<Item>,
    today: ReadSignal<CivilDate>,
    tz: ReadSignal<TzName>,
    on_close: Callback<()>,
) -> impl IntoView {
    let is_edit = item.is_some();
    let edit_meta = StoredValue::new(
        item.as_ref()
            .map(|it| (it.id, it.version, it.kind, it.schedule.clone())),
    );
    let init = match &item {
        Some(it) => MainItemDraft::from_item(it, today.get_untracked(), &tz.get_untracked()),
        None => MainItemDraft::for_new(today.get_untracked()),
    };

    let (draft, set_draft) = signal(init);
    let (submitting, set_submitting) = signal(false);
    let (error, set_error) = signal(Option::<String>::None);

    let can_submit = Memo::new(move |_| !draft.get().title.trim().is_empty() && !submitting.get());

    let handle_submit = move |_| {
        if !can_submit.get_untracked() {
            return;
        }
        let cur = draft.get_untracked();
        let cur_tz = tz.get_untracked();
        if let Some((id, ver, orig_kind, orig_schedule)) = edit_meta.get_value() {
            let patch = match cur.to_patch_item(orig_kind, orig_schedule.as_ref(), &cur_tz) {
                Ok(p) => p,
                Err(msg) => return set_error.set(Some(msg)),
            };
            set_error.set(None);
            set_submitting.set(true);
            spawn_local(async move {
                match bridge::item_update(id, patch, Some(ver)).await {
                    Ok(_) => on_close.run(()),
                    Err(err) => {
                        set_submitting.set(false);
                        set_error.set(Some(err.to_string()));
                    }
                }
            });
        } else {
            let input = match cur.to_new_item(&cur_tz) {
                Ok(i) => i,
                Err(msg) => return set_error.set(Some(msg)),
            };
            set_error.set(None);
            set_submitting.set(true);
            spawn_local(async move {
                match bridge::item_create(input).await {
                    Ok(_) => on_close.run(()),
                    Err(err) => {
                        set_submitting.set(false);
                        set_error.set(Some(err.to_string()));
                    }
                }
            });
        }
    };

    let handle_delete = move |_| {
        let Some((id, _, _, _)) = edit_meta.get_value() else {
            return;
        };
        spawn_local(async move {
            match bridge::item_delete(id).await {
                Ok(_) => on_close.run(()),
                Err(err) => set_error.set(Some(err.to_string())),
            }
        });
    };

    view! {
        <main class="win-main-shell">
            <header class="win-sub-header">
                <button type="button" class="win-text-btn" on:click=move |_| on_close.run(())>"取消"</button>
                <h2 class="win-sub-title">{if is_edit { "编辑事项" } else { "新提醒事项" }}</h2>
                <button
                    type="button"
                    class="win-sub-right win-text-btn primary"
                    disabled=move || !can_submit.get()
                    on:click=handle_submit
                >
                    {move || match (submitting.get(), is_edit) {
                        (true, true) => "保存中",
                        (true, false) => "添加中",
                        (false, true) => "保存",
                        (false, false) => "添加",
                    }}
                </button>
            </header>

            <section class="win-form-card">
                <input
                    class="win-plain-input"
                    type="text"
                    placeholder="标题"
                    autofocus=!is_edit
                    prop:value=move || draft.get().title
                    on:input=move |ev| set_draft.update(|d| d.title = event_target_value(&ev))
                />
                <div class="win-divider"></div>
                <textarea
                    class="win-plain-textarea"
                    rows=3
                    placeholder="备注"
                    prop:value=move || draft.get().notes
                    on:input=move |ev| set_draft.update(|d| d.notes = event_target_value(&ev))
                ></textarea>
            </section>

            <ScheduleCard draft=draft set_draft=set_draft today=today.into() />

            <section class="win-form-card">
                <div class="win-form-row">
                    <span class="win-form-label">"优先级"</span>
                    <select
                        class="win-inline-select"
                        prop:value=move || draft.get().priority.0.to_string()
                        on:change=move |ev| {
                            let v: u8 = event_target_value(&ev).parse().unwrap_or(0);
                            set_draft.update(|d| d.priority = Priority(v.min(3)));
                        }
                    >
                        <option value="0">"无"</option>
                        <option value="1">"低"</option>
                        <option value="2">"中"</option>
                        <option value="3">"高"</option>
                    </select>
                </div>
                <div class="win-divider"></div>
                <div class="win-form-row">
                    <span class="win-form-label">"标签"</span>
                    <input
                        class="win-inline-input wide"
                        type="text"
                        placeholder="可选，逗号或空格分隔"
                        prop:value=move || draft.get().tags_text
                        on:input=move |ev| set_draft.update(|d| d.tags_text = event_target_value(&ev))
                    />
                </div>
            </section>

            {is_edit.then(|| view! {
                <section class="win-form-card">
                    <button type="button" class="win-danger-btn" on:click=handle_delete>
                        "移入回收站"
                    </button>
                </section>
            })}

            {move || error.get().map(|msg| view! { <div class="win-status-msg err">{msg}</div> })}
        </main>
    }
}
