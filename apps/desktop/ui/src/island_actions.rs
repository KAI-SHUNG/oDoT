use crate::bridge;
use crate::island_dom::{focus_element_by_id, focus_input_by_id, set_timeout_ms};
use crate::island_model::{IslandViewModel, plan_untimed_reorder};
use crate::keymap::{FocusZone, IslandIntent, MoveDir};
use leptos::prelude::*;
use protocol::{CivilDate, ItemId, PatchItem, Timestamp, TzName};
use quickadd::{DefaultDatePolicy, parse_quick_add_item_at};
use wasm_bindgen_futures::spawn_local;

pub struct IslandActionCtx {
    pub today: ReadSignal<CivilDate>,
    pub tz: ReadSignal<TzName>,
    pub draft: ReadSignal<String>,
    pub set_draft: WriteSignal<String>,
    pub set_focus_zone: WriteSignal<FocusZone>,
    pub selected_idx: ReadSignal<Option<usize>>,
    pub set_selected_idx: WriteSignal<Option<usize>>,
    pub editing_id: ReadSignal<Option<ItemId>>,
    pub set_editing_id: WriteSignal<Option<ItemId>>,
    pub edit_text: ReadSignal<String>,
    pub set_edit_text: WriteSignal<String>,
    pub on_toast: Callback<String>,
}

