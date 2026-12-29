use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use protocol::{CivilDate, Item, ItemKind, ItemStatus, Schedule, Timestamp, TzName};
use serde::{Deserialize, Serialize};

/// Minimum timer delay (1s) so boundary timers never spin tightly at exact transition instants.
const MIN_REFRESH_DELAY_MS: u64 = 1_000;
/// Maximum timer chunk (12h) so 32-bit browser `setTimeout` delays never overflow and sleep/wake
/// drift is bounded even without OS wake events.
const MAX_REFRESH_DELAY_MS: u64 = 12 * 3_600 * 1_000;

/// Snapshot of derived calendar boundaries for a single instant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarSnapshot {
    pub now: Timestamp,
    pub today: CivilDate,
    pub tomorrow: CivilDate,
    pub tz: TzName,
    pub week_start: u8,
}

/// Shared calendar/clock context for Web and Windows clients.
///
/// - Remote mode applies server settings (`timezone`, `week_start`) and calibrates clock offset
///   from server timestamps, continuing to tick smoothly offline using the last trusted settings.
/// - Local mode uses local library settings (defaulting to system timezone, `clock_offset_ms = 0`).
/// - Next refresh instant is computed from the true next local midnight in `tz` (DST-safe, never
///   fixed `+24h`), plus any earlier overdue todo or ending event boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarContext {
    pub tz: TzName,
    pub week_start: u8,
    /// Estimated `server_time - local_time` in milliseconds.
    pub clock_offset_ms: i64,
}

impl Default for CalendarContext {
    fn default() -> Self {
        Self {
            tz: TzName::default(),
            week_start: 1,
            clock_offset_ms: 0,
        }
    }
}

fn normalize_week_start(week_start: u8) -> u8 {
    if week_start == 0 || week_start == 7 {
        7
    } else {
        1
    }
}

impl CalendarContext {
    pub fn new(tz: TzName, week_start: u8) -> Self {
        Self {
            tz,
            week_start: normalize_week_start(week_start),
            clock_offset_ms: 0,
        }
    }

    /// Update business timezone and week start (`1` = Monday, `7`/`0` = Sunday).
    pub fn apply_settings(&mut self, tz: TzName, week_start: u8) {
        self.tz = tz;
        self.week_start = normalize_week_start(week_start);
    }

    /// Update only the business timezone.
    pub fn set_tz(&mut self, tz: TzName) {
        self.tz = tz;
    }

    /// Calibrate clock drift from a trusted server timestamp measured at `local_now`.
    pub fn calibrate_clock(&mut self, server_time: Timestamp, local_now: Timestamp) {
        self.clock_offset_ms = server_time
            .as_millisecond()
            .saturating_sub(local_now.as_millisecond());
    }

    /// Reset clock calibration (e.g. switching to local standalone mode or logging out).
    pub fn reset_calibration(&mut self) {
        self.clock_offset_ms = 0;
    }

    /// Effective current business instant incorporating server clock calibration.
    pub fn effective_now(&self, local_now: Timestamp) -> Timestamp {
        let adjusted = local_now
            .as_millisecond()
            .saturating_add(self.clock_offset_ms);
        Timestamp::from_millisecond(adjusted).unwrap_or(local_now)
    }

    /// Current business date in `self.tz`.
    pub fn today(&self, local_now: Timestamp) -> CivilDate {
        self.effective_now(local_now).to_civil_date(&self.tz)
    }

    /// Next business date in `self.tz`.
    pub fn tomorrow(&self, local_now: Timestamp) -> CivilDate {
        let today = self.today(local_now);
        today.tomorrow().unwrap_or(today)
    }

    /// Derive a consistent `(now, today, tomorrow, tz, week_start)` snapshot for `local_now`.
    pub fn snapshot(&self, local_now: Timestamp) -> CalendarSnapshot {
        let now = self.effective_now(local_now);
        let today = now.to_civil_date(&self.tz);
        let tomorrow = today.tomorrow().unwrap_or(today);
        CalendarSnapshot {
            now,
            today,
            tomorrow,
            tz: self.tz.clone(),
            week_start: self.week_start,
        }
    }

    /// Exact UTC timestamp of the next local midnight (`00:00:00` of `tomorrow`) in `self.tz`,
    /// properly honoring DST transitions (23h / 25h days) instead of blindly adding 24 hours.
    pub fn next_midnight(&self, local_now: Timestamp) -> Timestamp {
        let eff = self.effective_now(local_now);
        let zone = self.tz.to_time_zone().unwrap_or(TimeZone::UTC);
        let today = eff.to_civil_date(&self.tz);
        let tomorrow = today.tomorrow().unwrap_or(today);
        let dt = DateTime::from_parts(tomorrow.inner(), jiff::civil::time(0, 0, 0, 0));
        match zone.to_ambiguous_zoned(dt).compatible() {
            Ok(zoned) => Timestamp(zoned.timestamp()),
            Err(_) => {
                // Fallback: 1 hour ahead if timezone conversion unexpectedly fails.
                Timestamp::from_millisecond(eff.as_millisecond().saturating_add(3_600_000))
                    .unwrap_or(eff)
            }
        }
    }

    /// Earliest future effective timestamp at which the view needs re-evaluation:
    /// - The next local midnight boundary in `self.tz`
    /// - Any open timed todo becoming overdue (`Schedule::Datetime { at } > eff_now`)
    /// - Any active timed event ending (`Schedule::TimeRange { end }` or `Datetime { at } > eff_now`)
    pub fn next_refresh_at(&self, local_now: Timestamp, items: &[Item]) -> Timestamp {
        let eff = self.effective_now(local_now);
        let mut earliest = self.next_midnight(local_now);

        for item in items {
            if item.deleted_at.is_some() || item.status != ItemStatus::Open {
                continue;
            }
            let mut consider = |ts: Timestamp| {
                if ts > eff && ts < earliest {
                    earliest = ts;
                }
            };
            match (item.kind, &item.schedule) {
                (ItemKind::Todo, Some(Schedule::Datetime { at, .. })) => {
                    consider(*at);
                    if let Ok(escalate_at) =
                        Timestamp::from_millisecond(at.as_millisecond() + protocol::OVERDUE_ESCALATION_MS)
                    {
                        consider(escalate_at);
                    }
                }
                (ItemKind::Event, Some(Schedule::TimeRange { end, .. })) => consider(*end),
                (ItemKind::Event, Some(Schedule::Datetime { at, .. })) => consider(*at),
                _ => {}
            }
        }

        earliest
    }

    /// Delay in milliseconds from `local_now` until the next calendar/item boundary refresh.
    /// Always clamped to `[1_000ms, 12h]` so timers stay responsive and never overflow 32-bit JS timers.
    pub fn next_refresh_delay_ms(&self, local_now: Timestamp, items: &[Item]) -> u64 {
        let eff = self.effective_now(local_now);
        let target = self.next_refresh_at(local_now, items);
        let delta = target
            .as_millisecond()
            .saturating_sub(eff.as_millisecond());
        if delta <= 0 {
            MIN_REFRESH_DELAY_MS
        } else {
            (delta as u64).clamp(MIN_REFRESH_DELAY_MS, MAX_REFRESH_DELAY_MS)
        }
    }
}
