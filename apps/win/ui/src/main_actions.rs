use crate::backend::TauriBackend;
use crate::bridge;
use leptos::prelude::*;
use protocol::ItemId;
use ui::{Backend, QuickAddSubmit};
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, Copy)]
pub struct MainActions {
    pub on_quick_add: Callback<QuickAddSubmit>,
    pub on_toggle_item: Callback<(ItemId, bool)>,
    pub on_delete_item: Callback<ItemId>,
    pub on_restore_item: Callback<ItemId>,
    pub on_undo: Callback<()>,
    pub on_redo: Callback<()>,
}

pub fn build_main_actions(
    set_can_undo: WriteSignal<bool>,
    set_can_redo: WriteSignal<bool>,
    show_toast: Callback<String>,
) -> MainActions {
    let backend = TauriBackend;
    let on_quick_add = {
        let backend = backend.clone();
        Callback::new(move |sub: QuickAddSubmit| {
            let backend = backend.clone();
            let input = match sub.into_new_item(None) {
                Ok(it) => it,
                Err(msg) => {
                    show_toast.run(msg.into());
                    return;
                }
            };
            spawn_local(async move {
                match backend.create_item(input).await {
                    Ok(_) => show_toast.run("已添加".into()),
                    Err(e) => show_toast.run(e.to_string()),
                }
            });
        })
    };
    let on_toggle_item = {
        let backend = backend.clone();
        Callback::new(move |(id, done): (ItemId, bool)| {
            let backend = backend.clone();
            spawn_local(async move {
                let res = if done {
                    backend.complete_item(id).await
                } else {
                    backend.reopen_item(id).await
                };
                if let Err(e) = res {
                    show_toast.run(e.to_string());
                }
            });
        })
    };
    let on_delete_item = {
        let backend = backend.clone();
        Callback::new(move |id: ItemId| {
            let backend = backend.clone();
            spawn_local(async move {
                match backend.delete_item(id).await {
                    Ok(()) => show_toast.run("已移入回收站".into()),
                    Err(e) => show_toast.run(e.to_string()),
                }
            });
        })
    };
    let on_restore_item = Callback::new(move |id: ItemId| {
        let backend = backend.clone();
        spawn_local(async move {
            match backend.restore_item(id).await {
                Ok(_) => show_toast.run("已恢复".into()),
                Err(e) => show_toast.run(e.to_string()),
            }
        });
    });
    let on_undo = Callback::new(move |_| {
        spawn_local(async move {
            if let Ok(res) = bridge::history_undo().await {
                set_can_undo.set(res.can_undo);
                set_can_redo.set(res.can_redo);
                if let Some(msg) = res.summary {
                    show_toast.run(msg);
                }
            }
        });
    });
    let on_redo = Callback::new(move |_| {
        spawn_local(async move {
            if let Ok(res) = bridge::history_redo().await {
                set_can_undo.set(res.can_undo);
                set_can_redo.set(res.can_redo);
                if let Some(msg) = res.summary {
                    show_toast.run(msg);
                }
            }
        });
    });

    MainActions {
        on_quick_add,
        on_toggle_item,
        on_delete_item,
        on_restore_item,
        on_undo,
        on_redo,
    }
}
