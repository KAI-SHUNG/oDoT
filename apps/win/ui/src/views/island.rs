use crate::bridge::{
    self, ConnStatus, LocalSettingsDto, StoreDeltaDto, StoreSnapshotDto,
};
use crate::components::island_list::IslandItemSection;
use crate::components::island_pill::IslandPill;
use crate::island_actions::{IslandActionCtx, dispatch_island_intent};
use crate::island_dom::{
    current_local_hm, focus_input_by_id, keyboard_event_to_chord, listen_window_blur,
    set_interval_ms, set_timeout_ms, sync_island_expanded_height,
};
use crate::island_drag::IslandDragController;
use crate::island_model::IslandViewModel;
use crate::keymap::{FocusZone, resolve_island_key};
use client_core::CalendarSnapshot;
use protocol::{Item, ItemId, Timestamp, TzName};
use leptos::prelude::*;
use std::collections::BTreeMap;
use wasm_bindgen_futures::spawn_local;

#[component]
pub fn IslandView() -> impl IntoView {
    let (items_map, set_items_map) = signal(BTreeMap::<ItemId, Item>::new());
    let (today, set_today) = signal(Timestamp::now().to_civil_date(&TzName::default()));
    let (tz, set_tz) = signal(TzName::default());
    let (conn, set_conn) = signal(ConnStatus::LoggedOut);
    let (expanded, set_expanded) = signal(false);
    let (locked, set_locked) = signal(true);
    let (offset_x, set_offset_x) = signal(0i32);
    let drag = IslandDragController::new(offset_x, set_offset_x);
    let (clock, set_clock) = signal(current_local_hm());
    let (now_tick, set_now_tick) = signal(0u64);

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
            if toast.get_untracked().as_deref() == Some(msg.as_str()) { set_toast.set(None); }
        });
    });

    let apply_snapshot = move |snap: StoreSnapshotDto| {
        set_items_map.set(snap.items.into_iter().map(|i| (i.id, i)).collect());
        set_today.set(snap.today);
        set_tz.set(snap.tz);
        set_conn.set(snap.conn);
    };

    Effect::new(move |_| {
        spawn_local(async move {
            // Register store/calendar listeners BEFORE fetching initial snapshot so no startup
            // delta/snapshot emitted during bootstrap can be missed.
            bridge::listen_event_ready::<StoreSnapshotDto>("store://snapshot", move |s| apply_snapshot(s)).await;
            bridge::listen_event_ready::<StoreDeltaDto>("store://delta", move |delta| {
                set_items_map.update(|map| { for item in delta.upserted { map.insert(item.id, item); } });
            }).await;
            bridge::listen_event_ready::<ConnStatus>("conn://status", move |st| set_conn.set(st)).await;
            bridge::listen_event_ready::<CalendarSnapshot>("calendar://tick", move |cal| {
                set_today.set(cal.today); set_tz.set(cal.tz);
                set_now_tick.update(|n| *n = n.wrapping_add(1));
            }).await;
            if let Ok(settings) = bridge::fetch_settings().await {
                bridge::apply_theme_and_glass(&settings);
                set_locked.set(settings.island.position_locked);
                set_offset_x.set(settings.island.offset_x);
            }
            if let Ok(snap) = bridge::fetch_snapshot_with_retry().await {
                apply_snapshot(snap);
            }
        });
        bridge::listen_event::<LocalSettingsDto>("settings://changed", move |s| {
            bridge::apply_theme_and_glass(&s);
            set_locked.set(s.island.position_locked);
            set_offset_x.set(s.island.offset_x);
        });
        bridge::listen_event::<serde_json::Value>("island://expand", move |_| {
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
        bridge::listen_event::<serde_json::Value>("island://collapse", move |_| {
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
            set_now_tick.update(|n| *n = n.wrapping_add(1));
        });
    });

    let vm = Memo::new(move |_| {
        let _ = now_tick.get();
        let all: Vec<Item> = items_map.get().into_values().collect();
        IslandViewModel::from_items(&all, today.get(), Timestamp::now(), &tz.get())
    });
    let today_items = Signal::derive(move || vm.get().summary.today);
    let tomorrow_items = Signal::derive(move || vm.get().summary.tomorrow);
    let today_base = Signal::derive(|| 0usize);
    let tomorrow_base = Signal::derive(move || vm.get().summary.today.len());

    Effect::new(move |_| {
        let _ = vm.get();
        let _ = toast.get();
        if expanded.get() {
            set_timeout_ms(0, sync_island_expanded_height);
        }
    });

    let parse_chip = Memo::new(move |_| {
        let raw = draft.get();
        if raw.trim().is_empty() {
            return None;
        }
        let parts: Vec<String> = quickadd::parse(&raw, today.get(), &tz.get())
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
        let flat = model.flat_items();
        let Some(intent) = resolve_island_key(
            focus_zone.get_untracked(),
            chord,
            !draft.get_untracked().is_empty(),
            flat.len(),
            selected_idx.get_untracked(),
            is_comp,
        ) else {
            return;
        };
        ev.prevent_default();
        let ctx = IslandActionCtx {
            today, tz, draft, set_draft, set_focus_zone, selected_idx, set_selected_idx,
            editing_id, set_editing_id, edit_text, set_edit_text, on_toast,
        };
        dispatch_island_intent(intent, &flat, &ctx);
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
                    "island-surface {}{}{}{}",
                    if expanded.get() { "expanded" } else { "collapsed" },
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
                <IslandPill vm=vm conn=conn clock=clock />

                <div id="island-exp-inner" class="island-expanded">
                    <div class="island-input-box">
                        <input
                            id="island-quick-input"
                            class="island-input"
                            placeholder="快速添加今日/明日待办，回车保存…"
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
                        <IslandItemSection
                            title="今天"
                            grouped_day=Signal::derive(move || Some(today.get()))
                            items=today_items base_idx=today_base today=today tz=tz
                            focus_zone=focus_zone selected_idx=selected_idx editing_id=editing_id
                            edit_text=edit_text set_focus_zone=set_focus_zone
                            set_selected_idx=set_selected_idx set_edit_text=set_edit_text
                            set_composing=set_composing on_toast=on_toast
                        />
                        <div class="island-divider"></div>
                        <IslandItemSection
                            title="明天"
                            grouped_day=Signal::derive(move || today.get().tomorrow().ok())
                            items=tomorrow_items base_idx=tomorrow_base today=today tz=tz
                            focus_zone=focus_zone selected_idx=selected_idx editing_id=editing_id
                            edit_text=edit_text set_focus_zone=set_focus_zone
                            set_selected_idx=set_selected_idx set_edit_text=set_edit_text
                            set_composing=set_composing on_toast=on_toast
                        />
                    </div>

                    {move || toast.get().map(|m| view! { <div class="island-toast gi-text">{m}</div> })}
                </div>
            </div>
        </div>
    }
}
