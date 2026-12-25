use crate::components::Button;
use crate::format::format_schedule;
use crate::icons::{IconChevronLeft, IconChevronRight};
use leptos::prelude::*;
use protocol::{CivilDate, Item, ItemId, TzName};

/// Shared 3-column subpage header (Back button · Centered title · Optional right slot).
#[component]
pub fn SubpageHeader(
    #[prop(into)] title: String,
    on_back: Callback<()>,
    #[prop(default = "返回")] back_label: &'static str,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <header class="dtd-sub-header">
            <button
                type="button"
                class="dtd-back-btn dtd-sub-left"
                on:click=move |_| on_back.run(())
            >
                <IconChevronLeft size=18 />
                <span>{back_label}</span>
            </button>
            <h2 class="dtd-sub-title">{title}</h2>
            {match children {
                Some(right) => view! { <div class="dtd-sub-right">{right()}</div> }.into_any(),
                None => view! { <span class="dtd-sub-right" aria-hidden="true"></span> }.into_any(),
            }}
        </header>
    }
}

/// Collection navigation card (Done / All / Trash) shown on the home view.
#[component]
pub fn EntryCard(
    #[prop(into)] title: String,
    #[prop(into)] count: Signal<usize>,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="dtd-card dtd-entry-card"
            on:click=move |_| on_click.run(())
        >
            <span class="dtd-entry-title">{title}</span>
            <span class="dtd-entry-meta">
                <span class="dtd-entry-count">
                    {move || {
                        let cnt = count.get();
                        if cnt > 0 { cnt.to_string() } else { String::new() }
                    }}
                </span>
                <IconChevronRight size=16 />
            </span>
        </button>
    }
}

/// Shared soft-deleted item list with schedule label and one-click restore button.
#[component]
pub fn TrashList(
    items: Vec<Item>,
    today: CivilDate,
    tz: TzName,
    on_restore: Callback<ItemId>,
) -> impl IntoView {
    if items.is_empty() {
        return view! { <div class="dtd-empty">"无"</div> }.into_any();
    }

    view! {
        <div class="dtd-clean-list">
            {items
                .into_iter()
                .map(move |item| {
                    let id = item.id;
                    let sched = item
                        .schedule
                        .as_ref()
                        .map(|s| format_schedule(s, today, &tz));
                    view! {
                        <div class="dtd-trash-row">
                            <div class="dtd-trash-body">
                                <div class="clean-row-title">{item.title}</div>
                                {sched.map(|label| view! {
                                    <div class="clean-row-sub">
                                        <span class="clean-row-date">{label}</span>
                                    </div>
                                })}
                            </div>
                            <Button on_click=Callback::new(move |_| on_restore.run(id))>
                                "恢复"
                            </Button>
                        </div>
                    }
                })
                .collect_view()}
        </div>
    }
    .into_any()
}
