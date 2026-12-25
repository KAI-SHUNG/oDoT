use crate::backend::TauriBackend;
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, NewItem, PatchItem, TzName};
use ui::{Backend, ItemFormView};
use wasm_bindgen_futures::spawn_local;

/// Thin Windows Main-window adapter around shared `ui::ItemFormView` using `TauriBackend`.
#[component]
pub fn MainItemFormView(
    item: Option<Item>,
    today: ReadSignal<CivilDate>,
    tz: ReadSignal<TzName>,
    on_close: Callback<()>,
) -> impl IntoView {
    let backend = TauriBackend;
    let (submitting, set_submitting) = signal(false);
    let (error, set_error) = signal(Option::<String>::None);

    let on_create = {
        let backend = backend.clone();
        Callback::new(move |input: NewItem| {
            let backend = backend.clone();
            set_error.set(None);
            set_submitting.set(true);
            spawn_local(async move {
                match backend.create_item(input).await {
                    Ok(_) => on_close.run(()),
                    Err(err) => {
                        set_submitting.set(false);
                        set_error.set(Some(err.to_string()));
                    }
                }
            });
        })
    };

    let on_update = {
        let backend = backend.clone();
        Callback::new(move |(id, patch, ver): (ItemId, PatchItem, u32)| {
            let backend = backend.clone();
            set_error.set(None);
            set_submitting.set(true);
            spawn_local(async move {
                match backend.patch_item(id, patch, ver).await {
                    Ok(_) => on_close.run(()),
                    Err(err) => {
                        set_submitting.set(false);
                        set_error.set(Some(err.to_string()));
                    }
                }
            });
        })
    };

    let on_delete = Callback::new(move |id: ItemId| {
        let backend = backend.clone();
        spawn_local(async move {
            match backend.delete_item(id).await {
                Ok(()) => on_close.run(()),
                Err(err) => set_error.set(Some(err.to_string())),
            }
        });
    });

    view! {
        <main class="win-main-shell">
            <ItemFormView
                item=item
                default_date_enabled=true
                today=today
                tz=tz
                submitting=submitting
                error=error
                delete_label="移入回收站"
                on_cancel=on_close
                on_create=on_create
                on_update=on_update
                on_delete=on_delete
                on_validation_error=Callback::new(move |msg| set_error.set(Some(msg)))
            />
        </main>
    }
}
