use client_core::CalendarContext;
use protocol::{
    CivilDate, Item, ItemId, ItemKind, ItemStatus, Priority, Schedule, SortKey, Timestamp, TzName,
    filter_view, View,
};

fn timed_item(kind: ItemKind, schedule: Schedule) -> Item {
    let now: Timestamp = "2026-12-26T10:00:00+08:00".parse().unwrap();
    Item {
        id: ItemId::new(),
        kind,
        title: "定时事项".into(),
        notes: String::new(),
        status: ItemStatus::Open,
        schedule: Some(schedule),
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
fn same_utc_instant_yields_business_tz_today_and_rolls_over_midnight_offline() {
    // 2026-12-31T16:30:00Z:
    // - In Asia/Shanghai (+08:00): 2027-01-01 00:30 (already New Year!)
    // - In America/Los_Angeles (-08:00): 2026-12-31 08:30
    let utc_instant: Timestamp = "2026-12-31T16:30:00Z".parse().unwrap();

    let sh = CalendarContext::new(TzName::new("Asia/Shanghai").unwrap(), 1);
    let la = CalendarContext::new(TzName::new("America/Los_Angeles").unwrap(), 0);

    assert_eq!(sh.today(utc_instant), CivilDate::new(2027, 1, 1).unwrap());
    assert_eq!(sh.tomorrow(utc_instant), CivilDate::new(2027, 1, 2).unwrap());
    assert_eq!(la.today(utc_instant), CivilDate::new(2026, 12, 31).unwrap());
    assert_eq!(la.tomorrow(utc_instant), CivilDate::new(2027, 1, 1).unwrap());

    // Offline midnight rollover in Shanghai: 23:59:59+08 -> 00:00:01+08
    let before_midnight: Timestamp = "2026-12-31T23:59:59+08:00".parse().unwrap();
    let after_midnight: Timestamp = "2027-01-01T00:00:01+08:00".parse().unwrap();
    assert_eq!(sh.today(before_midnight), CivilDate::new(2026, 12, 31).unwrap());
    assert_eq!(sh.next_refresh_delay_ms(before_midnight, &[]), 1_000);
    assert_eq!(sh.today(after_midnight), CivilDate::new(2027, 1, 1).unwrap());
}

#[test]
fn server_clock_calibration_continues_advancing_offline() {
    let mut ctx = CalendarContext::new(TzName::new("Asia/Shanghai").unwrap(), 1);
    // Local device clock is 10 minutes behind server clock
    let local_t0: Timestamp = "2026-12-31T23:55:00+08:00".parse().unwrap();
    let server_t0: Timestamp = "2027-01-01T00:05:00+08:00".parse().unwrap();
    ctx.calibrate_clock(server_t0, local_t0);
    assert_eq!(ctx.today(local_t0), CivilDate::new(2027, 1, 1).unwrap());

    // 2 hours later offline: calibrated time still advances smoothly
    let local_t1: Timestamp = "2027-01-01T01:55:00+08:00".parse().unwrap();
    assert_eq!(
        ctx.effective_now(local_t1),
        "2027-01-01T02:05:00+08:00".parse::<Timestamp>().unwrap()
    );
}

#[test]
fn dst_spring_forward_and_fall_back_compute_exact_next_midnight() {
    let ny = CalendarContext::new(TzName::new("America/New_York").unwrap(), 0);

    // 2026-03-08 is US DST spring-forward (23-hour day: 02:00 jumps to 03:00).
    let spring_start: Timestamp = "2026-03-08T00:00:00-05:00".parse().unwrap();
    let next_mid_spring = ny.next_midnight(spring_start);
    let expected_spring: Timestamp = "2026-03-09T00:00:00-04:00".parse().unwrap();
    assert_eq!(next_mid_spring, expected_spring);
    assert_eq!(
        (next_mid_spring.as_millisecond() - spring_start.as_millisecond()) / 3_600_000,
        23,
        "spring-forward day must be 23h, not fixed 24h"
    );

    // 2026-11-01 is US DST fall-back (25-hour day: 01:00 repeats).
    let fall_start: Timestamp = "2026-11-01T00:00:00-04:00".parse().unwrap();
    let next_mid_fall = ny.next_midnight(fall_start);
    let expected_fall: Timestamp = "2026-11-02T00:00:00-05:00".parse().unwrap();
    assert_eq!(next_mid_fall, expected_fall);
    assert_eq!(
        (next_mid_fall.as_millisecond() - fall_start.as_millisecond()) / 3_600_000,
        25,
        "fall-back day must be 25h, not fixed 24h"
    );
}

#[test]
fn refresh_delay_triggers_early_for_upcoming_overdue_todo_and_ending_event() {
    let sh = CalendarContext::new(TzName::new("Asia/Shanghai").unwrap(), 1);
    let now: Timestamp = "2026-12-26T10:00:00+08:00".parse().unwrap();
    let event_end: Timestamp = "2026-12-26T10:15:00+08:00".parse().unwrap();
    let todo_due: Timestamp = "2026-12-26T10:30:00+08:00".parse().unwrap();

    let items = vec![
        timed_item(
            ItemKind::Event,
            Schedule::TimeRange {
                start: "2026-12-26T09:30:00+08:00".parse().unwrap(),
                end: event_end,
                tz: Some(TzName::new("Asia/Shanghai").unwrap()),
            },
        ),
        timed_item(
            ItemKind::Todo,
            Schedule::Datetime {
                at: todo_due,
                tz: Some(TzName::new("Asia/Shanghai").unwrap()),
            },
        ),
    ];

    // Earliest boundary is event_end in 15 minutes (900_000 ms), well before midnight
    assert_eq!(sh.next_refresh_delay_ms(now, &items), 15 * 60 * 1_000);
}

#[test]
fn timed_schedule_projects_to_active_business_tz_not_creation_tz() {
    // Created in Shanghai for 2026-12-26 00:30+08:00 (= 2026-12-25 08:30 in Los Angeles)
    let sh_tz = TzName::new("Asia/Shanghai").unwrap();
    let la_tz = TzName::new("America/Los_Angeles").unwrap();
    let item = timed_item(
        ItemKind::Event,
        Schedule::Datetime {
            at: "2026-12-26T00:30:00+08:00".parse().unwrap(),
            tz: Some(sh_tz.clone()),
        },
    );

    // Viewed in Shanghai on 2026-12-26 -> appears in Today
    let in_sh = filter_view(
        std::slice::from_ref(&item),
        View::Today,
        CivilDate::new(2026, 12, 26).unwrap(),
        &sh_tz,
        7,
    );
    assert_eq!(in_sh.len(), 1);

    // Viewed in Los Angeles on 2026-12-25 -> also projected to 2026-12-25 and appears in Today!
    let in_la_dec25 = filter_view(
        std::slice::from_ref(&item),
        View::Today,
        CivilDate::new(2026, 12, 25).unwrap(),
        &la_tz,
        7,
    );
    assert_eq!(in_la_dec25.len(), 1);

    // And NOT mis-grouped into Los Angeles 2026-12-26!
    let in_la_dec26 = filter_view(
        std::slice::from_ref(&item),
        View::Today,
        CivilDate::new(2026, 12, 26).unwrap(),
        &la_tz,
        7,
    );
    assert_eq!(in_la_dec26.len(), 0);
}
