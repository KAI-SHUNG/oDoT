use crate::bridge::ConnStatus;
use crate::island_model::IslandViewModel;
use leptos::prelude::*;

/// Pure presentation rule for the collapsed Dynamic Island headline.
/// Guarantees logged-out / cleared sessions never surface a previous session's title,
/// while preserving offline visibility of cached items.
pub fn format_pill_headline(vm: &IslandViewModel, conn: ConnStatus) -> String {
    if conn == ConnStatus::LoggedOut {
        return "未登录".into();
    }
    match &vm.headline_title {
        Some(t) if vm.headline_overdue => format!("逾期：{t}"),
        Some(t) => t.clone(),
        None => "今明已清空".into(),
    }
}

pub fn pill_item_count(vm: &IslandViewModel, conn: ConnStatus) -> usize {
    if conn == ConnStatus::LoggedOut {
        0
    } else {
        vm.summary.total_count
    }
}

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
                if conn.get() != ConnStatus::LoggedOut && vm.get().headline_overdue {
                    "island-headline gi-text is-overdue"
                } else {
                    "island-headline gi-text"
                }
            }>
                {move || format_pill_headline(&vm.get(), conn.get())}
            </span>
            <span class="island-count gi-text">
                {move || pill_item_count(&vm.get(), conn.get())}
            </span>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{
        CivilDate, Item, ItemId, ItemKind, ItemStatus, Priority, Schedule, SortKey, Timestamp,
        TzName,
    };

    fn today_item(title: &str) -> Item {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        let today = CivilDate::new(2026, 12, 20).unwrap();
        Item {
            id: ItemId::new(),
            kind: ItemKind::Todo,
            title: title.into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule: Some(Schedule::Date { date: today }),
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at: None,
            deleted_at: None,
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        }
    }

    #[test]
    fn cleared_and_logged_out_pill_never_displays_previous_session_title() {
        let today = CivilDate::new(2026, 12, 20).unwrap();
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();

        let prev_vm = IslandViewModel::from_items(&[today_item("机密待办")], today, now, &tz);
        assert_eq!(format_pill_headline(&prev_vm, ConnStatus::Online), "机密待办");
        assert_eq!(pill_item_count(&prev_vm, ConnStatus::Online), 1);

        // Offline keeps showing cached items (distinct from LoggedOut).
        assert_eq!(format_pill_headline(&prev_vm, ConnStatus::Offline), "机密待办");
        assert_eq!(pill_item_count(&prev_vm, ConnStatus::Offline), 1);

        // LoggedOut immediately hides any prior title even before empty snapshot arrives.
        assert_eq!(format_pill_headline(&prev_vm, ConnStatus::LoggedOut), "未登录");
        assert_eq!(pill_item_count(&prev_vm, ConnStatus::LoggedOut), 0);

        // Empty snapshot broadcast after logout leaves view model empty too.
        let empty_vm = IslandViewModel::from_items(&[], today, now, &tz);
        assert_eq!(format_pill_headline(&empty_vm, ConnStatus::LoggedOut), "未登录");
        assert_eq!(format_pill_headline(&empty_vm, ConnStatus::Online), "今明已清空");
        assert_eq!(pill_item_count(&empty_vm, ConnStatus::Online), 0);
    }
}
