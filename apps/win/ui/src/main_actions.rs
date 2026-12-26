use crate::backend::TauriBackend;
use crate::bridge::{self, ConnStatus};
use crate::island_dom::{is_text_input_target, keyboard_event_to_chord};
use client_core::{DeepLinkOpenContext, DeepLinkOpenDecision, HistoryAction, NavigationAction};
use leptos::prelude::*;
use protocol::{Item, ItemId, NotificationTarget};
use std::collections::BTreeMap;
use ui::{
    Backend, FocusZone, QuickAddSubmit, ShortcutCapabilities, ShortcutContext, ShortcutOutcome,
    UiError, resolve_shortcut,
};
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

/// Resolve and execute a notification deep-link target for the Windows Main window,
/// fetching from the backend on cache miss instead of silently dropping the click.
pub fn open_deep_link_target(
    target: NotificationTarget,
    authenticated: bool,
    conn: ConnStatus,
    items_map: ReadSignal<BTreeMap<ItemId, Item>>,
    on_open_home: Callback<()>,
    on_open_item: Callback<Item>,
    show_toast: Callback<String>,
) {
    let map = items_map.get_untracked();
    let cached = target.item_id().and_then(|id| map.get(&id));
    let online = !matches!(conn, ConnStatus::Offline | ConnStatus::LoggedOut);
    match client_core::resolve_deep_link_open(DeepLinkOpenContext {
        target,
        target_library: None,
        active_library: None,
        authenticated,
        online,
        cached_item: cached,
    }) {
        DeepLinkOpenDecision::OpenHome => on_open_home.run(()),
        DeepLinkOpenDecision::OpenItem(item) => on_open_item.run(item),
        DeepLinkOpenDecision::ItemDeleted(_) => {
            show_toast.run("该事项已在回收站中，可前往回收站恢复".into());
        }
        DeepLinkOpenDecision::OfflineMissing(_) => {
            show_toast.run("当前处于离线状态，暂无法加载该事项".into());
        }
        DeepLinkOpenDecision::NeedLogin => {
            show_toast.run("请先登录后查看该事项".into());
        }
        DeepLinkOpenDecision::LibraryMismatch => {
            show_toast.run("该通知不属于当前数据库".into());
        }
        DeepLinkOpenDecision::FetchRemote(id) => {
            spawn_local(async move {
                match bridge::item_get(id).await {
                    Ok(item) if item.deleted_at.is_some() => {
                        show_toast.run("该事项已在回收站中，可前往回收站恢复".into());
                    }
                    Ok(item) => on_open_item.run(item),
                    Err(UiError::NotFound) => {
                        show_toast.run("未找到该事项，可能已被删除".into());
                    }
                    Err(err) => show_toast.run(err.to_string()),
                }
            });
        }
    }
}

/// Shared keyboard shortcut dispatcher for the Windows Main window using `ui::resolve_shortcut`.
/// Preserves native text undo/redo inside inputs and guards IME composition & key repeat.
pub fn handle_main_keydown(
    ev: &web_sys::KeyboardEvent,
    is_subpage: bool,
    actions: MainActions,
    on_back: Callback<()>,
    on_open_new: Callback<()>,
) {
    let is_composing = ev.is_composing() || ev.key_code() == 229;
    let Some(chord) = keyboard_event_to_chord(ev) else {
        return;
    };
    let zone = if is_text_input_target(ev) {
        FocusZone::TextInput
    } else {
        FocusZone::Page
    };
    let outcome = resolve_shortcut(
        ShortcutContext {
            zone,
            has_draft: false,
            list_len: 0,
            selected_idx: None,
            is_composing,
            is_subpage,
            capabilities: ShortcutCapabilities {
                can_collapse: false,
                can_type_to_input: false,
                can_inline_edit: false,
                can_open_new: true,
            },
        },
        chord,
    );
    match outcome {
        ShortcutOutcome::Unhandled => {}
        ShortcutOutcome::History(HistoryAction::Undo) => {
            ev.prevent_default();
            actions.on_undo.run(());
        }
        ShortcutOutcome::History(HistoryAction::Redo) => {
            ev.prevent_default();
            actions.on_redo.run(());
        }
        ShortcutOutcome::Navigation(NavigationAction::Back) => {
            ev.prevent_default();
            on_back.run(());
        }
        ShortcutOutcome::Navigation(NavigationAction::NewItem) => {
            ev.prevent_default();
            on_open_new.run(());
        }
        _ => {}
    }
}
