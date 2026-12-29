use crate::components::ScheduleCard;
use crate::forms::ItemFormDraft;
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, NewItem, PatchItem, Priority, Timestamp, TzName};

/// Controlled, platform-agnostic Create / Edit item form shared by Web and Windows clients.
/// Performs pure local validation via `ItemFormDraft` and emits typed callbacks to the host shell.
#[component]
pub fn ItemFormView(
    item: Option<Item>,
    #[prop(default = false)] default_date_enabled: bool,
    #[prop(into)] today: Signal<CivilDate>,
    #[prop(into)] now: Signal<Timestamp>,
    #[prop(into)] tz: Signal<TzName>,
    #[prop(optional, into)] week_start: Option<Signal<u8>>,
    #[prop(into)] submitting: Signal<bool>,
    #[prop(into)] error: Signal<Option<String>>,
    #[prop(default = "删除此事项")] delete_label: &'static str,
    on_cancel: Callback<()>,
    on_create: Callback<NewItem>,
    on_update: Callback<(ItemId, PatchItem, u32)>,
    on_delete: Callback<ItemId>,
    on_validation_error: Callback<String>,
) -> impl IntoView {
    let is_edit = item.is_some();
    let edit_meta = StoredValue::new(
        item.as_ref()
            .map(|it| (it.id, it.version, it.kind, it.schedule.clone())),
    );
    let init_draft = match &item {
        Some(it) => ItemFormDraft::from_item(it, today.get_untracked(), &tz.get_untracked()),
        None => ItemFormDraft::for_new(default_date_enabled, today.get_untracked()),
    };

    let (draft, set_draft) = signal(init_draft);
    let title_ref = NodeRef::<leptos::html::Input>::new();
    if !is_edit {
        Effect::new(move |_| {
            if let Some(el) = title_ref.get() {
                let _ = el.focus();
            }
        });
    }

    let can_submit = Memo::new(move |_| !draft.get().title.trim().is_empty() && !submitting.get());

    let handle_submit = move |_| {
        if !can_submit.get_untracked() {
            return;
        }
        let cur = draft.get_untracked();
        let cur_now = now.get_untracked();
        let cur_tz = tz.get_untracked();

        if let Some((id, ver, orig_kind, orig_schedule)) = edit_meta.get_value() {
            match cur.to_patch_item_at(orig_kind, orig_schedule.as_ref(), cur_now, &cur_tz) {
                Ok(patch) => on_update.run((id, patch, ver)),
                Err(msg) => on_validation_error.run(msg),
            }
        } else {
            match cur.to_new_item_at(cur_now, &cur_tz) {
                Ok(input) => on_create.run(input),
                Err(msg) => on_validation_error.run(msg),
            }
        }
    };

    let handle_delete = move |_| {
        if submitting.get_untracked() {
            return;
        }
        if let Some((id, _, _, _)) = edit_meta.get_value() {
            on_delete.run(id);
        }
    };

    view! {
        <div
            class="dtd-sheet-page"
            role="dialog"
            aria-modal="true"
            aria-label=if is_edit { "编辑事项" } else { "新提醒事项" }
        >
            <header class="dtd-sub-header">
                <button
                    type="button"
                    class="dtd-text-btn dtd-sub-left"
                    on:click=move |_| on_cancel.run(())
                >
                    "取消"
                </button>
                <h2 class="dtd-sub-title">{if is_edit { "编辑事项" } else { "新提醒事项" }}</h2>
                <button
                    type="button"
                    class="dtd-text-btn dtd-text-btn-primary dtd-sub-right"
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

            <div class="dtd-sheet-body">
                <section class="dtd-form-card">
                    <input
                        node_ref=title_ref
                        class="dtd-plain-input"
                        type="text"
                        placeholder="标题"
                        autofocus=!is_edit
                        prop:value=move || draft.get().title
                        on:input=move |ev| set_draft.update(|d| d.title = event_target_value(&ev))
                    />
                    <div class="dtd-form-divider"></div>
                    <textarea
                        class="dtd-plain-textarea"
                        rows=3
                        placeholder="备注"
                        prop:value=move || draft.get().notes
                        on:input=move |ev| set_draft.update(|d| d.notes = event_target_value(&ev))
                    ></textarea>
                </section>

                <ScheduleCard
                    draft=draft
                    set_draft=set_draft
                    today=today
                    now=now
                    tz=tz
                    week_start=Signal::derive(move || week_start.map_or(1, |s| s.get()))
                />

                <section class="dtd-form-card">
                    <div class="dtd-form-row">
                        <span class="dtd-form-label">"优先级"</span>
                        <select
                            class="dtd-inline-select"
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
                    <div class="dtd-form-divider"></div>
                    <div class="dtd-form-row">
                        <span class="dtd-form-label">"标签"</span>
                        <input
                            class="dtd-inline-input"
                            type="text"
                            placeholder="可选，逗号或空格分隔"
                            prop:value=move || draft.get().tags_text
                            on:input=move |ev| set_draft.update(|d| d.tags_text = event_target_value(&ev))
                        />
                    </div>
                </section>

                {is_edit.then(|| view! {
                    <section class="dtd-form-card">
                        <button
                            type="button"
                            class="dtd-danger-btn"
                            disabled=move || submitting.get()
                            on:click=handle_delete
                        >
                            {delete_label}
                        </button>
                    </section>
                })}

                <Show when=move || error.get().is_some()>
                    <div class="dtd-status-msg is-err" role="alert">
                        {move || error.get().unwrap_or_default()}
                    </div>
                </Show>
            </div>
        </div>
    }
}
