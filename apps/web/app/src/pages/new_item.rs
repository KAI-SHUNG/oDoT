use crate::services::WebServices;
use crate::store::AppStore;
use leptos::prelude::*;
use protocol::{Item, ItemId, NewItem, PatchItem, Timestamp};
use ui::ItemFormView;

/// Thin Web adapter around shared `ui::ItemFormView`.
#[component]
pub fn ItemFormPage(
    item: Option<Item>,
    #[prop(default = false)] default_date_enabled: bool,
    on_close: Callback<()>,
) -> impl IntoView {
    let store = expect_context::<AppStore>();
    let items_svc = StoredValue::new(expect_context::<WebServices>().items);

    let (submitting, set_submitting) = signal(false);
    let (error, set_error) = signal(Option::<String>::None);
    let now = Signal::derive(move || {
        let _ = store.now_tick.get();
        store.calendar.get_untracked().effective_now(Timestamp::now())
    });

    let on_create = Callback::new(move |input: NewItem| {
        if submitting.get_untracked() {
            return;
        }
        let svc = items_svc.get_value();
        set_error.set(None);
        set_submitting.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.create_item(input).await {
                Ok(_) => {
                    set_submitting.set(false);
                    on_close.run(());
                }
                Err(err) => {
                    set_submitting.set(false);
                    set_error.set(Some(err.to_string()));
                }
            }
        });
    });

    let on_update = Callback::new(move |(id, patch, ver): (ItemId, PatchItem, u32)| {
        if submitting.get_untracked() {
            return;
        }
        let svc = items_svc.get_value();
        set_error.set(None);
        set_submitting.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.patch_item(id, patch, ver).await {
                Ok(_) => {
                    set_submitting.set(false);
                    on_close.run(());
                }
                Err(err) => {
                    set_submitting.set(false);
                    set_error.set(Some(err.to_string()));
                }
            }
        });
    });

    let on_delete = Callback::new(move |id: ItemId| {
        if submitting.get_untracked() {
            return;
        }
        let svc = items_svc.get_value();
        set_error.set(None);
        set_submitting.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.delete_item(id).await {
                Ok(()) => {
                    set_submitting.set(false);
                    on_close.run(());
                }
                Err(err) => {
                    set_submitting.set(false);
                    set_error.set(Some(err.to_string()));
                }
            }
        });
    });

    view! {
        <ItemFormView
            item=item
            default_date_enabled=default_date_enabled
            today=Signal::derive(move || store.today.get())
            now=now
            tz=Signal::derive(move || store.tz.get())
            week_start=Signal::derive(move || store.settings.get().map_or(1, |s| s.week_start))
            submitting=submitting
            error=error
            delete_label="移入回收站"
            on_cancel=on_close
            on_create=on_create
            on_update=on_update
            on_delete=on_delete
            on_validation_error=Callback::new(move |msg| set_error.set(Some(msg)))
        />
    }
}
