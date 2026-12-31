use crate::router::WebRoute;
use crate::services::ItemService;
use crate::store::AppStore;
use client_core::{
    DeepLinkOpenContext, DeepLinkOpenDecision, HistoryAction, NavigationAction,
    resolve_deep_link_open,
};
use leptos::prelude::*;
use protocol::{ItemId, MoveTarget, NotificationTarget, Timestamp};
use ui::{
    ConnState, FocusZone, QuickAddSubmit, ShortcutCapabilities, ShortcutContext, ShortcutOutcome,
    UiError, is_text_input_target, keyboard_event_to_chord, resolve_shortcut,
};

/// Cross-page action callbacks & busy states owned by `AuthenticatedShell` so route transitions
/// never drop in-flight mutations and errors stay visible via the shared toast pill.
#[derive(Clone, Copy)]
pub struct ShellActions {
    pub quick_add_busy: ReadSignal<bool>,
    pub history_busy: ReadSignal<bool>,
    pub on_quick_add: Callback<QuickAddSubmit>,
    pub on_toggle_item: Callback<(ItemId, bool)>,
    pub on_delete_item: Callback<ItemId>,
    pub on_restore_item: Callback<ItemId>,
    pub on_move_item: Callback<(ItemId, MoveTarget)>,
    pub on_undo: Callback<()>,
    pub on_redo: Callback<()>,
}

pub fn build_shell_actions(
    items_svc: StoredValue<ItemService>,
    store: AppStore,
    show_toast: Callback<String>,
) -> ShellActions {
    let (quick_add_busy, set_quick_add_busy) = signal(false);
    let (history_busy, set_history_busy) = signal(false);

    let on_quick_add = Callback::new(move |sub: QuickAddSubmit| {
        if quick_add_busy.get_untracked() {
            return;
        }
        let now = store.calendar.get_untracked().effective_now(Timestamp::now());
        let input = match sub.into_new_item_at(
            None,
            store.today.get_untracked(),
            now,
            &store.tz.get_untracked(),
        ) {
            Ok(it) => it,
            Err(msg) => {
                show_toast.run(msg.into());
                return;
            }
        };
        let svc = items_svc.get_value();
        set_quick_add_busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match svc.create_item(input).await {
                Ok(_) => show_toast.run("已添加".into()),
                Err(err) => show_toast.run(err.to_string()),
            }
            set_quick_add_busy.set(false);
        });
    });

    let on_toggle_item = Callback::new(move |(id, done): (ItemId, bool)| {
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(err) = svc.toggle_complete(id, done).await {
                show_toast.run(err.to_string());
            }
        });
    });

    let on_delete_item = Callback::new(move |id: ItemId| {
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.delete_item(id).await {
                Ok(()) => show_toast.run("已移入回收站".into()),
                Err(err) => show_toast.run(err.to_string()),
            }
        });
    });

    let on_restore_item = Callback::new(move |id: ItemId| {
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.restore_item(id).await {
                Ok(_) => show_toast.run("已恢复".into()),
                Err(err) => show_toast.run(err.to_string()),
            }
        });
    });

    let on_move_item = Callback::new(move |(id, target): (ItemId, MoveTarget)| {
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(err) = svc.move_item(id, target).await {
                show_toast.run(err.to_string());
            }
        });
    });

    let on_undo = Callback::new(move |()| {
        if history_busy.get_untracked() {
            return;
        }
        set_history_busy.set(true);
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.undo().await {
                Ok(true) => show_toast.run("已撤回".into()),
                Ok(false) => {}
                Err(err) => show_toast.run(err.to_string()),
            }
            set_history_busy.set(false);
        });
    });

    let on_redo = Callback::new(move |()| {
        if history_busy.get_untracked() {
            return;
        }
        set_history_busy.set(true);
        let svc = items_svc.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            match svc.redo().await {
                Ok(true) => show_toast.run("已重做".into()),
                Ok(false) => {}
                Err(err) => show_toast.run(err.to_string()),
            }
            set_history_busy.set(false);
        });
    });

    ShellActions {
        quick_add_busy,
        history_busy,
        on_quick_add,
        on_toggle_item,
        on_delete_item,
        on_restore_item,
        on_move_item,
        on_undo,
        on_redo,
    }
}

/// Resolve an `EditItem(id)` deep-link against the local cache, fetching remotely on cache miss
/// or reporting deleted/offline/not-found errors without leaving the view stuck loading.
pub fn resolve_edit_deep_link(
    id: ItemId,
    store: AppStore,
    items_svc: StoredValue<ItemService>,
    set_deep_link_error: WriteSignal<Option<(ItemId, String)>>,
) {
    let items = store.items.get_untracked();
    let cached = items.get(&id);
    let online = !matches!(store.conn.get_untracked(), ConnState::Offline);
    match resolve_deep_link_open(DeepLinkOpenContext {
        target: NotificationTarget::Item { item_id: id },
        target_library: None,
        active_library: None,
        authenticated: true,
        online,
        cached_item: cached,
    }) {
        DeepLinkOpenDecision::OpenItem(_) => set_deep_link_error.set(None),
        DeepLinkOpenDecision::ItemDeleted(_) => {
            set_deep_link_error.set(Some((id, "该事项已在回收站中，可前往回收站恢复".into())));
        }
        DeepLinkOpenDecision::OfflineMissing(_) => {
            set_deep_link_error.set(Some((id, "当前处于离线状态，暂无法加载该事项".into())));
        }
        DeepLinkOpenDecision::FetchRemote(fetch_id) => {
            set_deep_link_error.set(None);
            let svc = items_svc.get_value();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(err) = svc.fetch_item(fetch_id).await {
                    let msg = match err {
                        UiError::NotFound => "未找到该事项，可能已被删除".to_string(),
                        other => other.to_string(),
                    };
                    set_deep_link_error.set(Some((fetch_id, msg)));
                }
            });
        }
        DeepLinkOpenDecision::OpenHome
        | DeepLinkOpenDecision::NeedLogin
        | DeepLinkOpenDecision::LibraryMismatch => set_deep_link_error.set(None),
    }
}

pub fn handle_shell_keydown(
    ev: &web_sys::KeyboardEvent,
    cur_route: &WebRoute,
    return_route: ReadSignal<WebRoute>,
    actions: ShellActions,
    on_navigate: impl Fn(WebRoute),
    on_open_new: impl Fn(),
) {
    let is_composing = ev.is_composing() || ev.key_code() == 229;
    let Some(chord) = keyboard_event_to_chord(ev) else {
        return;
    };
    let is_subpage = !matches!(cur_route, WebRoute::List);
    let can_undo_redo = matches!(
        cur_route,
        WebRoute::List | WebRoute::All | WebRoute::Done | WebRoute::Trash
    );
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
                can_open_new: matches!(cur_route, WebRoute::List),
                can_undo_redo,
                can_reorder: false,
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
            let back = match cur_route {
                WebRoute::NewItem | WebRoute::EditItem(_) => return_route.get_untracked(),
                _ => WebRoute::List,
            };
            on_navigate(back);
        }
        ShortcutOutcome::Navigation(NavigationAction::NewItem) => {
            ev.prevent_default();
            on_open_new();
        }
        _ => {}
    }
}
