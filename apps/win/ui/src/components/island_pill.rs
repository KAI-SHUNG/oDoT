use crate::bridge::ConnStatus;
use crate::island_model::IslandViewModel;
use leptos::prelude::*;

#[component]
pub fn IslandPill(
    vm: Memo<IslandViewModel>,
    conn: ReadSignal<ConnStatus>,
    clock: ReadSignal<String>,
) -> impl IntoView {
    view! {
        <div class="island-pill">
            <span class=move || {
                if matches!(conn.get(), ConnStatus::Offline | ConnStatus::LoggedOut) {
                    "island-dot is-offline"
                } else if vm.get().headline_overdue {
                    "island-dot is-overdue"
                } else {
                    "island-dot"
                }
            }></span>
            <span class="island-clk gi-text">{move || clock.get()}</span>
            <span class="island-sep">"·"</span>
            <span class=move || {
                if vm.get().headline_overdue {
                    "island-headline gi-text is-overdue"
                } else {
                    "island-headline gi-text"
                }
            }>
                {move || {
                    let m = vm.get();
                    match m.headline_title {
                        Some(t) if m.headline_overdue => format!("逾期：{t}"),
                        Some(t) => t,
                        None => "今明已清空".into(),
                    }
                }}
            </span>
            <span class="island-count gi-text">{move || vm.get().summary.total_count}</span>
        </div>
    }
}
