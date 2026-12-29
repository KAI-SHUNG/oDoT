use crate::bridge::ConnStatus;
use crate::island_model::IslandViewModel;
use leptos::prelude::*;

/// Logical pixel width for the Option A minimal clock pill when no actionable item is shown.
pub const COMPACT_PILL_WIDTH_LOGICAL: u32 = 96;

/// Pure presentation rule for the collapsed Dynamic Island headline.
/// - `LoggedOut`: shows `"未登录"` (never leaks a previous session's item).
/// - Active timed or untimed item present: shows its title (with `"逾期："` prefix when overdue).
/// - Neither present: returns `None` so the pill narrows into a minimal clock capsule without
///   any empty-state text like `"今明已清空"`.
pub fn format_pill_headline(vm: &IslandViewModel, conn: ConnStatus) -> Option<String> {
    if conn == ConnStatus::LoggedOut {
        return Some("未登录".into());
    }
    match &vm.headline_title {
        Some(t) if vm.headline_overdue => Some(format!("逾期：{t}")),
        Some(t) => Some(t.clone()),
        None => None,
    }
}

pub fn is_compact_clock_pill(vm: &IslandViewModel, conn: ConnStatus) -> bool {
    conn != ConnStatus::LoggedOut && vm.headline_title.is_none()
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
            {move || {
                let model = vm.get();
                let status = conn.get();
                let headline = format_pill_headline(&model, status)?;
                let count = pill_item_count(&model, status);
                let overdue = status != ConnStatus::LoggedOut && model.headline_overdue;
                Some(view! {
                    <span class="island-sep">"·"</span>
                    <span class=if overdue {
                        "island-headline gi-text is-overdue"
                    } else {
                        "island-headline gi-text"
                    }>
                        {headline}
                    </span>
                    {(count > 0).then(|| view! {
                        <span class="island-count gi-text">{count}</span>
                    })}
                })
            }}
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

    fn untimed_item(title: &str) -> Item {
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind: ItemKind::Todo,
            title: title.into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule: None,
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

    fn future_timed_item(title: &str) -> Item {
        let mut item = untimed_item(title);
        item.schedule = Some(Schedule::Datetime {
            at: "2026-12-20T18:00:00+08:00".parse().unwrap(),
            tz: Some(TzName::new("Asia/Shanghai").unwrap()),
        });
        item
    }

    #[test]
    fn cleared_future_only_and_logged_out_pill_rules() {
        let today = CivilDate::new(2026, 12, 20).unwrap();
        let now: Timestamp = "2026-12-20T10:00:00+08:00".parse().unwrap();
        let tz = TzName::new("Asia/Shanghai").unwrap();

        let prev_vm = IslandViewModel::from_items(&[untimed_item("机密待办")], today, now, &tz);
        assert_eq!(
            format_pill_headline(&prev_vm, ConnStatus::Online).as_deref(),
            Some("机密待办")
        );
        assert!(!is_compact_clock_pill(&prev_vm, ConnStatus::Online));
        assert_eq!(pill_item_count(&prev_vm, ConnStatus::Online), 1);

        // Offline keeps showing cached items (distinct from LoggedOut).
        assert_eq!(
            format_pill_headline(&prev_vm, ConnStatus::Offline).as_deref(),
            Some("机密待办")
        );
        assert_eq!(pill_item_count(&prev_vm, ConnStatus::Offline), 1);

        // LoggedOut immediately hides any prior title even before empty snapshot arrives.
        assert_eq!(
            format_pill_headline(&prev_vm, ConnStatus::LoggedOut).as_deref(),
            Some("未登录")
        );
        assert!(!is_compact_clock_pill(&prev_vm, ConnStatus::LoggedOut));
        assert_eq!(pill_item_count(&prev_vm, ConnStatus::LoggedOut), 0);

        // Empty or future-only timed items collapse to minimal clock pill (no "今明已清空").
        let future_only =
            IslandViewModel::from_items(&[future_timed_item("晚间会议")], today, now, &tz);
        assert_eq!(format_pill_headline(&future_only, ConnStatus::Online), None);
        assert!(is_compact_clock_pill(&future_only, ConnStatus::Online));
        assert_eq!(pill_item_count(&future_only, ConnStatus::Online), 0);
    }
}