/// Dispatch a resolved keyboard intent inside the expanded Dynamic Island.
pub fn dispatch_island_intent(
    intent: IslandIntent,
    model: &IslandViewModel,
    ctx: &IslandActionCtx,
) {
    let flat = model.flat_items();
    let on_toast = ctx.on_toast;
    match intent {
        IslandIntent::Collapse => spawn_local(bridge::island_collapse()),
        IslandIntent::SubmitInput => {
            let text = ctx.draft.get_untracked();
            let input = match parse_quick_add_item_at(
                &text,
                ctx.today.get_untracked(),
                Timestamp::now(),
                &ctx.tz.get_untracked(),
                DefaultDatePolicy::None,
            ) {
                Ok(it) => it,
                Err(_) if text.trim().is_empty() => return,
                Err(msg) => {
                    on_toast.run(msg.into());
                    return;
                }
            };
            let draft_sig = ctx.draft;
            let set_draft = ctx.set_draft;
            set_draft.set(String::new());
            spawn_local(async move {
                match bridge::item_create(input).await {
                    Ok(_) => on_toast.run("已添加 · 回车继续，Esc 收起".into()),
                    Err(err) => {
                        if draft_sig.get_untracked().is_empty() {
                            set_draft.set(text);
                        }
                        on_toast.run(err.to_string());
                    }
                }
            });
        }
        IslandIntent::EnterList => {
            ctx.set_focus_zone.set(FocusZone::List);
            ctx.set_selected_idx.set(Some(0));
            focus_element_by_id("island-surface");
        }
        IslandIntent::BackToInput => {
            ctx.set_focus_zone.set(FocusZone::Input);
            ctx.set_selected_idx.set(None);
            focus_input_by_id("island-quick-input", false);
        }
        IslandIntent::MoveSelection(dir) => {
            if flat.is_empty() {
                return;
            }
            let cur = ctx.selected_idx.get_untracked().unwrap_or(0);
            let next = match dir {
                MoveDir::Up => cur.saturating_sub(1),
                MoveDir::Down => (cur + 1).min(flat.len() - 1),
                MoveDir::First => 0,
                MoveDir::Last => flat.len() - 1,
            };
            ctx.set_selected_idx.set(Some(next));
        }
        IslandIntent::ReorderSelected(dir) => {
            let Some(flat_idx) = ctx.selected_idx.get_untracked() else {
                return;
            };
            let Some(u_idx) = model.untimed_index(flat_idx) else {
                return;
            };
            let Some((moved_id, target, next_u_idx)) =
                plan_untimed_reorder(&model.summary.untimed, u_idx, dir)
            else {
                return;
            };
            let next_flat_idx = model.summary.active_timed.len() + next_u_idx;
            let set_selected_idx = ctx.set_selected_idx;
            let label = match dir {
                MoveDir::First => "已置顶 · Ctrl+Z 撤销",
                _ => "已调整顺序 · Ctrl+Z 撤销",
            };
            spawn_local(async move {
                match bridge::item_move(moved_id, target).await {
                    Ok(_) => {
                        set_selected_idx.set(Some(next_flat_idx));
                        on_toast.run(label.into());
                    }
                    Err(err) => on_toast.run(err.to_string()),
                }
            });
        }
        IslandIntent::ToggleComplete => {
            if let Some(item) = ctx.selected_idx.get_untracked().and_then(|i| flat.get(i)) {
                let id = item.id;
                let title = item.title.clone();
                spawn_local(async move {
                    match bridge::item_complete(id).await {
                        Ok(_) => on_toast.run(format!("已完成「{title}」 · Ctrl+Z 撤销")),
                        Err(err) => on_toast.run(err.to_string()),
                    }
                });
            }
        }
        IslandIntent::StartInlineEdit => {
            if let Some(item) = ctx.selected_idx.get_untracked().and_then(|i| flat.get(i)) {
                ctx.set_editing_id.set(Some(item.id));
                ctx.set_edit_text.set(item.title.clone());
                ctx.set_focus_zone.set(FocusZone::InlineEdit);
                set_timeout_ms(0, || focus_input_by_id("island-inline-edit", true));
            }
        }
        IslandIntent::CommitInlineEdit => {
            if let Some(id) = ctx.editing_id.get_untracked() {
                let title = ctx.edit_text.get_untracked().trim().to_string();
                ctx.set_editing_id.set(None);
                ctx.set_focus_zone.set(FocusZone::List);
                focus_element_by_id("island-surface");
                if !title.is_empty() {
                    let patch = PatchItem {
                        title: Some(title),
                        ..Default::default()
                    };
                    spawn_local(async move {
                        if let Err(err) = bridge::item_update(id, patch, None).await {
                            on_toast.run(err.to_string());
                        }
                    });
                }
            }
        }
        IslandIntent::CancelInlineEdit => {
            ctx.set_editing_id.set(None);
            ctx.set_focus_zone.set(FocusZone::List);
            focus_element_by_id("island-surface");
        }
        IslandIntent::DeleteSelected => {
            if let Some(item) = ctx.selected_idx.get_untracked().and_then(|i| flat.get(i)) {
                let id = item.id;
                let title = item.title.clone();
                spawn_local(async move {
                    match bridge::item_delete(id).await {
                        Ok(_) => on_toast.run(format!("已删除「{title}」 · Ctrl+Z 撤销")),
                        Err(err) => on_toast.run(err.to_string()),
                    }
                });
            }
        }
        IslandIntent::Undo => spawn_local(async move {
            match bridge::history_undo().await {
                Ok(res) if res.applied => {
                    on_toast.run(res.summary.unwrap_or_else(|| "已撤销 · Ctrl+Y 重做".into()))
                }
                Ok(_) => on_toast.run("没有可撤销的操作".into()),
                Err(err) => on_toast.run(err.to_string()),
            }
        }),
        IslandIntent::Redo => spawn_local(async move {
            match bridge::history_redo().await {
                Ok(res) if res.applied => {
                    on_toast.run(res.summary.unwrap_or_else(|| "已重做 · Ctrl+Z 撤销".into()))
                }
                Ok(_) => on_toast.run("没有可重做的操作".into()),
                Err(err) => on_toast.run(err.to_string()),
            }
        }),
        IslandIntent::TypeToInput(ch) => {
            ctx.set_focus_zone.set(FocusZone::Input);
            ctx.set_selected_idx.set(None);
            ctx.set_draft.update(|d| d.push(ch));
            focus_input_by_id("island-quick-input", false);
        }
    }
}
