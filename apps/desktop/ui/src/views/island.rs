use crate::bridge::{
    self, EVENT_ISLAND_COLLAPSE, EVENT_ISLAND_EXPAND, EVENT_SETTINGS_CHANGED, LocalSettings,
    WindowStoreSignals,
};
use crate::components::island_list::IslandItemSection;
use crate::components::island_pill::{
    COMPACT_PILL_WIDTH_LOGICAL, IslandPill, is_compact_clock_pill,
};
use crate::island_actions::{IslandActionCtx, dispatch_island_intent};
use crate::island_dom::{
    current_local_hm, focus_input_by_id, keyboard_event_to_chord, listen_window_blur,
    set_interval_ms, set_timeout_ms, sync_island_expanded_height,
};
use crate::island_drag::IslandDragController;
use crate::island_model::IslandViewModel;
use crate::keymap::{FocusZone, resolve_island_key};
use leptos::prelude::*;
use protocol::{Item, ItemId, MoveTarget, Timestamp};
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn IslandView() -> impl IntoView {
    let store = WindowStoreSignals::new();
    let (expanded, set_expanded) = signal(false);
    let (locked, set_locked) = signal(true);
    let (offset_x, set_offset_x) = signal(0i32);
    let drag = IslandDragController::new(offset_x, set_offset_x);
    let (clock, set_clock) = signal(current_local_hm());

    let (focus_zone, set_focus_zone) = signal(FocusZone::Input);
    let (selected_idx, set_selected_idx) = signal(None::<usize>);
    let (draft, set_draft) = signal(String::new());
    let (editing_id, set_editing_id) = signal(None::<ItemId>);
    let (edit_text, set_edit_text) = signal(String::new());
    let (composing, set_composing) = signal(false);
    let (toast, set_toast) = signal(None::<String>);

    let on_toast = Callback::new(move |msg: String| {
        set_toast.set(Some(msg.clone()));
        set_timeout_ms(2200, move || {
            if toast.get_untracked().as_deref() == Some(msg.as_str()) {
                set_toast.set(None);
            }
        });
    });

    Effect::new(move |_| {
        spawn_local(async move {
            bridge::subscribe_store_events(store, move |snap| store.apply_snapshot(snap)).await;
            if let Ok(settings) = bridge::fetch_settings().await {
                bridge::apply_theme_and_glass(&settings);
                set_locked.set(settings.island.position_locked);
                set_offset_x.set(settings.island.offset_x);
            }
            if let Ok(snap) = bridge::fetch_snapshot_with_retry().await {
                store.apply_snapshot(snap);
            }
        });
        bridge::listen_event::<LocalSettings>(EVENT_SETTINGS_CHANGED, move |s| {
            bridge::apply_theme_and_glass(&s);
            set_locked.set(s.island.position_locked);
            set_offset_x.set(s.island.offset_x);
        });
        bridge::listen_event::<serde_json::Value>(EVENT_ISLAND_EXPAND, move |_| {
            set_editing_id.set(None);
            set_focus_zone.set(FocusZone::Input);
            set_selected_idx.set(None);
            sync_island_expanded_height();
            set_timeout_ms(16, move || {
                set_expanded.set(true);
                sync_island_expanded_height();
                focus_input_by_id("island-quick-input", false);
            });
        });
        bridge::listen_event::<serde_json::Value>(EVENT_ISLAND_COLLAPSE, move |_| {
            set_editing_id.set(None);
            set_expanded.set(false);
        });
        listen_window_blur(move || {
            if expanded.get_untracked() && !composing.get_untracked() {
                spawn_local(bridge::island_blur());
            }
        });
        set_interval_ms(10_000, move || {
            set_clock.set(current_local_hm());
            store.set_now_tick.update(|n| *n = n.wrapping_add(1));
        });
    });

    let vm = Memo::new(move |_| {
        let _ = store.now_tick.get();
        let all: Vec<Item> = store.items_map.get().into_values().collect();
        IslandViewModel::from_items(&all, store.today.get(), Timestamp::now(), &store.tz.get())
    });
    let compact_pill = Memo::new(move |_| is_compact_clock_pill(&vm.get(), store.conn.get()));
    let active_timed = Signal::derive(move || vm.get().summary.active_timed);
    let untimed_items = Signal::derive(move || vm.get().summary.untimed);
    let timed_base = Signal::derive(|| 0usize);
    let untimed_base = Signal::derive(move || vm.get().summary.active_timed.len());

    Effect::new(move |_| {
        let width = compact_pill.get().then_some(COMPACT_PILL_WIDTH_LOGICAL);
        spawn_local(bridge::island_set_pill_width(width));
    });

    Effect::new(move |_| {
        let _ = vm.get();
        let _ = toast.get();
        if expanded.get() {
            set_timeout_ms(0, sync_island_expanded_height);
        }
    });

    let on_reorder_untimed = Callback::new(move |(id, target): (ItemId, MoveTarget)| {
        spawn_local(async move {
            match bridge::item_move(id, target).await {
                Ok(_) => on_toast.run("已调整顺序 · Ctrl+Z 撤销".into()),
                Err(err) => on_toast.run(err.to_string()),
            }
        });
    });

    let parse_chip = Memo::new(move |_| {
        let raw = draft.get();
        if raw.trim().is_empty() {
            return None;
        }
        let parts: Vec<String> = quickadd::parse(&raw, store.today.get(), &store.tz.get())
            .spans
            .into_iter()
            .map(|s| s.text)
            .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    });

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        if !expanded.get_untracked() {
            return;
        }
        let is_comp = composing.get_untracked() || ev.is_composing() || ev.key_code() == 229;
        let Some(chord) = keyboard_event_to_chord(&ev) else {
            return;
        };
        let model = vm.get_untracked();
        let list_len = model.flat_items().len();
        let Some(intent) = resolve_island_key(
            focus_zone.get_untracked(),
            chord,
            !draft.get_untracked().is_empty(),
            list_len,
            selected_idx.get_untracked(),
            is_comp,
        ) else {
            return;
        };
        ev.prevent_default();
        let ctx = IslandActionCtx {
            today: store.today,
            tz: store.tz,
            draft,
            set_draft,
            set_focus_zone,
            selected_idx,
            set_selected_idx,
            editing_id,
            set_editing_id,
            edit_text,
            set_edit_text,
            on_toast,
        };
        dispatch_island_intent(intent, &model, &ctx);
    };

    view! {
        <div
            class=move || if expanded.get() { "island-host is-expanded" } else { "island-host" }
            on:click=move |_| if expanded.get_untracked() { spawn_local(bridge::island_blur()); }
        >
            <div
                id="island-surface"
                tabindex="-1"
                class=move || format!(
                    "island-surface {}{}{}{}{}",
                    if expanded.get() { "expanded" } else { "collapsed" },
                    if !expanded.get() && compact_pill.get() { " is-compact" } else { "" },
                    if !locked.get() { " unlocked" } else { "" },
                    if drag.is_dragging() { " is-dragging" } else { "" },
                    if drag.is_snapped() { " is-snapped" } else { "" }
                )
                on:keydown=on_keydown
                on:pointerdown=move |ev| drag.on_pointer_down(ev, expanded.get_untracked(), locked.get_untracked())
                on:pointermove=move |ev| drag.on_pointer_move(ev)
                on:pointerup=move |ev| drag.on_pointer_end(ev, true)
                on:pointercancel=move |ev| drag.on_pointer_end(ev, false)
                on:click=move |ev: web_sys::MouseEvent| {
                    ev.stop_propagation();
                    if !drag.take_suppress_click() && !expanded.get_untracked() {
                        spawn_local(bridge::island_expand());
                    }
                }
            >
                <IslandPill vm=vm conn=store.conn clock=clock />

                <div id="island-exp-inner" class="island-expanded">
                    <div class="island-input-box">
                        <input
                            id="island-quick-input"
                            class="island-input"
                            placeholder="快速添加待办，写时间自动定时，回车保存…"
                            prop:value=move || draft.get()
                            on:input=move |ev| set_draft.set(event_target_value(&ev))
                            on:focus=move |_| {
                                set_focus_zone.set(FocusZone::Input);
                                set_selected_idx.set(None);
                            }
                            on:compositionstart=move |_| {
                                set_composing.set(true);
                                spawn_local(bridge::island_set_composing(true));
                            }
                            on:compositionend=move |_| {
                                set_composing.set(false);
                                spawn_local(bridge::island_set_composing(false));
                            }
                        />
                        {move || parse_chip.get().map(|c| view! { <span class="island-chip">{c}</span> })}
                    </div>

                    <div class="island-list">
                        <Show when=move || !active_timed.get().is_empty()>
                            <IslandItemSection
                                title="当前"
                                grouped_day=Signal::derive(move || Some(store.today.get()))
                                items=active_timed base_idx=timed_base today=store.today tz=store.tz
                                focus_zone=focus_zone selected_idx=selected_idx editing_id=editing_id
                                edit_text=edit_text set_focus_zone=set_focus_zone
                                set_selected_idx=set_selected_idx set_edit_text=set_edit_text
                                set_composing=set_composing on_toast=on_toast
                                show_time=true
                            />
                        </Show>
                        <Show when=move || !active_timed.get().is_empty() && !untimed_items.get().is_empty()>
                            <div class="island-divider"></div>
                        </Show>
                        <Show when=move || !untimed_items.get().is_empty()>
                            <IslandItemSection
                                title="待办"
                                grouped_day=Signal::derive(|| None)
                                items=untimed_items base_idx=untimed_base today=store.today tz=store.tz
                                focus_zone=focus_zone selected_idx=selected_idx editing_id=editing_id
                                edit_text=edit_text set_focus_zone=set_focus_zone
                                set_selected_idx=set_selected_idx set_edit_text=set_edit_text
                                set_composing=set_composing on_toast=on_toast
                                show_time=false
                                reorderable=true
                                on_reorder=on_reorder_untimed
                            />
                        </Show>
                        <Show when=move || active_timed.get().is_empty() && untimed_items.get().is_empty()>
                            <div class="island-empty gi-text">"暂无待办"</div>
                        </Show>
                    </div>

                    {move || toast.get().map(|m| view! { <div class="island-toast gi-text">{m}</div> })}
                </div>
            </div>
        </div>
    }
}
